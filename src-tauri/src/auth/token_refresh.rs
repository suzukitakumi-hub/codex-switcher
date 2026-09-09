//! ChatGPT OAuth token refresh helpers

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::Instant;

use anyhow::{Context, Result};
use base64::Engine;
use chrono::Utc;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::{sleep, Duration};

use super::{
    adopt_external_auth_json_tokens, get_account, get_config_dir, load_accounts, switch_to_account,
    update_account_chatgpt_tokens,
};
use crate::fsutil::FileLock;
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
///
/// Note what this static cannot do. It is process-local, so it only coordinates
/// tasks inside one copy of the app. Two copies were later found running at
/// once — the app had no single-instance guard, so a second click on the
/// Explorer shortcut simply started a second process — and two processes get two
/// independent lock tables that know nothing about each other. Each one
/// evaluates warmup on its own 30-second timer and polls usage on its own
/// schedule, so they raced to spend the same single-use refresh token and the
/// loser got `refresh_token_reused` → 401 → a dead stored token and a forced
/// re-login. That is the same race this static fixed in v0.3.1, reappearing one
/// level up.
///
/// The fix has two halves: a single-instance guard so a second process is not
/// normally started at all (see `lib.rs`), and the per-account cross-process
/// file lock below for every case that guard does not cover — the `codex-web`
/// binary, an app started before the guard shipped, or any other holder of the
/// same `~/.codex-switcher/accounts.json`.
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

/// How long to wait for another process to finish its refresh before going
/// ahead without the cross-process lock.
///
/// A refresh is one HTTP round trip to auth.openai.com plus an atomic write, so
/// a healthy holder releases in well under a second. The ceiling is set by
/// `refresh_tokens_with_refresh_token`, which retries a failed send up to three
/// times with backoff, so a holder on a bad network can legitimately hold the
/// lock for several seconds.
const CROSS_PROCESS_LOCK_TIMEOUT: Duration = Duration::from_secs(15);

/// Poll interval while waiting. `FileLock::try_acquire` never blocks, so this is
/// a plain async sleep and does not tie up a runtime worker. OS advisory locks
/// have no "wait with a timeout" primitive, which is why this polls rather than
/// taking a blocking lock and hoping it returns.
const CROSS_PROCESS_LOCK_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Path of the cross-process refresh lock file for one account.
///
/// Keyed per account, exactly like `ACCOUNT_REFRESH_LOCKS`: two different
/// accounts have unrelated refresh tokens, so refreshing one must never wait on
/// the other. Lock files live in a `locks/` subdirectory of the config
/// directory that `get_config_dir` already resolves, so they land beside
/// `accounts.json` in whichever home directory this user actually has and stay
/// out of the way of the config files themselves.
fn cross_process_refresh_lock_path(account_id: &str) -> Result<PathBuf> {
    // Account ids are generated as UUIDs, but accounts.json is a hand-editable
    // file, so nothing guarantees that. Reduce the id to characters that are
    // safe in a filename rather than trusting it to be one.
    let safe_id: String = account_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    Ok(get_config_dir()?
        .join("locks")
        .join(format!("refresh-{safe_id}.lock")))
}

/// Take the cross-process refresh lock for one account, waiting up to
/// `CROSS_PROCESS_LOCK_TIMEOUT`.
///
/// `None` means we are proceeding *without* the lock. That is deliberate: the
/// point of this lock is to save a refresh token, and hanging a user-visible
/// action forever — or failing it outright — because some other process is
/// wedged or because the lock file is unusable would be a worse outcome than the
/// duplicate refresh it is trying to prevent. Every caller still re-reads the
/// account from disk before deciding to refresh, so the unlocked path is exactly
/// the pre-existing behavior rather than something new and worse.
///
/// Logging here goes through `diag!` rather than `println!` on purpose: the
/// Windows release binary has no console, where `println!` panics on the failed
/// write (see `logutil`). A panic on the give-up path would turn this function's
/// whole "degrade gracefully" contract into a hard failure.
async fn acquire_cross_process_refresh_lock(account: &StoredAccount) -> Option<FileLock> {
    let path = match cross_process_refresh_lock_path(&account.id) {
        Ok(path) => path,
        Err(err) => {
            crate::diag!(
                "[Auth] Could not resolve the refresh lock path for account {}, \
                 continuing without cross-process coordination: {err}",
                account.name
            );
            return None;
        }
    };

    let deadline = Instant::now() + CROSS_PROCESS_LOCK_TIMEOUT;

    loop {
        match FileLock::try_acquire(&path) {
            Ok(Some(lock)) => return Some(lock),
            Ok(None) => {}
            Err(err) => {
                crate::diag!(
                    "[Auth] Refresh lock {} is unusable, continuing without \
                     cross-process coordination: {err}",
                    path.display()
                );
                return None;
            }
        }

        if Instant::now() >= deadline {
            // Loud on purpose. Reaching here means another process held this
            // account's refresh lock for the entire timeout, which normally
            // means a second copy of the app is running and is the situation
            // that kills refresh tokens.
            crate::diag!(
                "[Auth] WARNING: waited {}s for another process to finish refreshing account {} \
                 and gave up; proceeding without the cross-process lock. Another copy of Codex \
                 Switcher is probably running — close it, because concurrent refreshes can \
                 invalidate this account's refresh token and force a re-login.",
                CROSS_PROCESS_LOCK_TIMEOUT.as_secs(),
                account.name
            );
            return None;
        }

        sleep(CROSS_PROCESS_LOCK_POLL_INTERVAL).await;
    }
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

    // Nested inside the process-local mutex rather than replacing it. The two
    // locks solve different problems and both are needed: the mutex above is
    // the cheap, correct way to serialize the many tasks *inside* this process
    // (usage polling, warmup, account stats), while the file lock below is the
    // only thing that can serialize us against a *second process* holding the
    // same accounts.json. Doing it in this order also means the many in-process
    // callers collapse into a single file-lock acquisition instead of all
    // queueing on the filesystem.
    let _cross_process_guard = acquire_cross_process_refresh_lock(account).await;

    // Another caller may have refreshed this account while we waited on the
    // locks; always decide freshness from the latest tokens on disk. Kept
    // *inside* the file lock, which is what makes losing the race cheap: by the
    // time we get here the winner has already persisted its new tokens, so we
    // read them and return without spending anything.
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

    // Same nesting as ensure_chatgpt_tokens_fresh: process-local mutex first,
    // then the cross-process file lock, then the on-disk re-check below. This
    // is the path that actually spends the refresh token, so it is the one that
    // most needs to be exclusive against a second process.
    let _cross_process_guard = acquire_cross_process_refresh_lock(account).await;

    let latest = reload_account(account)?;

    // Callers usually reach this after seeing the caller's copy of the
    // access token rejected (401) or expired. If another caller already won
    // the race and refreshed while we waited on the lock, the stored access
    // token will have moved on from what we were called with — use that
    // instead of spending the (already-rotated) refresh token a second time.
    //
    // With the file lock held, "another caller" now covers another *process*
    // too, so this check is what turns a lost cross-process race into a free
    // token read instead of a `refresh_token_reused` failure.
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
