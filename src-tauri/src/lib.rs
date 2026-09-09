//! Codex Switcher Plus - Multi-account manager for Codex CLI

pub mod api;
#[cfg(desktop)]
pub mod app_menu;
pub mod auth;
pub mod commands;
pub mod fsutil;
pub mod i18n;
pub mod logutil;
#[cfg(desktop)]
pub mod tray;
pub mod types;
pub mod web;

use commands::{
    ack_close_behavior_prompt, add_account_from_file, cancel_login, check_codex_processes,
    complete_close_behavior, complete_login, delete_account, export_accounts_full_encrypted_file,
    export_accounts_slim_text, get_account_usage_stats, get_active_account_info,
    get_dock_display_mode, get_locale, get_masked_account_ids, get_usage, hide_tray_window,
    import_accounts_full_encrypted_file, import_accounts_slim_text, kill_codex_processes,
    list_accounts, open_main_window, quit_app, refresh_account_metadata,
    refresh_all_accounts_usage, rename_account, report_usage, set_dock_display_mode,
    set_locale, set_masked_account_ids, start_login, switch_account, warmup_account,
    warmup_all_accounts,
};
use tauri::Emitter;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();

    // Two copies of codex-switcher.exe were observed running at the same time,
    // both started from the Explorer shortcut 37 minutes apart. Without a
    // single-instance guard a second click launches a second process instead of
    // surfacing the window that already exists, and that is not merely an
    // untidy duplicate: see the header comment in auth::token_refresh for how a
    // second process races the first for the same single-use refresh token and
    // leaves the account needing a full re-login.
    //
    // tauri-plugin-single-instance has to be registered before every other
    // plugin (Tauri's own guidance), so this block sits ahead of the chain
    // below rather than being appended to it.
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // This app lives in the tray and is routinely closed-to-tray, so
            // the surviving instance usually has no window on screen. Letting
            // the second launch no-op would look exactly like a dead shortcut,
            // so reveal what we already have instead.
            //
            // restore_main_window is the same helper the tray's Open item and
            // the macOS Dock Reopen event call (it hides the tray popup, then
            // shows/unminimizes/focuses the main window). Calling it rather
            // than repeating those steps here keeps a second launch and a tray
            // click from drifting apart later.
            commands::restore_main_window(app);
        }));
    }

    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            // The Codex app keeps refreshing the active account's tokens
            // while we're closed, so our stored copy is routinely stale by
            // the time we start up. Reconcile before anything can spend it.
            if let Err(err) = auth::adopt_external_auth_json_tokens() {
                crate::diag!("[startup] Could not adopt tokens from auth.json: {err}");
            }

            #[cfg(desktop)]
            {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
                app_menu::setup(app.handle())?;
                tray::setup(app.handle())?;
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(desktop)]
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    #[cfg(target_os = "macos")]
                    if commands::should_prompt_for_close_behavior() {
                        let payload = commands::window::next_close_behavior_prompt_payload();
                        let app_handle = tauri::Manager::app_handle(window);
                        commands::window::schedule_close_behavior_prompt_fallback(
                            app_handle.clone(),
                            payload.request_id,
                        );
                        let _ =
                            window.emit(commands::window::CLOSE_BEHAVIOR_REQUESTED_EVENT, payload);
                        return;
                    }
                    commands::hide_main_window(&tauri::Manager::app_handle(window));
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_codex_app,
            // Account management
            list_accounts,
            get_active_account_info,
            add_account_from_file,
            switch_account,
            delete_account,
            rename_account,
            export_accounts_slim_text,
            import_accounts_slim_text,
            export_accounts_full_encrypted_file,
            import_accounts_full_encrypted_file,
            // Masked accounts
            get_masked_account_ids,
            set_masked_account_ids,
            // OAuth
            start_login,
            complete_login,
            cancel_login,
            // Usage
            get_usage,
            get_account_usage_stats,
            refresh_account_metadata,
            refresh_all_accounts_usage,
            warmup_account,
            warmup_all_accounts,
            // Process detection
            check_codex_processes,
            kill_codex_processes,
            // Tray window
            hide_tray_window,
            open_main_window,
            quit_app,
            report_usage,
            get_dock_display_mode,
            set_dock_display_mode,
            get_locale,
            set_locale,
            complete_close_behavior,
            ack_close_behavior_prompt,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                commands::restore_main_window(_app);
            }
        });
}
