use crate::db::Db;
use crate::error::{AppError, AppResult};
use rusqlite::params;
use std::collections::HashMap;

/// set_setting 允许的 key 前缀（动态子键，如 shortcut.media.play-pause）
const ALLOWED_KEY_PREFIXES: &[&str] = &[
    "mini-player.",
    "desktop-lyrics.",
    "shortcut.",
    "lyric.offset.",
];

/// set_setting 允许的精确 key（无子键）
const ALLOWED_EXACT_KEYS: &[&str] = &[
    "language",
    "theme",
    "theme_color",
    "theme_mode",
    // 专辑封面动态取色（useTheme.ts）
    "dynamic_color",
    "visualization_style",
    "visualization_enabled",
    "output_device",
    // 音效（EQ 预设）
    "eq_preset",
    "eq_enabled",
    // 库视图状态持久化（useLibrary.ts）
    "activePlaylistId",
    "displayMode",
    "currentSongId",
    // 启动恢复播放（useStartupOptions / App.vue）
    "last_position",
    "restore_last_playback",
];

fn validate_setting_key(key: &str) -> AppResult<()> {
    if ALLOWED_EXACT_KEYS.contains(&key) {
        return Ok(());
    }
    for prefix in ALLOWED_KEY_PREFIXES {
        // 前缀匹配要求 key 长度严格大于 prefix，确保存在非空子键
        // （否则 "shortcut." 这样的空后缀会绕过验证）
        if key.len() > prefix.len() && key.starts_with(prefix) {
            return Ok(());
        }
    }
    Err(AppError::InvalidArgument(format!(
        "Unknown setting key (not in whitelist): {}",
        key
    )))
}

#[tauri::command]
pub fn get_system_locale() -> String {
    sys_locale::get_locale().unwrap_or_else(|| "zh-CN".to_string())
}

#[tauri::command]
pub fn get_all_settings(db: tauri::State<'_, Db>) -> AppResult<HashMap<String, String>> {
    let conn = crate::audio::lock_or_recover(&db.0);
    let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
    let map: HashMap<String, String> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(map)
}

/// 读取单个设置项（settings 表）。IPC 命令与非命令调用方（托盘菜单语言）共用。
pub fn read_setting(conn: &rusqlite::Connection, key: &str) -> AppResult<Option<String>> {
    let result = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .ok();
    Ok(result)
}

#[tauri::command]
pub fn get_setting(db: tauri::State<'_, Db>, key: String) -> AppResult<Option<String>> {
    let conn = crate::audio::lock_or_recover(&db.0);
    read_setting(&conn, &key)
}

#[tauri::command]
pub fn set_setting(
    app: tauri::AppHandle,
    db: tauri::State<'_, Db>,
    key: String,
    value: String,
) -> AppResult<()> {
    validate_setting_key(&key)?;
    let conn = crate::audio::lock_or_recover(&db.0);
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![key, value],
    )?;
    // 先释放 Db 锁：托盘菜单刷新会重新读库，同线程二次加锁会死锁
    drop(conn);
    // 托盘菜单文案不经过前端 i18n，语言切换时单独同步
    if key == "language" {
        crate::app_lifecycle::refresh_tray_locale(&app);
    }
    Ok(())
}

/// 批量写入窗口位置(逻辑坐标)。合并两次 set_setting 为单次 IPC,
/// 用于窗口拖动持久化(debounce 后触发)。key_x/key_y 必须通过白名单校验。
#[tauri::command]
pub fn set_window_position(
    db: tauri::State<'_, Db>,
    key_x: String,
    key_y: String,
    value_x: String,
    value_y: String,
) -> AppResult<()> {
    // 复用白名单校验:确保 key_x/key_y 都是合法的持久化键
    validate_setting_key(&key_x)?;
    validate_setting_key(&key_y)?;
    let conn = crate::audio::lock_or_recover(&db.0);
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![key_x, value_x],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![key_y, value_y],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_keys_are_accepted() {
        assert!(validate_setting_key("language").is_ok());
        assert!(validate_setting_key("theme").is_ok());
        assert!(validate_setting_key("theme_color").is_ok());
        assert!(validate_setting_key("theme_mode").is_ok());
        assert!(validate_setting_key("dynamic_color").is_ok());
        assert!(validate_setting_key("visualization_style").is_ok());
        assert!(validate_setting_key("visualization_enabled").is_ok());
        assert!(validate_setting_key("output_device").is_ok());
        assert!(validate_setting_key("activePlaylistId").is_ok());
        assert!(validate_setting_key("displayMode").is_ok());
        assert!(validate_setting_key("currentSongId").is_ok());
        assert!(validate_setting_key("last_position").is_ok());
        assert!(validate_setting_key("restore_last_playback").is_ok());
        assert!(validate_setting_key("eq_preset").is_ok());
        assert!(validate_setting_key("eq_enabled").is_ok());
    }

    #[test]
    fn prefix_keys_are_accepted() {
        assert!(validate_setting_key("mini-player.active").is_ok());
        assert!(validate_setting_key("mini-player.position-x").is_ok());
        assert!(validate_setting_key("desktop-lyrics.locked").is_ok());
        assert!(validate_setting_key("desktop-lyrics.color-current").is_ok());
        assert!(validate_setting_key("shortcut.media.play-pause").is_ok());
        assert!(validate_setting_key("shortcut.media.play-pause.enabled").is_ok());
        assert!(validate_setting_key("lyric.offset.abc123").is_ok());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(validate_setting_key("foo").is_err());
        assert!(validate_setting_key("evil-key").is_err());
        assert!(validate_setting_key("admin-password").is_err());
        // 前缀必须以点结尾 —— 不带点的"shortcut"应被拒绝（避免绕过）
        assert!(validate_setting_key("shortcut").is_err());
        assert!(validate_setting_key("mini-player").is_err());
        assert!(validate_setting_key("desktop-lyrics").is_err());
        // 空后缀也不应通过
        assert!(validate_setting_key("shortcut.").is_err());
    }

    /// 防止精确 key 与前缀意外重合（如未来有人加了 "shortcut" 精确 key 会破坏"精确先于前缀"语义）
    #[test]
    fn no_exact_key_starts_with_any_prefix() {
        for exact in ALLOWED_EXACT_KEYS {
            for prefix in ALLOWED_KEY_PREFIXES {
                assert!(
                    !exact.starts_with(prefix),
                    "Exact key '{}' starts with prefix '{}' — 会破坏匹配语义",
                    exact,
                    prefix
                );
            }
        }
    }
}
