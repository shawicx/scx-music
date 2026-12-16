//! 应用生命周期：窗口关闭拦截、单实例、重启交接、系统托盘。
//!
//! 主窗口的 webview 承载全局快捷键的事件监听（`shortcut-triggered`），销毁后无法重建，
//! 所有快捷键随之失效 —— 所以 `main` / `mini-player` 的关闭按钮一律拦截为「隐藏」而非销毁。
//! 拦截之前，Windows 上点关闭按钮会真正销毁主窗口，而其余三个 `visible: false` 的窗口
//! 仍让进程常驻（Tauri 只在所有窗口销毁后才退出）：界面与任务栏图标全部消失，
//! 只剩任务管理器里的后台进程，且没有任何办法唤回。
//!
//! 隐藏到后台之后的唤回入口：
//! - 再次启动应用 —— 单实例插件通知本进程，由 [`reveal_player`] 呼出窗口
//! - 全局快捷键 `app.toggle-window`（`commands::window::app_toggle_main_window`）
//! - 托盘图标（Windows，[`tray`]）/ Dock 图标（macOS `RunEvent::Reopen`）

use std::{
    fs::{File, OpenOptions, TryLockError},
    path::Path,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow, WindowEvent};

use crate::error::{AppError, AppResult};

#[cfg(target_os = "windows")]
mod tray;
#[cfg(target_os = "windows")]
pub use tray::{refresh_tray_locale, setup_tray};

const MAIN_WINDOW: &str = "main";
const MINI_PLAYER_WINDOW: &str = "mini-player";

/// 关闭迷你窗口时发给它的事件：迷你模式的退出逻辑（落库 + 切窗口）在前端
/// `useMiniPlayer.exit()`，这里只把系统级的关闭意图转交过去。
pub const MINI_PLAYER_CLOSE_REQUESTED_EVENT: &str = "mini-player:close-requested";

/// 非 Windows 平台：无托盘（macOS 有 Dock 图标与 Cmd+Q），空实现保持调用点跨平台。
#[cfg(not(target_os = "windows"))]
pub fn setup_tray(_app: &mut tauri::App) -> tauri::Result<()> {
    Ok(())
}

/// 非 Windows 平台：空实现。
#[cfg(not(target_os = "windows"))]
pub fn refresh_tray_locale(_app: &AppHandle) {}

/// 事件循环回调（`App::run`）。
pub fn on_run_event(app: &AppHandle, event: tauri::RunEvent) {
    match event {
        tauri::RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } => match label.as_str() {
            MAIN_WINDOW => {
                // 关闭 = 隐藏到后台，播放与快捷键继续工作
                api.prevent_close();
                if let Some(main) = app.get_webview_window(MAIN_WINDOW) {
                    let _ = main.hide();
                }
            }
            MINI_PLAYER_WINDOW => {
                // 任务栏 / Alt+F4 关闭迷你窗口 = 退出迷你模式，与自绘关闭按钮同义
                api.prevent_close();
                let _ = app.emit_to(
                    MINI_PLAYER_WINDOW,
                    MINI_PLAYER_CLOSE_REQUESTED_EVENT,
                    (),
                );
            }
            _ => {}
        },
        // macOS：没有任何可见窗口时点击 Dock 图标 / 重新启动应用 → 唤回播放器界面
        // （Windows 没有对应事件，同一诉求由单实例回调承担）
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => reveal_player(app),
        _ => {}
    }
}

/// 把窗口唤到前台：还原最小化 → 显示 → 聚焦。
/// 顺序不能调换 —— tao 的 `set_focus` 对最小化 / 不可见窗口是空操作。
pub fn reveal<R: Runtime>(window: &WebviewWindow<R>) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// 唤回播放器界面：迷你模式（mini 可见、main 隐藏）下唤出 mini，否则唤出主窗口。
pub fn reveal_player(app: &AppHandle) {
    if let Some(mini) = app.get_webview_window(MINI_PLAYER_WINDOW) {
        if mini.is_visible().unwrap_or(false) {
            reveal(&mini);
            return;
        }
    }
    if let Some(main) = app.get_webview_window(MAIN_WINDOW) {
        reveal(&main);
    }
}

/// 重启交接锁文件名（位于 app_data_dir）。
const RELAUNCH_LOCK_FILE: &str = "relaunch.lock";
/// [`relaunch`] 把交接锁路径经此环境变量传给新实例。
const RELAUNCH_LOCK_ENV: &str = "SCX_MUSIC_RELAUNCH_LOCK";
/// 等待上一实例退出的上限，超时则按普通启动继续。
const RELAUNCH_HANDOFF_TIMEOUT: Duration = Duration::from_secs(10);
const RELAUNCH_HANDOFF_POLL: Duration = Duration::from_millis(50);
/// 请求退出后给事件循环的收尾时间，超时强退。
const RELAUNCH_EXIT_GRACE: Duration = Duration::from_secs(3);

/// 本实例持有的交接锁。放进 static 是为了一直持有到进程结束 —— 由 OS 在进程退出时
/// 释放，而这正是「本实例已退出」的判据。
static RELAUNCH_LOCK: Mutex<Option<File>> = Mutex::new(None);

/// 进程入口最先调用：若本进程由 [`relaunch`] 拉起，等上一实例退出（交接锁被 OS 释放）
/// 再继续。必须早于 Builder —— 单实例插件一初始化，发现「已有实例」就会让本进程退出。
pub fn wait_for_relaunch_handoff() {
    let Ok(lock_path) = std::env::var(RELAUNCH_LOCK_ENV) else {
        return;
    };
    // 交接标记只对本次重启生效，不再向下传递
    std::env::remove_var(RELAUNCH_LOCK_ENV);
    let Some(lock) = OpenOptions::new()
        .read(true)
        .write(true)
        .open(Path::new(&lock_path))
        .ok()
    else {
        return;
    };
    if !wait_until_unlocked(&lock, RELAUNCH_HANDOFF_TIMEOUT) {
        eprintln!("[lifecycle] timed out waiting for the previous instance to exit");
    }
}

/// 重启应用（更新安装后调用）。
///
/// 不能「拉起新进程后直接退出」：新实例启动时本进程多半还没退干净，单实例插件会把它
/// 当成第二次启动 —— 通知完本进程就自行退出，结果新旧实例都不剩。所以本进程先持有
/// 交接锁直到进程结束，新实例在 [`wait_for_relaunch_handoff`] 里等锁释放再初始化单实例。
pub async fn relaunch(app: &AppHandle) -> AppResult<()> {
    let lock_path = app
        .path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(RELAUNCH_LOCK_FILE));
    if let Some(file) = lock_path.as_deref().and_then(lock_handoff_file) {
        *RELAUNCH_LOCK.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
    }

    let env = app.env();
    let spawned = tauri::process::current_binary(&env).and_then(|exe| {
        let mut command = Command::new(exe);
        command.args(env.args_os.iter().skip(1));
        if let Some(path) = &lock_path {
            command.env(RELAUNCH_LOCK_ENV, path);
        }
        command.spawn().map(|_| ())
    });
    if let Err(e) = spawned {
        // 新实例没拉起来就不能退出，否则应用直接消失
        *RELAUNCH_LOCK.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return Err(AppError::OperationFailed(format!(
            "无法启动新实例: {e}"
        )));
    }

    app.exit(0);
    // exit 只是向事件循环发请求；本函数跑在异步命令线程上，事件循环万一没能退出，
    // 由看门狗兜底强退，免得留下一个没有界面的进程
    std::thread::spawn(|| {
        std::thread::sleep(RELAUNCH_EXIT_GRACE);
        std::process::exit(0);
    });
    std::future::pending::<()>().await;
    Ok(())
}

/// 打开交接锁文件并加独占锁；拿不到（文件系统不支持 / 已被占用）返回 None。
fn lock_handoff_file(path: &Path) -> Option<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

/// 轮询到锁可获取（持有者已退出）为止；超时返回 false。
/// 文件系统不支持锁时无法判断，按已释放处理。
fn wait_until_unlocked(lock: &File, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match lock.try_lock() {
            Ok(()) => {
                let _ = lock.unlock();
                return true;
            }
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(RELAUNCH_HANDOFF_POLL);
            }
            Err(TryLockError::WouldBlock) => return false,
            Err(TryLockError::Error(_)) => return true,
        }
    }
}

/// 托盘菜单文案语言，与前端 `useI18n.normalizeLocale` 同规则。
#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locale {
    Zh,
    En,
}

/// `zh*` → 中文，`en*` → 英文，其余回退中文。
#[cfg(any(target_os = "windows", test))]
fn normalize_locale(raw: &str) -> Locale {
    if raw.starts_with("en") {
        Locale::En
    } else {
        Locale::Zh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_locale_follows_frontend_rule() {
        assert_eq!(normalize_locale("zh-CN"), Locale::Zh);
        assert_eq!(normalize_locale("en"), Locale::En);
        assert_eq!(normalize_locale("en-US"), Locale::En);
        // 其余语言一律回退中文
        assert_eq!(normalize_locale("ja-JP"), Locale::Zh);
        assert_eq!(normalize_locale(""), Locale::Zh);
    }

    /// 交接锁要等持有者释放后才拿得到；超时如实返回 false
    #[test]
    fn wait_until_unlocked_blocks_until_holder_releases() {
        let dir = std::env::temp_dir().join(format!("scx-music-relaunch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(RELAUNCH_LOCK_FILE);

        let holder = lock_handoff_file(&path).expect("acquire handoff lock");
        let waiter = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        assert!(!wait_until_unlocked(&waiter, Duration::from_millis(120)));

        drop(holder);
        assert!(wait_until_unlocked(&waiter, Duration::from_secs(5)));

        drop(waiter);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
