//! 专辑封面按需提取与文件缓存。
//!
//! 管线：查 songs 表拿 file_path → 缓存目录查 `{song_id}.{ext}` → `{song_id}.none` 负缓存
//! 未过期直接判无 → 未命中用 Lofty 提取内嵌 picture → 写缓存；内嵌也没有 → 在线查询
//! （`online_metadata`，iTunes）下载封面写缓存。与歌词的「缓存 → 内嵌 → 在线」同构。
//!
//! 负缓存：在线确认无结果写 `{song_id}.none`（内容为写入时间的 Unix 秒），
//! `NEGATIVE_CACHE_TTL_SECS` 后过期重查；旧版空内容标记视为已过期，存量 `.none` 下次
//! 访问自动走在线。网络错误/熔断不写标记，下次请求重试。同一首歌多窗口并发请求用
//! 每歌曲异步锁合并，只查一次在线。
//!
//! 专辑回写：在线命中专辑名且歌曲 album 仍是占位值时写入 songs 表并广播
//! `song:metadata_updated`；在线封面写入后广播 `cover:updated` 让前端重取。
//!
//! 设计：本地层级（缓存/内嵌/负缓存）为接收 `&Path` 的纯函数，便于离线单测；
//! 在线层在 `resolve_cover` 编排，命令层只负责 State/AppHandle 参数。

use crate::commands::online_metadata;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Emitter;

/// 在线确认无封面后的负缓存有效期（秒），与歌词一致。
const NEGATIVE_CACHE_TTL_SECS: i64 = 7 * 24 * 60 * 60;
/// 扫描时缺失专辑标签写入的占位值（`lib.rs::scan_dir`），在线专辑名只补这种。
const UNKNOWN_ALBUM: &str = "Unknown Album";

fn is_album_placeholder(album: &str) -> bool {
    album.is_empty() || album == UNKNOWN_ALBUM
}

/// 封面缓存统计。
#[derive(Serialize, Default, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CoverCacheStats {
    pub total: i64,
    pub size_bytes: i64,
}

/// `refresh_song_cover` 的返回值。
#[derive(Serialize, Default, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CoverRefreshResult {
    pub found: bool,
    /// 本次回写进 songs 表的专辑名（歌曲原有专辑时为 null）。
    pub album: Option<String>,
}

/// `song:metadata_updated` 事件 payload。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MetadataUpdated {
    pub song_id: String,
    pub album: String,
}

/// 在线查询与专辑回写需要的歌曲信息。歌曲不存在返回 Ok(None)。
struct SongInput {
    file_path: String,
    title: String,
    artist: String,
    album: String,
    duration_secs: f64,
}

fn song_input(conn: &Connection, song_id: &str) -> AppResult<Option<SongInput>> {
    let row = conn.query_row(
        "SELECT file_path, title, artist, album, duration_secs FROM songs WHERE id = ?1",
        params![song_id],
        |row| {
            Ok(SongInput {
                file_path: row.get(0)?,
                title: row.get(1)?,
                artist: row.get(2)?,
                album: row.get(3)?,
                duration_secs: row.get(4)?,
            })
        },
    );
    match row {
        Ok(input) => Ok(Some(input)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// 用 Lofty 提取内嵌封面。解析失败/无 picture 返回 None。
fn extract_embedded_cover(file_path: &str) -> Option<(Vec<u8>, String)> {
    use lofty::config::ParseOptions;
    use lofty::file::TaggedFileExt;
    use lofty::probe::Probe;

    let file = std::fs::File::open(file_path).ok()?;
    // read_properties(false)：只读元数据区，跳过音频帧扫描，大文件更快
    let tagged = Probe::new(file)
        .options(ParseOptions::new().read_properties(false))
        .guess_file_type() // read() 不会自动猜格式，必须显式调用
        .ok()?
        .read()
        .ok()?;
    let tag = tagged.primary_tag()?;
    let pic = tag.pictures().first()?;
    let mime = pic
        .mime_type()
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "image/jpeg".to_string());
    Some((pic.data().to_vec(), mime))
}

/// mime → 缓存文件扩展名。
fn ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/tiff" => "tif",
        "image/bmp" => "bmp",
        "image/gif" => "gif",
        _ => "jpg",
    }
}

/// 下载的封面字节 → 扩展名（按魔数判断实际格式，不信任服务端 mime）。
fn ext_for_bytes(bytes: &[u8]) -> &'static str {
    image::guess_format(bytes)
        .map(|f| ext_for_mime(f.to_mime_type()))
        .unwrap_or("jpg")
}

/// 缓存命中：扫描目录找 `{song_id}.{ext}`（ext 未知，需前缀匹配）。
fn cached_cover(covers_dir: &Path, song_id: &str) -> Option<Vec<u8>> {
    let prefix = format!("{song_id}.");
    for entry in std::fs::read_dir(covers_dir).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&prefix) && !name.ends_with(".none") {
            return std::fs::read(entry.path()).ok();
        }
    }
    None
}

/// 封面负缓存标记：在线确认无封面。以 `.none` 结尾，`cached_cover` 的扫描据此跳过。
fn cover_marker(covers_dir: &Path, song_id: &str) -> PathBuf {
    covers_dir.join(format!("{song_id}.none"))
}

/// 专辑名负缓存标记：有封面但专辑是占位值的歌，在线确认查不到专辑名。
fn album_marker(covers_dir: &Path, song_id: &str) -> PathBuf {
    covers_dir.join(format!("{song_id}.album.none"))
}

/// 写负缓存标记，内容为写入时间（Unix 秒）。
fn write_marker(marker: &Path, now: i64) {
    let _ = std::fs::write(marker, now.to_string());
}

/// 负缓存是否有效（未过期）。无标记、内容为空（旧版标记）或已过 TTL 均为 false。
fn marker_fresh(marker: &Path, now: i64) -> bool {
    let Ok(content) = std::fs::read_to_string(marker) else {
        return false;
    };
    match content.trim().parse::<i64>() {
        Ok(t) => now.saturating_sub(t) < NEGATIVE_CACHE_TTL_SECS,
        Err(_) => false,
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 本地层级的结果。
#[derive(Debug, PartialEq)]
enum Local {
    /// 命中缓存文件或内嵌封面（内嵌命中已写入缓存）。
    Hit(Vec<u8>),
    /// 负缓存未过期：确认无封面，不必查在线。
    NegativeCached,
    /// 本地没有：内嵌提取不到，或负缓存已过期/为旧版标记，交给在线层。
    Miss,
}

/// 本地层级：缓存文件 → 负缓存（未过期）→ 内嵌提取（命中写缓存）。不写负缓存标记。
fn local_cover(covers_dir: &Path, file_path: &str, song_id: &str, now: i64) -> Local {
    if let Some(bytes) = cached_cover(covers_dir, song_id) {
        return Local::Hit(bytes);
    }
    if marker_fresh(&cover_marker(covers_dir, song_id), now) {
        return Local::NegativeCached;
    }
    match extract_embedded_cover(file_path) {
        Some((bytes, mime)) => {
            let _ = std::fs::write(
                covers_dir.join(format!("{song_id}.{}", ext_for_mime(&mime))),
                &bytes,
            );
            Local::Hit(bytes)
        },
        None => Local::Miss,
    }
}

/// 写封面缓存文件、清掉负缓存标记。
fn write_cover_file(covers_dir: &Path, song_id: &str, ext: &str, bytes: &[u8]) {
    let _ = std::fs::write(covers_dir.join(format!("{song_id}.{ext}")), bytes);
    let _ = std::fs::remove_file(cover_marker(covers_dir, song_id));
}

/// 删除某歌曲的缓存封面与负缓存标记（重新匹配前调用，避免新旧封面并存）。
fn remove_cached_cover(covers_dir: &Path, song_id: &str) {
    let prefix = format!("{song_id}.");
    if let Ok(entries) = std::fs::read_dir(covers_dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// 在线专辑名回写 songs 表（仅当现有值是占位值）。返回是否写入；写入成功广播
/// `song:metadata_updated`。
fn fill_album(db: &Db, app: &tauri::AppHandle, song_id: &str, album: &str) -> AppResult<bool> {
    let updated = {
        let conn = crate::audio::lock_or_recover(&db.0);
        conn.execute(
            "UPDATE songs SET album = ?1 WHERE id = ?2 AND (album = '' OR album = ?3)",
            params![album, song_id, UNKNOWN_ALBUM],
        )?
    };
    if updated > 0 {
        app.emit(
            "song:metadata_updated",
            MetadataUpdated {
                song_id: song_id.to_string(),
                album: album.to_string(),
            },
        )?;
    }
    Ok(updated > 0)
}

/// 每歌曲一把异步锁：多窗口同时请求同一首歌的封面时只触发一次在线查询，其余等锁后
/// 命中缓存。数量按曲库规模自然有界。
static SONG_LOCKS: OnceLock<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();

fn song_lock(song_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    SONG_LOCKS
        .get_or_init(|| std::sync::Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(song_id.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// 封面解析结果。
#[derive(Default)]
struct Resolved {
    bytes: Option<Vec<u8>>,
    /// 本次在线回写进 songs 表的专辑名。
    album_filled: Option<String>,
}

/// 封面管线的在线层编排（不依赖 Tauri，便于用假 lookup 单测）。
///
/// `lookup` 执行在线查询；`on_album` 回写专辑名（返回是否写入）；`on_cover` 在新封面写入
/// 后调用（作废主色缓存 + 广播）。
///
/// `force` 为真跳过本地缓存与负缓存（手动重新匹配）：在线优先、内嵌兜底，避免把已有的
/// 内嵌封面丢成 none（与 `refresh_lyrics` 同策略）。在线确认无结果才写负缓存；网络错误/
/// 熔断不写，下次请求自动重试。
#[allow(clippy::too_many_arguments)]
async fn resolve_cover_with<F, Fut>(
    input: &SongInput,
    covers_dir: &Path,
    song_id: &str,
    force: bool,
    lookup: F,
    mut on_album: impl FnMut(&str) -> bool,
    mut on_cover: impl FnMut(),
    on_album_lookup: impl FnOnce(),
) -> Resolved
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = AppResult<Option<online_metadata::OnlineMatch>>>,
{
    let album_needed = is_album_placeholder(&input.album);
    if force {
        remove_cached_cover(covers_dir, song_id);
    } else {
        match local_cover(covers_dir, &input.file_path, song_id, unix_now()) {
            Local::Hit(bytes) => {
                // 有封面但专辑是占位值：交给调用方后台补专辑名，不阻塞封面返回
                if album_needed {
                    on_album_lookup();
                }
                return Resolved { bytes: Some(bytes), album_filled: None };
            },
            Local::NegativeCached => return Resolved::default(),
            Local::Miss => {},
        }
    }

    let online = lookup().await;
    let album_filled = match &online {
        Ok(Some(m)) => m
            .album
            .as_deref()
            .and_then(|album| on_album(album).then(|| album.to_string())),
        _ => None,
    };
    // 网络错误/熔断：不缓存负结果
    let online_failed = online.is_err();
    match online {
        Ok(Some(m)) => {
            if let Some(bytes) = m.cover {
                write_cover_file(covers_dir, song_id, ext_for_bytes(&bytes), &bytes);
                on_cover();
                return Resolved { bytes: Some(bytes), album_filled };
            }
        },
        _ => {},
    }

    if force {
        if let Some((bytes, mime)) = extract_embedded_cover(&input.file_path) {
            write_cover_file(covers_dir, song_id, ext_for_mime(&mime), &bytes);
            on_cover();
            return Resolved { bytes: Some(bytes), album_filled };
        }
    }
    if !online_failed {
        write_marker(&cover_marker(covers_dir, song_id), unix_now());
    }
    Resolved { bytes: None, album_filled }
}

/// 有封面但专辑是占位值时的后台补全：只查专辑名、不下载封面。确认无结果写
/// `{song_id}.album.none` 负缓存（TTL 同封面）；网络错误不写，下次请求重试。
async fn fill_album_online(
    app: tauri::AppHandle,
    song_id: String,
    title: String,
    artist: String,
    duration_secs: f64,
) {
    use tauri::Manager;
    let Ok(dir) = covers_dir(&app) else { return };
    let lock = song_lock(&song_id);
    let _guard = lock.lock().await;
    let marker = album_marker(&dir, &song_id);
    if marker_fresh(&marker, unix_now()) {
        return;
    }
    let lookup = online_metadata::lookup_online(online_metadata::OnlineQuery {
        title: &title,
        artist: &artist,
        album: None,
        duration_secs,
        priority: false,
        want_cover: false,
    })
    .await;
    match lookup {
        Ok(Some(m)) => {
            let db = app.state::<Db>();
            if let Some(album) = m.album.as_deref() {
                let _ = fill_album(db.inner(), &app, &song_id, album);
            }
            write_marker(&marker, unix_now());
        },
        Ok(None) => write_marker(&marker, unix_now()),
        Err(_) => {},
    }
}

/// 持有歌曲锁后的完整管线：读歌曲信息 → `resolve_cover_with`（在线查询 + 专辑回写 + 事件
/// 广播）。歌曲不存在返回空结果。`priority` 见 `online_metadata` 模块文档。
async fn resolve_cover(
    db: &Db,
    app: &tauri::AppHandle,
    covers_dir: &Path,
    song_id: &str,
    priority: bool,
    force: bool,
) -> Resolved {
    let input = {
        let conn = crate::audio::lock_or_recover(&db.0);
        match song_input(&conn, song_id) {
            Ok(Some(input)) => input,
            _ => return Resolved::default(),
        }
    };
    let tag_album = (!is_album_placeholder(&input.album)).then_some(input.album.as_str());
    let (title, artist) = (input.title.clone(), input.artist.clone());
    let (id, t, a, d) = (
        song_id.to_string(),
        title.clone(),
        artist.clone(),
        input.duration_secs,
    );
    resolve_cover_with(
        &input,
        covers_dir,
        song_id,
        force,
        || {
            online_metadata::lookup_online(online_metadata::OnlineQuery {
                title: &title,
                artist: &artist,
                album: tag_album,
                duration_secs: input.duration_secs,
                priority,
                want_cover: true,
            })
        },
        |album| fill_album(db, app, song_id, album).unwrap_or(false),
        || {
            // 新封面作废主色记忆，让下次取色重算
            accent_cache().lock().unwrap().remove(song_id);
            let _ = app.emit("cover:updated", song_id);
        },
        || {
            tauri::async_runtime::spawn(fill_album_online(app.clone(), id, t, a, d));
        },
    )
    .await
}

// ===== 命令层（薄包装：State/AppHandle → 纯函数参数） =====

/// 缓存目录路径（不存在则创建）。
fn covers_dir(app: &tauri::AppHandle) -> AppResult<PathBuf> {
    use tauri::Manager;
    let dir = app.path().app_cache_dir()?.join("covers");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// 获取歌曲封面（raw bytes）。空 body = 无封面（歌曲不存在/无内嵌封面且在线也无）。
///
/// `priority`：当前播放歌曲传 true，走前台通道不排在曲库网格的批量在线查询后面。
///
/// 用 `tauri::ipc::Response` 走 raw 通道（Vec<u8> 直传，前端收 ArrayBuffer），
/// 避免封面字节被 serde JSON 数列化（~4 倍膨胀）。
#[tauri::command]
pub async fn get_song_cover(
    db: tauri::State<'_, Db>,
    app: tauri::AppHandle,
    song_id: String,
    priority: Option<bool>,
) -> AppResult<tauri::ipc::Response> {
    let dir = covers_dir(&app)?;
    let lock = song_lock(&song_id);
    let _guard = lock.lock().await;
    let resolved =
        resolve_cover(db.inner(), &app, &dir, &song_id, priority.unwrap_or(false), false).await;
    Ok(tauri::ipc::Response::new(resolved.bytes.unwrap_or_default()))
}

/// 手动重新匹配：跳过缓存与负缓存，在线优先、内嵌兜底，覆盖现有封面并补专辑名。
#[tauri::command]
pub async fn refresh_song_cover(
    db: tauri::State<'_, Db>,
    app: tauri::AppHandle,
    song_id: String,
) -> AppResult<CoverRefreshResult> {
    let dir = covers_dir(&app)?;
    let lock = song_lock(&song_id);
    let _guard = lock.lock().await;
    let resolved = resolve_cover(db.inner(), &app, &dir, &song_id, true, true).await;
    Ok(CoverRefreshResult {
        found: resolved.bytes.is_some(),
        album: resolved.album_filled,
    })
}

#[tauri::command]
pub fn get_cover_cache_stats(app: tauri::AppHandle) -> AppResult<CoverCacheStats> {
    let dir = covers_dir(&app)?;
    Ok(cover_cache_stats_inner(&dir))
}

#[tauri::command]
pub fn clear_cover_cache(app: tauri::AppHandle) -> AppResult<crate::commands::cache::ClearedResult> {
    let dir = covers_dir(&app)?;
    clear_cover_cache_inner(&dir)
}

/// 统计：目录内全部文件（含 .none 标记）的数量与总字节。
pub(crate) fn cover_cache_stats_inner(covers_dir: &Path) -> CoverCacheStats {
    let mut stats = CoverCacheStats::default();
    let Ok(entries) = std::fs::read_dir(covers_dir) else {
        return stats;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        stats.total += 1;
        stats.size_bytes += meta.len() as i64;
    }
    stats
}

/// 清理：删除目录内全部文件，返回删除数。目录不存在视为空。
pub(crate) fn clear_cover_cache_inner(covers_dir: &Path) -> AppResult<crate::commands::cache::ClearedResult> {
    let mut cleared: i64 = 0;
    for entry in std::fs::read_dir(covers_dir)? {
        let entry = entry?;
        if entry.metadata()?.is_file() {
            std::fs::remove_file(entry.path())?;
            cleared += 1;
        }
    }
    Ok(crate::commands::cache::ClearedResult { cleared })
}

// ===== 专辑封面动态取色 =====

/// 封面主色（HSL）。h 0..360，s/l 0..1；明暗钳制由前端完成。
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccentHsl {
    pub h: f64,
    pub s: f64,
    pub l: f64,
}

/// rgb(0..255) → HSL。
fn rgb_to_hsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let l = (mx + mn) / 2.0;
    if mx == mn {
        return (0.0, 0.0, l);
    }
    let d = mx - mn;
    let s = if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) };
    let h = if mx == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    (h, s, l)
}

/// 封面字节 → 主色：48×48 缩略图上做 36 色相桶 × 3 明度档直方图，
/// 饱和度加权计数，桶内取 RGB 均值转 HSL。与界面原型算法一致。
fn extract_accent_from_bytes(bytes: &[u8]) -> Option<AccentHsl> {
    let img = image::load_from_memory(bytes).ok()?;
    let thumb = img.thumbnail(48, 48).to_rgba8();

    const BUCKETS: usize = 36 * 3;
    let mut counts = vec![0f64; BUCKETS];
    let mut sums = vec![[0f64; 3]; BUCKETS];
    let mut total = 0f64;
    for px in thumb.pixels() {
        let [r, g, b, _] = px.0;
        total += 1.0;
        let (h, s, l) = rgb_to_hsl(r as f64, g as f64, b as f64);
        // 过暗/过亮像素不参与主色统计
        if l < 0.06 || l > 0.96 {
            continue;
        }
        let li = if l < 0.33 { 0 } else if l < 0.66 { 1 } else { 2 };
        let bi = (((h / 10.0) as usize).min(35)) * 3 + li;
        counts[bi] += 0.25 + s; // 饱和度加权
        sums[bi][0] += r as f64;
        sums[bi][1] += g as f64;
        sums[bi][2] += b as f64;
    }
    if total == 0.0 {
        return None;
    }

    let mut best: Option<usize> = None;
    let mut best_score = 0f64;
    let mean = total / BUCKETS as f64;
    for (i, &cnt) in counts.iter().enumerate() {
        if cnt <= 0.0 {
            continue;
        }
        let score = cnt * (1.0 + 0.6 * (cnt / (mean + 1.0)));
        if score > best_score {
            best_score = score;
            best = Some(i);
        }
    }
    let bi = best?;
    let cnt = counts[bi];
    if cnt <= 0.0 {
        return None;
    }
    let (h, s, l) = rgb_to_hsl(sums[bi][0] / cnt, sums[bi][1] / cnt, sums[bi][2] / cnt);
    Some(AccentHsl { h, s, l })
}

/// 每歌曲主色记忆缓存（值极小，容量按曲库规模自然有界）。
static ACCENT_CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, AccentHsl>>> =
    std::sync::OnceLock::new();

fn accent_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, AccentHsl>> {
    ACCENT_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 提取封面主色（HSL）。无封面/解码失败返回 Ok(None)，前端回退主题色。
/// 解码在阻塞线程池执行，避免大图卡住 IPC。封面走完整管线（含在线）。
#[tauri::command]
pub async fn get_cover_accent(
    db: tauri::State<'_, Db>,
    app: tauri::AppHandle,
    song_id: String,
) -> AppResult<Option<AccentHsl>> {
    if let Some(cached) = accent_cache().lock().unwrap().get(&song_id) {
        return Ok(Some(*cached));
    }
    let dir = covers_dir(&app)?;
    let bytes = {
        let lock = song_lock(&song_id);
        let _guard = lock.lock().await;
        resolve_cover(db.inner(), &app, &dir, &song_id, true, false)
            .await
            .bytes
    };
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let accent = tauri::async_runtime::spawn_blocking(move || extract_accent_from_bytes(&bytes))
        .await
        .map_err(|e| AppError::from(format!("封面取色任务失败: {}", e)))?;
    if let Some(a) = accent {
        accent_cache().lock().unwrap().insert(song_id, a);
    }
    Ok(accent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 临时缓存目录（测试隔离：进程 id + 用例名）。
    fn temp_covers_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("scx-covers-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 构造最小合法 FLAC：fLaC 魔数 + STREAMINFO + PICTURE 块（lofty 可解析）。
    fn build_flac_with_picture(png: &[u8]) -> Vec<u8> {
        fn push_block(buf: &mut Vec<u8>, last: bool, ty: u8, body: &[u8]) {
            buf.push(((last as u8) << 7) | ty);
            buf.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..4]);
            buf.extend_from_slice(body);
        }

        let mut buf = b"fLaC".to_vec();

        // STREAMINFO（34 字节）
        let mut si = Vec::with_capacity(34);
        si.extend_from_slice(&4096u16.to_be_bytes()); // min blocksize（规范要求 ≥16）
        si.extend_from_slice(&4096u16.to_be_bytes()); // max blocksize
        si.extend_from_slice(&[0u8; 3]); // min framesize（未知）
        si.extend_from_slice(&[0u8; 3]); // max framesize（未知）
        let packed: u64 = (44100u64 << 44) | (1u64 << 41) | (15u64 << 36); // 44.1kHz 2ch 16bit
        si.extend_from_slice(&packed.to_be_bytes());
        si.extend_from_slice(&[0u8; 16]); // MD5
        push_block(&mut buf, false, 0, &si);

        // PICTURE（front cover）
        let mime = b"image/png";
        let mut pic = Vec::new();
        pic.extend_from_slice(&3u32.to_be_bytes());
        pic.extend_from_slice(&(mime.len() as u32).to_be_bytes());
        pic.extend_from_slice(mime);
        pic.extend_from_slice(&0u32.to_be_bytes()); // 描述长度
        pic.extend_from_slice(&1u32.to_be_bytes()); // 宽
        pic.extend_from_slice(&1u32.to_be_bytes()); // 高
        pic.extend_from_slice(&24u32.to_be_bytes()); // 位深
        pic.extend_from_slice(&0u32.to_be_bytes()); // 颜色数
        pic.extend_from_slice(&(png.len() as u32).to_be_bytes());
        pic.extend_from_slice(png);
        push_block(&mut buf, true, 6, &pic);

        buf
    }

    /// 只有 STREAMINFO 的 FLAC（无 PICTURE 块）。
    fn build_flac_without_picture() -> Vec<u8> {
        let mut si = vec![0u8; 34];
        si[0..2].copy_from_slice(&4096u16.to_be_bytes());
        si[2..4].copy_from_slice(&4096u16.to_be_bytes());
        let mut buf = b"fLaC".to_vec();
        buf.push(0x80); // last=true, type=0
        buf.extend_from_slice(&34u32.to_be_bytes()[1..4]);
        buf.extend_from_slice(&si);
        buf
    }

    const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
    const NOW: i64 = 1_700_000_000;

    #[test]
    fn extracts_embedded_cover_and_writes_cache() {
        let dir = temp_covers_dir("extract");
        let audio = dir.join("a.flac");
        std::fs::write(&audio, build_flac_with_picture(PNG_MAGIC)).unwrap();

        let local = local_cover(&dir, audio.to_str().unwrap(), "song-1", NOW);
        assert_eq!(local, Local::Hit(PNG_MAGIC.to_vec()));
        assert!(dir.join("song-1.png").exists());
        assert!(!dir.join("song-1.none").exists(), "内嵌命中不写负缓存");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn second_call_hits_cache_without_reparsing() {
        let dir = temp_covers_dir("hit");
        let audio = dir.join("a.flac");
        std::fs::write(&audio, build_flac_with_picture(PNG_MAGIC)).unwrap();

        local_cover(&dir, audio.to_str().unwrap(), "song-1", NOW);
        // 篡改音频内容：缓存命中应返回旧字节而非重新提取
        std::fs::write(&audio, b"garbage").unwrap();
        let local = local_cover(&dir, audio.to_str().unwrap(), "song-1", NOW);
        assert_eq!(local, Local::Hit(PNG_MAGIC.to_vec()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_embedded_cover_is_a_local_miss_without_marker() {
        let dir = temp_covers_dir("miss");
        let audio = dir.join("a.flac");
        std::fs::write(&audio, build_flac_without_picture()).unwrap();

        assert_eq!(local_cover(&dir, audio.to_str().unwrap(), "song-1", NOW), Local::Miss);
        // 负缓存由在线层决定：本地未命中不写标记，否则在线层永远没机会跑
        assert!(!dir.join("song-1.none").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_audio_file_is_a_local_miss() {
        let dir = temp_covers_dir("missing");
        assert_eq!(local_cover(&dir, "/nonexistent/x.flac", "song-1", NOW), Local::Miss);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn negative_marker_suppresses_lookup_until_ttl() {
        let dir = temp_covers_dir("negcache");
        let audio = dir.join("a.flac");
        std::fs::write(&audio, build_flac_with_picture(PNG_MAGIC)).unwrap();
        let path = audio.to_str().unwrap();

        write_marker(&cover_marker(&dir, "song-1"), NOW);
        // 有效期内：即使文件有内嵌封面也不再解析（在线确认无结果的结论优先）
        assert_eq!(local_cover(&dir, path, "song-1", NOW + 60), Local::NegativeCached);

        // 过 TTL：标记失效，重新走本地层级（这次内嵌提取命中）
        let stale_at = NOW + NEGATIVE_CACHE_TTL_SECS;
        assert_eq!(local_cover(&dir, path, "song-1", stale_at), Local::Hit(PNG_MAGIC.to_vec()));
        assert!(dir.join("song-1.png").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_empty_marker_is_treated_as_expired() {
        // 旧版写的是空文件（永久负缓存）：视为已过期，存量 .none 下次访问自动走在线
        let dir = temp_covers_dir("legacy");
        std::fs::write(dir.join("song-1.none"), b"").unwrap();
        assert!(!marker_fresh(&dir.join("song-1.none"), NOW));
        // 无法解析的内容同样视为过期
        std::fs::write(dir.join("song-2.none"), b"garbage").unwrap();
        assert!(!marker_fresh(&dir.join("song-2.none"), NOW));
        // 新版标记在 TTL 内有效
        let m = dir.join("song-3.none");
        write_marker(&m, NOW);
        assert!(marker_fresh(&m, NOW + NEGATIVE_CACHE_TTL_SECS - 1));
        assert!(!marker_fresh(&m, NOW + NEGATIVE_CACHE_TTL_SECS));
        // 专辑名标记以 .none 结尾，不会被当成封面文件
        write_marker(&album_marker(&dir, "song-4"), NOW);
        assert_eq!(cached_cover(&dir, "song-4"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_cached_cover_deletes_cover_and_marker() {
        let dir = temp_covers_dir("remove");
        write_cover_file(&dir, "song-1", "jpg", &[1u8; 4]);
        write_marker(&cover_marker(&dir, "song-1"), NOW);
        write_marker(&album_marker(&dir, "song-1"), NOW);
        write_cover_file(&dir, "song-2", "png", &[2u8; 4]);

        remove_cached_cover(&dir, "song-1");
        assert!(!dir.join("song-1.jpg").exists());
        assert!(!dir.join("song-1.none").exists());
        assert!(!dir.join("song-1.album.none").exists());
        assert!(dir.join("song-2.png").exists(), "不影响其他歌曲");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ext_for_bytes_sniffs_real_format() {
        assert_eq!(ext_for_bytes(&solid_png(1, 2, 3)), "png");
        assert_eq!(ext_for_bytes(&[0xff, 0xd8, 0xff, 0xe0, 0, 0]), "jpg");
        assert_eq!(ext_for_bytes(b"RIFF....WEBPVP8 "), "webp");
        assert_eq!(ext_for_bytes(b"not an image"), "jpg");
    }

    #[test]
    fn stats_counts_files_and_bytes() {
        let dir = temp_covers_dir("stats");
        std::fs::write(dir.join("a.png"), [1u8; 10]).unwrap();
        std::fs::write(dir.join("b.none"), []).unwrap();
        let stats = cover_cache_stats_inner(&dir);
        assert_eq!(stats.total, 2);
        assert_eq!(stats.size_bytes, 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_removes_all_files() {
        let dir = temp_covers_dir("clear");
        std::fs::write(dir.join("a.png"), [1u8; 4]).unwrap();
        std::fs::write(dir.join("b.none"), []).unwrap();
        let result = clear_cover_cache_inner(&dir).unwrap();
        assert_eq!(result.cleared, 2);
        assert_eq!(cover_cache_stats_inner(&dir).total, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 编码一张 64×64 纯色 PNG。
    fn solid_png(r: u8, g: u8, b: u8) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([r, g, b, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn accent_extracts_dominant_hue() {
        // 蓝色封面 → 色相应落在 200..260 度、饱和度较高
        let accent = extract_accent_from_bytes(&solid_png(40, 90, 210)).unwrap();
        assert!((200.0..=260.0).contains(&accent.h), "h={}", accent.h);
        assert!(accent.s > 0.13, "s={}", accent.s);
    }

    #[test]
    fn accent_returns_none_for_garbage_or_empty() {
        assert!(extract_accent_from_bytes(b"not an image").is_none());
        assert!(extract_accent_from_bytes(&[]).is_none());
    }

    #[test]
    fn hsl_conversion_matches_reference_values() {
        // 纯红 240,0,0 → h=0 s=1 l≈0.47
        let (h, s, _) = rgb_to_hsl(240.0, 0.0, 0.0);
        assert!((h - 0.0).abs() < 0.5, "h={h}");
        assert!((s - 1.0).abs() < 1e-9, "s={s}");
        // 灰色 → 饱和度 0
        let (_, s, l) = rgb_to_hsl(128.0, 128.0, 128.0);
        assert!(s.abs() < 1e-9);
        assert!((l - 128.0 / 255.0).abs() < 1e-9);
    }

    // ===== 在线层编排（假 lookup，不联网） =====

    fn song_input_of(file_path: &str) -> SongInput {
        SongInput {
            file_path: file_path.into(),
            title: "t".into(),
            artist: "a".into(),
            album: "Unknown Album".into(),
            duration_secs: 0.0,
        }
    }

    fn online_match(album: &str, cover: Vec<u8>) -> online_metadata::OnlineMatch {
        online_metadata::OnlineMatch {
            album: Some(album.into()),
            cover: Some(cover),
        }
    }

    #[test]
    fn online_hit_writes_cover_and_notifies() {
        let dir = temp_covers_dir("online-hit");
        // 旧版空内容标记不应阻止在线层
        std::fs::write(dir.join("song-1.none"), b"").unwrap();
        let mut albums = Vec::new();
        let mut cover_updates = 0;
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of("/nonexistent.flac"),
            &dir,
            "song-1",
            false,
            || std::future::ready(Ok(Some(online_match("自定义", solid_png(1, 2, 3))))),
            |album| {
                albums.push(album.to_string());
                true
            },
            || cover_updates += 1,
            || {},
        ));
        assert_eq!(resolved.album_filled.as_deref(), Some("自定义"));
        assert!(resolved.bytes.is_some());
        assert!(dir.join("song-1.png").exists());
        assert!(!dir.join("song-1.none").exists(), "在线命中后负缓存标记要清掉");
        assert_eq!(albums, ["自定义"]);
        assert_eq!(cover_updates, 1);

        // 再次解析：命中缓存，不再查在线
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of("/nonexistent.flac"),
            &dir,
            "song-1",
            false,
            || {
                counter.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Ok(None))
            },
            |_| false,
            || {},
            || {},
        ));
        assert!(resolved.bytes.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn online_miss_writes_timestamp_marker_and_suppresses_retry() {
        let dir = temp_covers_dir("online-miss");
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let lookup = || {
            counter.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(None))
        };
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of("/nonexistent.flac"),
            &dir,
            "song-1",
            false,
            lookup,
            |_| false,
            || {},
            || {},
        ));
        assert!(resolved.bytes.is_none());
        let marker = std::fs::read_to_string(dir.join("song-1.none")).unwrap();
        assert!(marker.trim().parse::<i64>().is_ok(), "负缓存标记应带时间戳: {marker:?}");

        // 负缓存有效期内再次解析：直接判无，不查在线
        let counter = Arc::clone(&calls);
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of("/nonexistent.flac"),
            &dir,
            "song-1",
            false,
            || {
                counter.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Ok(None))
            },
            |_| false,
            || {},
            || {},
        ));
        assert!(resolved.bytes.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn online_error_writes_no_marker_so_next_request_retries() {
        let dir = temp_covers_dir("online-error");
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of("/nonexistent.flac"),
            &dir,
            "song-1",
            false,
            || std::future::ready(Err(AppError::OperationFailed("network down".into()))),
            |_| false,
            || {},
            || {},
        ));
        assert!(resolved.bytes.is_none());
        // 与歌词一致：网络错误不缓存负结果，网络恢复后下次请求自动重试
        assert!(!dir.join("song-1.none").exists());

        let counter = Arc::new(AtomicUsize::new(0));
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of("/nonexistent.flac"),
            &dir,
            "song-1",
            false,
            || {
                counter.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Ok(Some(online_match("专辑", solid_png(9, 9, 9)))))
            },
            |_| true,
            || {},
            || {},
        ));
        assert!(resolved.bytes.is_some());
        assert_eq!(counter.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn force_falls_back_to_embedded_when_online_misses() {
        let dir = temp_covers_dir("force");
        let audio = dir.join("a.flac");
        std::fs::write(&audio, build_flac_with_picture(PNG_MAGIC)).unwrap();
        let path = audio.to_str().unwrap();
        // 已有一份（要被替换的）旧封面
        write_cover_file(&dir, "song-1", "jpg", &[7u8; 4]);

        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of(path),
            &dir,
            "song-1",
            true,
            || std::future::ready(Ok(None)),
            |_| false,
            || {},
            || {},
        ));
        // 在线没有 → 回退内嵌，旧封面被替换，而不是丢成无封面
        assert_eq!(resolved.bytes.as_deref(), Some(PNG_MAGIC));
        assert!(!dir.join("song-1.jpg").exists());
        assert!(dir.join("song-1.png").exists());
        assert!(!dir.join("song-1.none").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_hit_with_placeholder_album_requests_background_album_lookup() {
        let dir = temp_covers_dir("album-only");
        let audio = dir.join("a.flac");
        std::fs::write(&audio, build_flac_with_picture(PNG_MAGIC)).unwrap();
        let path = audio.to_str().unwrap();
        let mut lookups = 0;

        // 有封面 + 专辑是占位值 → 触发后台补专辑名
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of(path),
            &dir,
            "song-1",
            false,
            || std::future::ready(Ok(None)),
            |_| false,
            || {},
            || lookups += 1,
        ));
        assert!(resolved.bytes.is_some());
        assert_eq!(lookups, 1);

        // 有封面 + 已有专辑名 → 不触发
        let mut tagged = song_input_of(path);
        tagged.album = "自定义".into();
        tauri::async_runtime::block_on(resolve_cover_with(
            &tagged,
            &dir,
            "song-1",
            false,
            || std::future::ready(Ok(None)),
            |_| false,
            || {},
            || lookups += 1,
        ));
        assert_eq!(lookups, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn album_is_only_reported_when_write_back_succeeded() {
        let dir = temp_covers_dir("album");
        let resolved = tauri::async_runtime::block_on(resolve_cover_with(
            &song_input_of("/nonexistent.flac"),
            &dir,
            "song-1",
            false,
            || std::future::ready(Ok(Some(online_match("专辑", solid_png(1, 1, 1))))),
            |_| false, // 歌曲原本就有专辑，回写未发生
            || {},
            || {},
        ));
        assert!(resolved.bytes.is_some());
        assert_eq!(resolved.album_filled, None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
