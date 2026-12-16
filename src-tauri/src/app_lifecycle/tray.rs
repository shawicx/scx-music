//! Windows 系统托盘：主窗口关闭后只是隐藏，托盘是后台驻留期间唯一的常驻入口（显示 / 退出）。
//!
//! 仅 Windows 启用 —— macOS 关闭窗口后 Dock 图标与 Cmd+Q 仍然可用，不需要托盘。

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Manager,
};

use super::{normalize_locale, reveal_player, Locale};
use crate::commands::settings::read_setting;
use crate::db::Db;

const TRAY_ID: &str = "scx-music";
const SHOW_ITEM_ID: &str = "show";
const QUIT_ITEM_ID: &str = "quit";

/// 托盘菜单项句柄：切换语言时就地改文案
struct TrayMenu {
    show: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

pub fn setup_tray(app: &mut App) -> tauri::Result<()> {
    let locale = current_locale(app.handle());
    let show = MenuItem::with_id(
        app,
        SHOW_ITEM_ID,
        show_label(locale),
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        QUIT_ITEM_ID,
        quit_label(locale),
        true,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    app.manage(TrayMenu { show, quit });

    // 复用窗口图标（icons/32x32.png）：托盘在 100%~200% 缩放下取 16~32px，都能清晰缩放
    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(&app.package_info().name)
        .menu(&menu)
        // 左键唤回窗口，菜单只走右键
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            SHOW_ITEM_ID => reveal_player(app),
            QUIT_ITEM_ID => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                reveal_player(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// 语言设置变更后同步托盘菜单文案（`set_setting` 写入 `language` 时调用）。
pub fn refresh_tray_locale(app: &AppHandle) {
    let locale = current_locale(app);
    if let Some(menu) = app.try_state::<TrayMenu>() {
        let _ = menu.show.set_text(show_label(locale));
        let _ = menu.quit.set_text(quit_label(locale));
    }
}

/// `language` 设置为 `system` / 未设置时按系统语言，否则按设置值（与前端 `initLocale` 一致）。
fn current_locale(app: &AppHandle) -> Locale {
    let setting = app.try_state::<Db>().and_then(|db| {
        let conn = crate::audio::lock_or_recover(&db.0);
        read_setting(&conn, "language").ok().flatten()
    });
    match setting.as_deref() {
        Some(setting) if !setting.is_empty() && setting != "system" => normalize_locale(setting),
        _ => normalize_locale(&sys_locale::get_locale().unwrap_or_default()),
    }
}

fn show_label(locale: Locale) -> &'static str {
    match locale {
        Locale::Zh => "显示主界面",
        Locale::En => "Show main window",
    }
}

fn quit_label(locale: Locale) -> &'static str {
    match locale {
        Locale::Zh => "退出",
        Locale::En => "Quit",
    }
}
