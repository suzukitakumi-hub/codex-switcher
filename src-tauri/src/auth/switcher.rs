//! Account switching logic - writes credentials to ~/.codex/auth.json

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::Utc;

use super::{load_accounts, update_account_chatgpt_tokens};
use crate::fsutil::atomic_write_with_backup;
use crate::types::{
    parse_chatgpt_id_token_claims, AuthData, AuthDotJson, StoredAccount, TokenData,
};

/// Get the official Codex home directory
pub fn get_codex_home() -> Result<PathBuf> {
    // Check for CODEX_HOME environment variable first
    if let Ok(codex_home) = std::env::var("CODEX_HOME") {
        return Ok(PathBuf::from(codex_home));
    }

    let home = dirs::home_dir().context("Could not find home directory")?;
    Ok(home.join(".codex"))
}

/// Get the path to the official auth.json file
pub fn get_codex_auth_file() -> Result<PathBuf> {
    Ok(get_codex_home()?.join("auth.json"))
}

/// Switch to a specific account by writing its credentials to ~/.codex/auth.json
pub fn switch_to_account(account: &StoredAccount) -> Result<()> {
    let codex_home = get_codex_home()?;

    // Ensure the codex home directory exists
    fs::create_dir_all(&codex_home)
        .with_context(|| format!("Failed to create codex home: {}", codex_home.display()))?;

    let auth_json = create_auth_json(account)?;

    let auth_path = codex_home.join("auth.json");
    let content =
        serde_json::to_string_pretty(&auth_json).context("Failed to serialize auth.json")?;

    // Written atomically (temp file + rename) with a `.bak` of the previous
    // contents kept alongside it: a crash or concurrent read from the Codex
    // app mid-write must never be able to observe a truncated/corrupt
    // auth.json, since that's what makes the desktop app fail to start.
    atomic_write_with_backup(&auth_path, content.as_bytes(), Some(0o600))
        .with_context(|| format!("Failed to write auth.json: {}", auth_path.display()))?;

    Ok(())
}

/// Create an AuthDotJson structure from a StoredAccount
fn create_auth_json(account: &StoredAccount) -> Result<AuthDotJson> {
    match &account.auth_data {
        AuthData::ApiKey { key } => Ok(AuthDotJson {
            openai_api_key: Some(key.clone()),
            tokens: None,
            last_refresh: None,
        }),
        AuthData::ChatGPT {
            id_token,
            access_token,
            refresh_token,
            account_id,
        } => Ok(AuthDotJson {
            openai_api_key: None,
            tokens: Some(TokenData {
                id_token: id_token.clone(),
                access_token: access_token.clone(),
                refresh_token: refresh_token.clone(),
                account_id: account_id.clone(),
            }),
            last_refresh: Some(Utc::now()),
        }),
    }
}

/// Import an account from an existing auth.json file
pub fn import_from_auth_json(path: &str, account_name: String) -> Result<StoredAccount> {
    let content =
        fs::read_to_string(path).with_context(|| format!("Failed to read auth.json: {path}"))?;

    import_from_auth_json_contents(&content, account_name)
        .with_context(|| format!("Failed to parse auth.json: {path}"))
}

/// Import an account from auth.json file contents.
pub fn import_from_auth_json_contents(
    content: &str,
    account_name: String,
) -> Result<StoredAccount> {
    let auth: AuthDotJson =
        serde_json::from_str(&content).context("Failed to parse auth.json contents")?;
    let account_name = account_name.trim().to_string();

    // Determine auth mode and create account
    if let Some(api_key) = auth.openai_api_key {
        Ok(StoredAccount::new_api_key(account_name, api_key))
    } else if let Some(tokens) = auth.tokens {
        let claims = parse_chatgpt_id_token_claims(&tokens.id_token);

        Ok(StoredAccount::new_chatgpt(
            account_name,
            claims.email,
            claims.plan_type,
            claims.subscription_expires_at,
            tokens.id_token,
            tokens.access_token,
            tokens.refresh_token,
            claims.account_id.or(tokens.account_id),
        ))
    } else {
        anyhow::bail!("auth.json contains neither API key nor tokens");
    }
}

/// Adopt tokens the Codex app rotated behind our back.
///
/// We are not the only writer of `~/.codex/auth.json`: the Codex desktop app
/// refreshes its own credentials roughly hourly, and OpenAI's refresh tokens
/// are single-use — the moment Codex spends one, the copy we hold in
/// accounts.json is dead. Left alone that poisons the account twice over:
/// our next refresh fails with `refresh_token_reused`, and the next switch
/// happily writes our dead token over the live one Codex just obtained,
/// which is what surfaces to the user as "switching just asks me to log in
/// again". The per-account lock in `token_refresh` cannot help here — the
/// competing writer is a different process entirely.
///
/// So for the *active* account, auth.json is the source of truth, not our
/// store. We only ever write auth.json from the store (and re-sync it right
/// after a refresh), so for that account a refresh token that differs from
/// ours can only have come from Codex, and is therefore newer.
///
/// Returns the updated account when something was actually adopted.
pub fn adopt_external_auth_json_tokens() -> Result<Option<StoredAccount>> {
    let Some(auth) = read_current_auth()? else {
        return Ok(None);
    };
    // API-key mode has nothing to rotate.
    let Some(tokens) = auth.tokens else {
        return Ok(None);
    };

    let store = load_accounts()?;
    let Some(active_id) = store.active_account_id.as_deref() else {
        return Ok(None);
    };
    let Some(active) = store.accounts.iter().find(|a| a.id == active_id) else {
        return Ok(None);
    };
    let claims = parse_chatgpt_id_token_claims(&tokens.id_token);
    let external_account_id = claims.account_id.clone().or_else(|| tokens.account_id.clone());

    if !should_adopt_auth_json_tokens(
        active,
        external_account_id.as_deref(),
        claims.email.as_deref(),
        &tokens.refresh_token,
    ) {
        return Ok(None);
    }

    let updated = update_account_chatgpt_tokens(
        &active.id,
        tokens.id_token.clone(),
        tokens.access_token.clone(),
        tokens.refresh_token.clone(),
        external_account_id,
        claims.email,
        claims.plan_type,
        claims.subscription_expires_at,
    )?;

    crate::diag!(
        "[Auth] Adopted rotated tokens written by the Codex app for account {}",
        updated.name
    );

    Ok(Some(updated))
}

/// Whether auth.json's tokens should replace what we hold for `active`.
///
/// Split out from the IO so the identity rules stay testable: adopting the
/// wrong way round would graft one account's credentials onto another.
fn should_adopt_auth_json_tokens(
    active: &StoredAccount,
    external_account_id: Option<&str>,
    external_email: Option<&str>,
    external_refresh_token: &str,
) -> bool {
    let AuthData::ChatGPT {
        refresh_token: stored_refresh_token,
        account_id: stored_account_id,
        ..
    } = &active.auth_data
    else {
        return false;
    };

    // Only adopt when auth.json really is the active account. Codex may have
    // been pointed at a different login entirely (a `codex login` outside
    // this app), and inheriting those tokens would silently graft one
    // account's credentials onto another's card.
    let same_account = match (external_account_id, stored_account_id.as_deref()) {
        (Some(external), Some(stored)) => external == stored,
        // Older entries predate us recording account_id; fall back to email.
        _ => match (external_email, active.email.as_deref()) {
            (Some(external), Some(stored)) => external.eq_ignore_ascii_case(stored),
            _ => false,
        },
    };

    // An identical refresh token means auth.json is still the copy we wrote.
    same_account && external_refresh_token != stored_refresh_token
}

/// Read the current auth.json file if it exists
pub fn read_current_auth() -> Result<Option<AuthDotJson>> {
    let path = get_codex_auth_file()?;

    if !path.exists() {
        return Ok(None);
    }

    let content = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read auth.json: {}", path.display()))?;

    let auth: AuthDotJson = serde_json::from_str(&content)
        .with_context(|| format!("Failed to parse auth.json: {}", path.display()))?;

    Ok(Some(auth))
}

/// Check if there is an active Codex login
pub fn has_active_login() -> Result<bool> {
    match read_current_auth()? {
        Some(auth) => Ok(auth.openai_api_key.is_some() || auth.tokens.is_some()),
        None => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::{import_from_auth_json_contents, should_adopt_auth_json_tokens};
    use crate::types::StoredAccount;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use serde_json::json;

    fn chatgpt_account(email: &str, account_id: Option<&str>, refresh: &str) -> StoredAccount {
        StoredAccount::new_chatgpt(
            "Active".into(),
            Some(email.to_string()),
            None,
            None,
            "header.payload.signature".into(),
            "access".into(),
            refresh.into(),
            account_id.map(str::to_string),
        )
    }

    #[test]
    fn adopts_rotated_token_for_the_same_account() {
        let active = chatgpt_account("a@example.com", Some("acct-1"), "ours");
        assert!(should_adopt_auth_json_tokens(
            &active,
            Some("acct-1"),
            Some("a@example.com"),
            "rotated-by-codex",
        ));
    }

    #[test]
    fn ignores_auth_json_we_wrote_ourselves() {
        let active = chatgpt_account("a@example.com", Some("acct-1"), "ours");
        assert!(!should_adopt_auth_json_tokens(
            &active,
            Some("acct-1"),
            Some("a@example.com"),
            "ours",
        ));
    }

    #[test]
    fn never_adopts_a_different_account() {
        let active = chatgpt_account("a@example.com", Some("acct-1"), "ours");
        assert!(!should_adopt_auth_json_tokens(
            &active,
            Some("acct-2"),
            Some("b@example.com"),
            "someone-elses",
        ));
    }

    #[test]
    fn account_id_wins_over_a_matching_email() {
        // Same human, but Codex is logged into a different workspace: the
        // account_id is what actually scopes the credentials.
        let active = chatgpt_account("a@example.com", Some("acct-1"), "ours");
        assert!(!should_adopt_auth_json_tokens(
            &active,
            Some("acct-2"),
            Some("a@example.com"),
            "other-workspace",
        ));
    }

    #[test]
    fn falls_back_to_email_when_account_id_is_missing() {
        let active = chatgpt_account("a@example.com", None, "ours");
        assert!(should_adopt_auth_json_tokens(
            &active,
            None,
            Some("A@Example.com"),
            "rotated-by-codex",
        ));
    }

    #[test]
    fn refuses_to_guess_when_neither_identifier_is_available() {
        let active = chatgpt_account("a@example.com", None, "ours");
        assert!(!should_adopt_auth_json_tokens(
            &active,
            None,
            None,
            "rotated-by-codex",
        ));
    }

    #[test]
    fn never_adopts_into_an_api_key_account() {
        let active = StoredAccount::new_api_key("Active".into(), "sk-test".into());
        assert!(!should_adopt_auth_json_tokens(
            &active,
            Some("acct-1"),
            Some("a@example.com"),
            "rotated-by-codex",
        ));
    }

    fn auth_json(payload: serde_json::Value, account_id: &str) -> String {
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
        serde_json::json!({
            "tokens": {
                "id_token": format!("header.{payload}.signature"),
                "access_token": "access",
                "refresh_token": "refresh",
                "account_id": account_id
            }
        })
        .to_string()
    }

    #[test]
    fn import_blank_name_uses_email() {
        let account = import_from_auth_json_contents(
            &auth_json(json!({"email": "imported@example.com"}), "acct-import"),
            "".into(),
        )
        .unwrap();
        assert_eq!(account.name, "imported@example.com");
    }

    #[test]
    fn import_explicit_name_is_trimmed() {
        let account = import_from_auth_json_contents(
            &auth_json(json!({"email": "imported@example.com"}), "acct-import"),
            "  Imported Account  ".into(),
        )
        .unwrap();
        assert_eq!(account.name, "Imported Account");
    }

    #[test]
    fn import_without_email_uses_account_id_fallback() {
        let account =
            import_from_auth_json_contents(&auth_json(json!({}), "acct-87654321"), "".into())
                .unwrap();
        assert_eq!(account.name, "ChatGPT account (87654321)");
    }
}
