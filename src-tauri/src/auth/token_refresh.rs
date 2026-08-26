//! ChatGPT OAuth token refresh helpers

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};

use anyhow::{Context, Result};
use base64::Engine;
use chrono::Utc;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::{sleep, Duration};

use super::{
    adopt_external_auth_json_tokens, get_account, load_accounts, switch_to_account,
    update_account_chatgpt_tokens,
};
use crate::types::{parse_chatgpt_id_token_claims, AuthData, StoredAccount};

const DEFAULT_ISSUER: &str = "https://auth.openai.com";
const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const EXPIRY_SKEW_SECONDS: i64 = 60;

/// OpenAI's refresh tokens are rotating (single-use): once a refresh
/// succeeds, the old refresh token is dead. Usage polling, warmup, and
/// account-stats fetches each independently call ensure/refresh for the same
/// account with no coordination between them, so two of them racing near
/// token expiry both grab the (still valid at the time) refresh token and
/// send it to OpenAI at nearly the same moment. OpenAI accepts the first and
/// rejects the second with `refresh_token_reused`, which was surfacing to
/// users as a mysterious hard failure requiring a full re-login.
///
/// This serializes refreshes per account: a caller that loses the race waits
/// for the winner to finish, then re-reads the just-refreshed tokens from
/// disk instead of trying to spend the same refresh token again.
static ACCOUNT_REFRESH_LOCKS: LazyLock<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

fn refresh_lock_for(account_id: &str) -> Arc<AsyncMutex<()>> {
    let mut locks = ACCOUNT_REFRESH_LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks
        .entry(account_id.to_string())
        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
        .clone()
}

/// Re-read this account from disk. Used after acquiring the per-account
/// refresh lock, since another caller may have refreshed (and rotated) its
/// tokens while we were waiting.
///
/// The competing caller isn't always us: for the active account the Codex app
/// refreshes the same credentials on its own schedule, so pick up anything it
/// left in auth.json before deciding whether to spend our refresh token.
fn reload_account(account: &StoredAccount) -> Result<StoredAccount> {
    if let Err(err) = adopt_external_auth_json_tokens() {
        crate::diag!("[Auth] Could not adopt tokens from auth.json: {err}");
    }
    Ok(get_account(&account.id)?.unwrap_or_else(|| account.clone()))
}

#[derive(Debug, serde::Deserialize)]
struct RefreshTokenResponse {
    #[serde(default)]
    id_token: Option<String>,
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

/// Ensure the account has a non-expired ChatGPT access token.
/// Returns an updated account when a refresh was performed.
pub async fn ensure_chatgpt_tokens_fresh(account: &StoredAccount) -> Result<StoredAccount> {
    if matches!(account.auth_data, AuthData::ApiKey { .. }) {
        return Ok(account.clone());
    }

    let lock = refresh_lock_for(&account.id);
    let _guard = lock.lock().await;

    // Another caller may have refreshed this account while we waited on the
    // lock; always decide freshness from the latest tokens on disk.
    let latest = reload_account(account)?;
    let access_token = match &latest.auth_data {
        AuthData::ApiKey { .. } => return Ok(latest),
        AuthData::ChatGPT { access_token, .. } => access_token,
    };

    if token_expired_or_near_expiry(access_token) {
        println!(
            "[Auth] Access token expired/near expiry for account {}, refreshing",
            latest.name
        );
        refresh_chatgpt_tokens_locked(&latest).await
    } else {
        Ok(latest)
    }
}

/// Force-refresh ChatGPT OAuth tokens for an account.
pub async fn refresh_chatgpt_tokens(account: &StoredAccount) -> Result<StoredAccount> {
    if matches!(account.auth_data, AuthData::ApiKey { .. }) {
        return Ok(account.clone());
    }

    let lock = refresh_lock_for(&account.id);
    let _guard = lock.lock().await;

    let latest = reload_account(account)?;

    // Callers usually reach this after seeing the caller's copy of the
    // access token rejected (401) or expired. If another caller already won
    // the race and refreshed while we waited on the lock, the stored access
    // token will have moved on from what we were called with — use that
    // instead of spending the (already-rotated) refresh token a second time.
    let already_refreshed = match (&account.auth_data, &latest.auth_data) {
        (
            AuthData::ChatGPT {
                access_token: called_with,
                ..
            },
            AuthData::ChatGPT {
                access_token: on_disk,
                ..
            },
        ) => called_with != on_disk,
        _ => false,
    };

    if already_refreshed {
        return Ok(latest);
    }

    refresh_chatgpt_tokens_locked(&latest).await
}

/// Does the actual OAuth refresh call and persists the result. Must only be
/// called while holding this account's refresh lock.
async fn refresh_chatgpt_tokens_locked(account: &StoredAccount) -> Result<StoredAccount> {
    let (current_id_token, current_refresh_token, current_account_id) = match &account.auth_data {
        AuthData::ApiKey { .. } => return Ok(account.clone()),
        AuthData::ChatGPT {
            id_token,
            refresh_token,
            account_id,
            ..
        } => (id_token.clone(), refresh_token.clone(), account_id.clone()),
    };

    if current_refresh_token.is_empty() {
        anyhow::bail!("Missing refresh token for account {}", account.name);
    }

    let refreshed = refresh_tokens_with_refresh_token(&current_refresh_token).await?;
    let next_id_token = refreshed.id_token.unwrap_or(current_id_token);
    let next_refresh_token = refreshed
        .refresh_token
        .unwrap_or_else(|| current_refresh_token.clone());

    let claims = parse_chatgpt_id_token_claims(&next_id_token);
    let next_account_id = claims.account_id.or(current_account_id);

    let is_active = load_accounts()?.active_account_id.as_deref() == Some(account.id.as_str());

    let updated = update_account_chatgpt_tokens(
        &account.id,
        next_id_token,
        refreshed.access_token,
        next_refresh_token,
        next_account_id,
        claims.email,
        claims.plan_type,
        claims.subscription_expires_at,
    )?;

    // Keep ~/.codex/auth.json in sync when this is the active account.
    if is_active {
        if let Err(err) = switch_to_account(&updated) {
            println!("[Auth] Failed to sync active auth.json after token refresh: {err}");
        }
    }

    Ok(updated)
}

/// Build a new ChatGPT account from a refresh token.
/// This is used by slim import to recreate full credentials.
pub async fn create_chatgpt_account_from_refresh_token(
    account_name: String,
    refresh_token: String,
) -> Result<StoredAccount> {
    if refresh_token.trim().is_empty() {
        anyhow::bail!("Missing refresh token for account {account_name}");
    }

    let refreshed = refresh_tokens_with_refresh_token(&refresh_token).await?;
    let id_token = refreshed
        .id_token
        .context("Refresh response did not include id_token")?;
    let next_refresh_token = refreshed.refresh_token.unwrap_or(refresh_token);
    let claims = parse_chatgpt_id_token_claims(&id_token);

    Ok(StoredAccount::new_chatgpt(
        account_name,
        claims.email,
        claims.plan_type,
        claims.subscription_expires_at,
        id_token,
        refreshed.access_token,
        next_refresh_token,
        claims.account_id,
    ))
}

fn token_expired_or_near_expiry(access_token: &str) -> bool {
    match parse_jwt_exp(access_token) {
        Some(expiry) => expiry <= Utc::now().timestamp() + EXPIRY_SKEW_SECONDS,
        None => false,
    }
}

fn parse_jwt_exp(token: &str) -> Option<i64> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return None;
    }

    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(parts[1])
        .ok()?;
    let json: serde_json::Value = serde_json::from_slice(&payload).ok()?;
    json.get("exp").and_then(|v| v.as_i64())
}

async fn refresh_tokens_with_refresh_token(refresh_token: &str) -> Result<RefreshTokenResponse> {
    let client = reqwest::Client::new();
    let body = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        urlencoding::encode(refresh_token),
        urlencoding::encode(CLIENT_ID),
    );

    let mut last_send_error = None;
    let mut response = None;

    for attempt in 1..=3u8 {
        match client
            .post(format!("{DEFAULT_ISSUER}/oauth/token"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body.clone())
            .send()
            .await
        {
            Ok(resp) => {
                response = Some(resp);
                break;
            }
            Err(err) => {
                last_send_error = Some(err);
                if attempt < 3 {
                    sleep(Duration::from_millis(250 * u64::from(attempt))).await;
                }
            }
        }
    }

    let response = match response {
        Some(resp) => resp,
        None => {
            let err = last_send_error.context("Failed to send token refresh request")?;
            return Err(err.into());
        }
    };

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        anyhow::bail!("Token refresh failed: {status} - {body}");
    }

    response
        .json::<RefreshTokenResponse>()
        .await
        .context("Failed to parse token refresh response")
}
