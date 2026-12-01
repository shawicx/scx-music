use crate::db::Db;
use crate::error::{AppError, AppResult};
use lofty::file::TaggedFileExt;
use lofty::tag::ItemKey;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// `source='none'` 负缓存有效期（秒）。过期后下次播放重新查询 LRCLIB；
/// 正缓存（embedded / lrclib）不过期。
const NEGATIVE_CACHE_TTL_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsResult {
    pub raw_lrc: Option<String>,
    pub source: String,
    pub offset_secs: f64,
}

/// LRCLIB 歌词记录（`/api/get` 的单对象与 `/api/search` 的数组元素同一 schema）。
///
/// 字段名以 camelCase 为准（LRCLIB 现行 schema，2026-12 实测由 snake_case 切换而来），
/// `alias` 保留对旧 snake_case 响应的兼容。旧版只认 snake_case，切换后每次请求都
/// 反序列化失败（`missing field track_name`），在线歌词整体失效。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct LrclibTrack {
    id: i64,
    #[serde(alias = "track_name")]
    track_name: String,
    #[serde(alias = "artist_name")]
    artist_name: String,
    duration: Option<f64>,
    #[serde(alias = "synced_lyrics")]
    synced_lyrics: Option<String>,
    #[serde(alias = "plain_lyrics")]
    plain_lyrics: Option<String>,
}

impl LrclibTrack {
    /// 两个字段皆空即 instrumental 记录，对歌词展示无意义。
    fn has_lyrics(&self) -> bool {
        self.synced_lyrics.is_some() || self.plain_lyrics.is_some()
    }

    /// 转为返回值：synced 优先于 plain；无歌词字段返回 None。
    fn into_result(self) -> Option<LyricsResult> {
        self.synced_lyrics
            .or(self.plain_lyrics)
            .map(|raw_lrc| LyricsResult {
                raw_lrc: Some(raw_lrc),
                source: "lrclib".to_string(),
                offset_secs: 0.0,
            })
    }
}

/// 获取歌词：SQLite 缓存 → 内嵌 → LRCLIB。`source='none'` 负缓存过期视同未命中。
#[tauri::command]
pub async fn get_lyrics(
    db: tauri::State<'_, Db>,
    song_id: String,
    file_path: String,
    title: String,
    artist: String,
    duration_secs: f64,
) -> AppResult<Option<LyricsResult>> {
    let now = unix_now();

    // 1. Check SQLite cache + 2. Try embedded lyrics (sync, no .await)
    let early_result = {
        let conn = crate::audio::lock_or_recover(&db.0);

        match cached_lyrics(&conn, &song_id, now)? {
            Some(result) => Some(Ok(Some(result))),
            None => match extract_embedded_lyrics(&file_path) {
                Some(raw_lrc) => {
                    upsert_lyrics(&conn, &song_id, Some(&raw_lrc), "embedded", 0.0, now)?;
                    Some(Ok(Some(LyricsResult {
                        raw_lrc: Some(raw_lrc),
                        source: "embedded".to_string(),
                        offset_secs: 0.0,
                    })))
                }
                None => None,
            },
        }
    };

    if let Some(result) = early_result {
        return result;
    }

    // 3. Try LRCLIB online (conn is dropped, safe to .await)
    match fetch_lrclib(&title, &artist, duration_secs).await {
        Ok(Some(result)) => {
            let conn = crate::audio::lock_or_recover(&db.0);
            let offset_secs = existing_offset(&conn, &song_id);
            upsert_lyrics(
                &conn,
                &song_id,
                result.raw_lrc.as_deref(),
                &result.source,
                offset_secs,
                now,
            )?;
            return Ok(Some(LyricsResult {
                offset_secs,
                ..result
            }));
        }
        Ok(None) => {
            // LRCLIB 确认无歌词，缓存 source='none'（TTL 过期后自动重查）
        }
        Err(e) => {
            // 网络/服务器错误，不缓存（让用户可重试），向上传播
            return Err(e);
        }
    }

    // 4. No lyrics found — cache the miss
    let conn = crate::audio::lock_or_recover(&db.0);
    let offset_secs = existing_offset(&conn, &song_id);
    upsert_lyrics(&conn, &song_id, None, "none", offset_secs, now)?;
    Ok(None)
}

/// 强制刷新：跳过缓存重新解析，LRCLIB 优先、内嵌兜底，覆盖缓存并刷新 fetched_at。
#[tauri::command]
pub async fn refresh_lyrics(
    db: tauri::State<'_, Db>,
    song_id: String,
    file_path: String,
    title: String,
    artist: String,
    duration_secs: f64,
) -> AppResult<Option<LyricsResult>> {
    // Preserve existing offset before overwrite
    let offset_secs = existing_offset(&crate::audio::lock_or_recover(&db.0), &song_id);

    let (raw_lrc, source) = match fetch_lrclib(&title, &artist, duration_secs).await {
        Ok(Some(result)) => (result.raw_lrc, result.source),
        Ok(None) => match extract_embedded_lyrics(&file_path) {
            // 在线没有则回退内嵌，避免把已有的内嵌歌词覆盖成 none
            Some(raw_lrc) => (Some(raw_lrc), "embedded".to_string()),
            None => (None, "none".to_string()),
        },
        Err(e) => return Err(e),
    };

    let conn = crate::audio::lock_or_recover(&db.0);
    upsert_lyrics(
        &conn,
        &song_id,
        raw_lrc.as_deref(),
        &source,
        offset_secs,
        unix_now(),
    )?;
    Ok(raw_lrc.map(|raw_lrc| LyricsResult {
        raw_lrc: Some(raw_lrc),
        source,
        offset_secs,
    }))
}

#[tauri::command]
pub fn set_lyric_offset(
    db: tauri::State<'_, Db>,
    song_id: String,
    offset_secs: f64,
) -> AppResult<()> {
    let conn = crate::audio::lock_or_recover(&db.0);
    conn.execute(
        "UPDATE lyrics SET offset_secs = ?1 WHERE song_id = ?2",
        params![offset_secs, song_id],
    )?;
    Ok(())
}

fn extract_embedded_lyrics(file_path: &str) -> Option<String> {
    let path = Path::new(file_path);
    let tagged = lofty::read_from_path(path).ok()?;
    let tag = tagged.primary_tag()?;

    if let Some(lyrics) = tag.get_string(&ItemKey::Lyrics) {
        let text = lyrics.to_string();
        if !text.trim().is_empty() {
            return Some(text);
        }
    }

    None
}

// ===== 缓存读写（接收 &Connection 的纯函数，便于内存 SQLite 单测） =====

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `source='none'` 负缓存是否过期：fetched_at 缺失（迁移前的旧行）或超过 TTL。
fn is_negative_cache_stale(source: &str, fetched_at: Option<i64>, now: i64) -> bool {
    source == "none"
        && fetched_at.map_or(true, |t| now.saturating_sub(t) >= NEGATIVE_CACHE_TTL_SECS)
}

/// 读缓存：命中且未过期返回 Some；无行或负缓存已过期返回 None。
fn cached_lyrics(conn: &Connection, song_id: &str, now: i64) -> AppResult<Option<LyricsResult>> {
    let cached: Option<(Option<String>, String, f64, Option<i64>)> = conn
        .query_row(
            "SELECT raw_lrc, source, offset_secs, fetched_at FROM lyrics WHERE song_id = ?1",
            params![song_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;

    match cached {
        Some((raw_lrc, source, offset_secs, fetched_at))
            if !is_negative_cache_stale(&source, fetched_at, now) =>
        {
            Ok(Some(LyricsResult {
                raw_lrc,
                source,
                offset_secs,
            }))
        }
        _ => Ok(None),
    }
}

/// 现有缓存行的 offset（无行/查询失败均为 0.0）。覆盖缓存前读取，保留用户调过的偏移。
fn existing_offset(conn: &Connection, song_id: &str) -> f64 {
    conn.query_row(
        "SELECT offset_secs FROM lyrics WHERE song_id = ?1",
        params![song_id],
        |row| row.get(0),
    )
    .unwrap_or(0.0)
}

/// 写缓存：无行则插入，有行则原地覆盖（raw_lrc/source/offset/fetched_at）。
/// 多窗口同时切歌并发写同一 song_id 时不会撞 PRIMARY KEY。
fn upsert_lyrics(
    conn: &Connection,
    song_id: &str,
    raw_lrc: Option<&str>,
    source: &str,
    offset_secs: f64,
    fetched_at: i64,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO lyrics (song_id, raw_lrc, source, offset_secs, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(song_id) DO UPDATE SET
           raw_lrc = excluded.raw_lrc,
           source = excluded.source,
           offset_secs = excluded.offset_secs,
           fetched_at = excluded.fetched_at",
        params![song_id, raw_lrc, source, offset_secs, fetched_at],
    )?;
    Ok(())
}

// ===== LRCLIB 在线查询 =====

/// 模块级带超时的 reqwest 客户端，避免每次 fetch_lrclib 调用都重建。
/// 超时 10 秒，覆盖正常 LRCLIB 响应时间，防止网络抖动卡死命令。
static LRCLIB_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn lrclib_client() -> &'static reqwest::Client {
    LRCLIB_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            // LRCLIB 要求客户端自报身份（名称/版本/主页），未识别的客户端限流更严
            .user_agent(concat!(
                "scx-music/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/shawicx/scx-music)"
            ))
            .build()
            .expect("reqwest client build failed")
    })
}

fn lrclib_request_err(e: reqwest::Error) -> AppError {
    AppError::OperationFailed(format!("LRCLIB 请求失败: {}", e))
}

fn lrclib_parse_err(e: reqwest::Error) -> AppError {
    AppError::OperationFailed(format!("LRCLIB 解析失败: {}", e))
}

fn lrclib_http_err(code: u16) -> AppError {
    AppError::OperationFailed(format!("LRCLIB HTTP {}", code))
}

/// 查询 LRCLIB。
///
/// 返回值语义（错误区分）：
/// - `Ok(Some(result))` — 命中歌词（synced 优先于 plain）
/// - `Ok(None)` — LRCLIB 确认无歌词，调用方应缓存 `source='none'`（TTL 后可重查）
/// - `Err(_)` — 网络/服务器错误（请求失败、非 2xx、JSON 解析失败），
///   调用方应**不缓存**，向上传播让用户可重试
///
/// 两步：先 `/api/get` 精确匹配（时长 ±2s 容差，单请求），拿到同步歌词即返回；
/// 未找到（404）、无歌词或仅纯文本时回退 `/api/search` 按时长挑最佳
/// （get 会返回纯文本甚至空歌词的记录，而搜索里往往有同步版本），搜索也没有再退回 get 的结果。
async fn fetch_lrclib(
    title: &str,
    artist: &str,
    duration_secs: f64,
) -> AppResult<Option<LyricsResult>> {
    let exact = lrclib_get(title, artist, duration_secs).await?;
    if matches!(&exact, Some(track) if track.synced_lyrics.is_some()) {
        return Ok(exact.and_then(LrclibTrack::into_result));
    }
    let results = lrclib_search(title, artist).await?;
    Ok(choose_lyrics(exact, results, duration_secs))
}

/// 合并 get 与 search 的候选：搜索最佳（同步优先、时长最近）优先，没有再退回精确记录。
fn choose_lyrics(
    exact: Option<LrclibTrack>,
    search_results: Vec<LrclibTrack>,
    duration_secs: f64,
) -> Option<LyricsResult> {
    pick_best(search_results, duration_secs)
        .or_else(|| exact.and_then(LrclibTrack::into_result))
}

/// 从搜索结果中挑选最佳歌词：先丢弃没有任何歌词字段的结果（instrumental 记录
/// 两个字段皆为 null，不能让它凭时长更接近而遮蔽有歌词的结果），再优先
/// synced_lyrics、其次时长最接近 `duration_secs`。无候选返回 None。
fn pick_best(results: Vec<LrclibTrack>, duration_secs: f64) -> Option<LyricsResult> {
    results
        .into_iter()
        .filter(LrclibTrack::has_lyrics)
        .min_by(|a, b| {
            let a_score = match (a.duration, duration_secs > 0.0) {
                (Some(d), true) => (d - duration_secs).abs(),
                _ => f64::MAX,
            };
            let b_score = match (b.duration, duration_secs > 0.0) {
                (Some(d), true) => (d - duration_secs).abs(),
                _ => f64::MAX,
            };
            match (a.synced_lyrics.is_some(), b.synced_lyrics.is_some()) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => a_score
                    .partial_cmp(&b_score)
                    .unwrap_or(std::cmp::Ordering::Equal),
            }
        })
        .and_then(LrclibTrack::into_result)
}

/// `/api/get` 请求 URL。duration 仅在 LRCLIB 接受的 1..=3600 秒范围内才带，越界不带。
fn lrclib_get_url(title: &str, artist: &str, duration_secs: f64) -> String {
    let rounded = duration_secs.round() as i64;
    let duration_param = if (1..=3600).contains(&rounded) {
        format!("&duration={rounded}")
    } else {
        String::new()
    };
    format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}{duration_param}",
        urlencoding::encode(artist),
        urlencoding::encode(title),
    )
}

/// `/api/search` 请求 URL（`q` 全文检索；LRCLIB 最多返回 20 条、不分页）。
fn lrclib_search_url(title: &str, artist: &str) -> String {
    let query = format!("{} {}", title, artist);
    format!(
        "https://lrclib.net/api/search?q={}",
        urlencoding::encode(&query)
    )
}

/// `/api/get`：按 歌名 + 艺术家 + 时长 精确匹配，返回单条记录。
/// 404（未找到）/ 400（参数校验失败）视为未命中返回 `Ok(None)`，交给 search 兜底；
/// 其余非 2xx、网络错误、解析失败均为 `Err`（429/5xx 时不再追加 search 请求）。
async fn lrclib_get(
    title: &str,
    artist: &str,
    duration_secs: f64,
) -> AppResult<Option<LrclibTrack>> {
    let resp = lrclib_client()
        .get(lrclib_get_url(title, artist, duration_secs))
        .send()
        .await
        .map_err(lrclib_request_err)?;

    let status = resp.status();
    if matches!(status.as_u16(), 404 | 400) {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(lrclib_http_err(status.as_u16()));
    }

    let track = resp.json::<LrclibTrack>().await.map_err(lrclib_parse_err)?;
    Ok(Some(track))
}

/// `/api/search`：关键词全文搜索，返回记录数组（空数组 = 无结果）。
async fn lrclib_search(title: &str, artist: &str) -> AppResult<Vec<LrclibTrack>> {
    let resp = lrclib_client()
        .get(lrclib_search_url(title, artist))
        .send()
        .await
        .map_err(lrclib_request_err)?;

    let status = resp.status();
    if !status.is_success() {
        return Err(lrclib_http_err(status.as_u16()));
    }

    resp.json::<Vec<LrclibTrack>>()
        .await
        .map_err(lrclib_parse_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 字段集合取自 2026-12-01 的真实响应（q="孤勇者 陈奕迅"），歌词文本已截短。
    const LIVE_CAMEL_PAYLOAD: &str = r#"[
        {"id":1,"name":"孤勇者","trackName":"孤勇者","artistName":"陈奕迅","albumName":"孤勇者",
         "duration":256.0,"instrumental":false,"hasWordSync":false,
         "plainLyrics":"都是勇敢的","syncedLyrics":"[00:22.15] 都是勇敢的","lyricsfile":"version: '1.0'"},
        {"id":2,"name":"孤勇者 (Live)","trackName":"孤勇者 (Live)","artistName":"陈奕迅","albumName":"live",
         "duration":300.0,"instrumental":true,"hasWordSync":false,
         "plainLyrics":null,"syncedLyrics":null,"lyricsfile":"version: '1.0'"}
    ]"#;

    /// `/api/get` 返回的是单个对象而非数组（字段同上）。
    const LIVE_GET_PAYLOAD: &str = r#"{"id":1,"name":"孤勇者","trackName":"孤勇者","artistName":"陈奕迅",
        "albumName":"孤勇者","duration":256.0,"instrumental":false,"hasWordSync":false,
        "plainLyrics":"都是勇敢的","syncedLyrics":"[00:22.15] 都是勇敢的","lyricsfile":"version: '1.0'"}"#;

    fn track(duration: f64, synced: Option<&str>, plain: Option<&str>) -> LrclibTrack {
        LrclibTrack {
            id: 0,
            track_name: "t".into(),
            artist_name: "a".into(),
            duration: Some(duration),
            synced_lyrics: synced.map(Into::into),
            plain_lyrics: plain.map(Into::into),
        }
    }

    /// 建内存 SQLite 并跑迁移（含 fetched_at 列）。
    fn test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn
    }

    // ===== 响应解析 =====

    #[test]
    fn parses_current_camel_case_payload() {
        let results: Vec<LrclibTrack> = serde_json::from_str(LIVE_CAMEL_PAYLOAD).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].track_name, "孤勇者");
        assert_eq!(results[0].synced_lyrics.as_deref(), Some("[00:22.15] 都是勇敢的"));
        assert!(!results[1].has_lyrics());
    }

    #[test]
    fn parses_get_endpoint_single_object_payload() {
        let t: LrclibTrack = serde_json::from_str(LIVE_GET_PAYLOAD).unwrap();
        assert_eq!(t.artist_name, "陈奕迅");
        assert!(t.has_lyrics());
    }

    #[test]
    fn parses_legacy_snake_case_payload() {
        let results: Vec<LrclibTrack> = serde_json::from_str(
            r#"[{"id":1,"track_name":"t","artist_name":"a","duration":1.5,"synced_lyrics":null,"plain_lyrics":"p"}]"#,
        )
        .unwrap();
        assert_eq!(results[0].track_name, "t");
        assert_eq!(results[0].plain_lyrics.as_deref(), Some("p"));
    }

    #[test]
    fn into_result_prefers_synced_and_drops_instrumental() {
        let both = track(1.0, Some("[00:00.00] s"), Some("p")).into_result().unwrap();
        assert_eq!(both.raw_lrc.as_deref(), Some("[00:00.00] s"));
        assert_eq!(both.source, "lrclib");
        let plain = track(1.0, None, Some("p")).into_result().unwrap();
        assert_eq!(plain.raw_lrc.as_deref(), Some("p"));
        assert!(track(1.0, None, None).into_result().is_none());
    }

    // ===== 选曲策略 =====

    #[test]
    fn pick_best_prefers_synced_over_closer_plain() {
        let best = pick_best(
            vec![track(200.0, None, Some("plain")), track(203.0, Some("[00:01.00] s"), None)],
            200.0,
        )
        .unwrap();
        assert_eq!(best.raw_lrc.as_deref(), Some("[00:01.00] s"));
        assert_eq!(best.offset_secs, 0.0);
    }

    #[test]
    fn pick_best_skips_instrumental_even_when_duration_matches_exactly() {
        let best = pick_best(
            vec![track(200.0, None, None), track(201.5, None, Some("plain"))],
            200.0,
        )
        .unwrap();
        assert_eq!(best.raw_lrc.as_deref(), Some("plain"));
    }

    #[test]
    fn pick_best_returns_none_when_nothing_has_lyrics_or_empty() {
        assert!(pick_best(vec![track(200.0, None, None)], 200.0).is_none());
        assert!(pick_best(vec![], 200.0).is_none());
    }

    #[test]
    fn pick_best_without_known_duration_still_returns_a_candidate() {
        let best = pick_best(
            vec![track(10.0, Some("[00:00.00] a"), None), track(20.0, Some("[00:00.00] b"), None)],
            0.0,
        )
        .unwrap();
        assert!(best.raw_lrc.is_some());
    }

    /// get 只给了纯文本/空记录时，搜索里的同步版本优先（实测城府、庐州月、月亮惹的祸）。
    #[test]
    fn choose_prefers_search_synced_over_get_plain_or_empty() {
        let exact_plain = track(199.0, None, Some("get plain"));
        let best = choose_lyrics(
            Some(exact_plain),
            vec![track(199.0, Some("[00:00.00] search synced"), None)],
            199.0,
        )
        .unwrap();
        assert_eq!(best.raw_lrc.as_deref(), Some("[00:00.00] search synced"));

        let best = choose_lyrics(
            Some(track(262.0, None, None)),
            vec![track(261.0, Some("[00:00.00] search synced"), None)],
            262.0,
        )
        .unwrap();
        assert!(best.raw_lrc.as_deref().unwrap().starts_with("[00:00.00]"));
    }

    #[test]
    fn choose_falls_back_to_get_plain_then_none() {
        // 搜索无结果 → 退回 get 的纯文本
        let best = choose_lyrics(Some(track(199.0, None, Some("get plain"))), vec![], 199.0).unwrap();
        assert_eq!(best.raw_lrc.as_deref(), Some("get plain"));
        // get 404 + 搜索无结果 / get 为空记录 + 搜索无结果 → None
        assert!(choose_lyrics(None, vec![], 199.0).is_none());
        assert!(choose_lyrics(Some(track(199.0, None, None)), vec![], 199.0).is_none());
    }

    // ===== 请求 URL =====

    #[test]
    fn get_url_carries_duration_only_within_lrclib_range() {
        let url = lrclib_get_url("孤勇者", "陈奕迅", 256.4);
        assert_eq!(url, "https://lrclib.net/api/get?artist_name=%E9%99%88%E5%A5%95%E8%BF%85&track_name=%E5%AD%A4%E5%8B%87%E8%80%85&duration=256");
        assert!(!lrclib_get_url("t", "a", 0.0).contains("duration"));
        assert!(!lrclib_get_url("t", "a", 4000.0).contains("duration"));
    }

    #[test]
    fn search_url_encodes_query() {
        assert_eq!(
            lrclib_search_url("A & B", "C/D"),
            "https://lrclib.net/api/search?q=A%20%26%20B%20C%2FD"
        );
    }

    // ===== 缓存：负缓存过期 =====

    #[test]
    fn negative_cache_without_timestamp_is_stale() {
        // 迁移前的存量 none 行（fetched_at = NULL）→ 视为过期，下次播放重查
        assert!(is_negative_cache_stale("none", None, 1_700_000_000));
    }

    #[test]
    fn negative_cache_expires_after_ttl() {
        let t = 1_700_000_000;
        assert!(!is_negative_cache_stale("none", Some(t), t + NEGATIVE_CACHE_TTL_SECS - 1));
        assert!(is_negative_cache_stale("none", Some(t), t + NEGATIVE_CACHE_TTL_SECS));
    }

    #[test]
    fn positive_cache_never_expires() {
        assert!(!is_negative_cache_stale("lrclib", None, i64::MAX));
        assert!(!is_negative_cache_stale("embedded", Some(0), i64::MAX));
    }

    #[test]
    fn cached_lyrics_returns_fresh_rows_and_skips_stale_negative() {
        let conn = test_db();
        let now = 1_700_000_000;
        upsert_lyrics(&conn, "fresh-none", None, "none", 0.0, now - 60).unwrap();
        upsert_lyrics(&conn, "stale-none", None, "none", 0.0, now - NEGATIVE_CACHE_TTL_SECS).unwrap();
        upsert_lyrics(&conn, "song", Some("[00:01.00]a"), "lrclib", 0.4, 0).unwrap();

        assert!(cached_lyrics(&conn, "fresh-none", now).unwrap().is_some());
        assert!(cached_lyrics(&conn, "stale-none", now).unwrap().is_none());
        assert!(cached_lyrics(&conn, "missing", now).unwrap().is_none());

        let hit = cached_lyrics(&conn, "song", now).unwrap().unwrap();
        assert_eq!(hit.raw_lrc.as_deref(), Some("[00:01.00]a"));
        assert_eq!(hit.source, "lrclib");
        assert_eq!(hit.offset_secs, 0.4);
    }

    #[test]
    fn upsert_inserts_then_replaces_in_place() {
        let conn = test_db();
        upsert_lyrics(&conn, "s1", None, "none", 0.0, 100).unwrap();
        upsert_lyrics(&conn, "s1", Some("[00:00.00]x"), "lrclib", 1.5, 200).unwrap();

        let (raw, source, offset, fetched_at): (Option<String>, String, f64, Option<i64>) = conn
            .query_row(
                "SELECT raw_lrc, source, offset_secs, fetched_at FROM lyrics WHERE song_id = 's1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(raw.as_deref(), Some("[00:00.00]x"));
        assert_eq!(source, "lrclib");
        assert_eq!(offset, 1.5);
        assert_eq!(fetched_at, Some(200));

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM lyrics", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn existing_offset_defaults_to_zero_without_row() {
        let conn = test_db();
        assert_eq!(existing_offset(&conn, "nope"), 0.0);
        upsert_lyrics(&conn, "s1", Some("x"), "lrclib", 0.7, 1).unwrap();
        assert_eq!(existing_offset(&conn, "s1"), 0.7);
    }

    // ===== 联网冒烟（默认忽略，手动跑：`cargo test lrclib_live -- --ignored`） =====

    /// 走真实请求 + 反序列化 + 两步查询，防止 LRCLIB 再改 schema 时无人察觉：
    /// get 直接命中同步歌词；get 仅纯文本时由 search 补上同步版本；多艺术家保留完整字符串；全无 → None。
    #[test]
    #[ignore = "需要访问 lrclib.net"]
    fn lrclib_live_end_to_end() {
        use tauri::async_runtime::block_on;

        let hit = block_on(fetch_lrclib("孤勇者", "陈奕迅", 256.0)).unwrap().unwrap();
        assert_eq!(hit.source, "lrclib");
        assert!(hit.raw_lrc.unwrap().contains("[00:"));

        let via_search = block_on(fetch_lrclib("城府", "许嵩", 199.0)).unwrap().unwrap();
        assert!(via_search.raw_lrc.unwrap().contains("[00:"));

        let full_artist = block_on(fetch_lrclib("素颜", "许嵩/何曼婷", 238.0)).unwrap().unwrap();
        assert!(full_artist.raw_lrc.unwrap().contains("[00:"));

        assert!(block_on(fetch_lrclib("如果当时2020", "许嵩/朱婷婷", 306.0)).unwrap().is_none());
    }
}
