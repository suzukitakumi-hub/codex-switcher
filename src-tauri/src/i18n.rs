//! Localized strings for native menus (tray right-click menu, OS menu bar).
//!
//! The frontend has its own locale/dictionary system (src/lib/i18n) for the
//! webview UI. This is a separate, much smaller string table for the native
//! menu items tauri builds directly in Rust, which the frontend can't reach.
//! OS-provided `PredefinedMenuItem`s (About, Quit, Undo, ...) are localized
//! by the OS itself and are out of scope here.

use crate::types::AppLocale;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuStringKey {
    NoAccountsConfigured,
    OpenApp,
    Quit,
    TrayItemTray,
    TrayItemIconAndSession,
    TrayItemHourlyWeekly,
    TrayItemHidden,
    DockItemDockIcon,
    DockItemShowInDock,
    DockItemMenuBarOnly,
    MenuSettings,
    MenuWindow,
    MenuHelp,
    MenuFile,
    MenuEdit,
    MenuView,
}

pub fn tr(locale: AppLocale, key: MenuStringKey) -> &'static str {
    match (locale, key) {
        (AppLocale::En, MenuStringKey::NoAccountsConfigured) => "No accounts configured",
        (AppLocale::Ja, MenuStringKey::NoAccountsConfigured) => "アカウントが設定されていません",

        (AppLocale::En, MenuStringKey::OpenApp) => "Open Codex Switcher Plus",
        (AppLocale::Ja, MenuStringKey::OpenApp) => "Codex Switcher Plus を開く",

        (AppLocale::En, MenuStringKey::Quit) => "Quit",
        (AppLocale::Ja, MenuStringKey::Quit) => "終了",

        (AppLocale::En, MenuStringKey::TrayItemTray) => "Tray",
        (AppLocale::Ja, MenuStringKey::TrayItemTray) => "トレイ表示",

        (AppLocale::En, MenuStringKey::TrayItemIconAndSession) => "Icon + Session",
        (AppLocale::Ja, MenuStringKey::TrayItemIconAndSession) => "アイコン + セッション",

        (AppLocale::En, MenuStringKey::TrayItemHourlyWeekly) => "Hourly + Weekly",
        (AppLocale::Ja, MenuStringKey::TrayItemHourlyWeekly) => "時間 + 週間",

        (AppLocale::En, MenuStringKey::TrayItemHidden) => "Hidden",
        (AppLocale::Ja, MenuStringKey::TrayItemHidden) => "非表示",

        (AppLocale::En, MenuStringKey::DockItemDockIcon) => "Dock Icon",
        (AppLocale::Ja, MenuStringKey::DockItemDockIcon) => "Dockアイコン",

        (AppLocale::En, MenuStringKey::DockItemShowInDock) => "Show in Dock",
        (AppLocale::Ja, MenuStringKey::DockItemShowInDock) => "Dockに表示",

        (AppLocale::En, MenuStringKey::DockItemMenuBarOnly) => "Menu Bar Only",
        (AppLocale::Ja, MenuStringKey::DockItemMenuBarOnly) => "メニューバーのみ",

        (AppLocale::En, MenuStringKey::MenuSettings) => "Settings",
        (AppLocale::Ja, MenuStringKey::MenuSettings) => "設定",

        (AppLocale::En, MenuStringKey::MenuWindow) => "Window",
        (AppLocale::Ja, MenuStringKey::MenuWindow) => "ウインドウ",

        (AppLocale::En, MenuStringKey::MenuHelp) => "Help",
        (AppLocale::Ja, MenuStringKey::MenuHelp) => "ヘルプ",

        (AppLocale::En, MenuStringKey::MenuFile) => "File",
        (AppLocale::Ja, MenuStringKey::MenuFile) => "ファイル",

        (AppLocale::En, MenuStringKey::MenuEdit) => "Edit",
        (AppLocale::Ja, MenuStringKey::MenuEdit) => "編集",

        (AppLocale::En, MenuStringKey::MenuView) => "View",
        (AppLocale::Ja, MenuStringKey::MenuView) => "表示",
    }
}
