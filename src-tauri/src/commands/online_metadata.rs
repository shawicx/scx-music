//! 在线元数据（封面 + 专辑名）：内嵌标签缺失时的第三级来源。
//!
//! 数据源：iTunes Search API（Apple 官方、免 key）。LRCLIB 只提供歌词，响应里没有封面
//! 字段，不能复用歌词链路。用港台店（`country=tw`）：华语与国际曲库都有；大陆店实测
//! 对中文歌全部返回空（2026-12-01，28 首 0 命中），不可用。
//!
//! 匹配难点：港台店返回繁体（`陳奕迅` / `戀人心`），与简体标签逐字比不上，所以比对前
//! 统一繁→简（`fast2s`）。写回专辑名时按用户标签自身的简繁决定是否转换。
//!
//! 返回值语义（与 `lyrics.rs::fetch_lrclib` 一致）：
//! - `Ok(Some(match))` — 命中
//! - `Ok(None)` — 在线确认无匹配，调用方写负缓存（TTL 后可重查）
//! - `Err(_)` — 网络/服务错误/熔断中，调用方**不缓存**，下次请求自动重试
//!
//! 节流：Apple 文档建议约 20 次/分钟，全局串行且两次在线步骤之间至少间隔
//! `ONLINE_MIN_GAP`；连续失败 `BREAKER_FAILURES` 次后熔断 `BREAKER_COOLDOWN`。
//! 当前播放歌曲走前台通道（`priority = true`），不排在曲库网格的批量请求后面。

use crate::error::{AppError, AppResult};
use serde::Deserialize;
use std::cmp::Ordering;
use std::future::Future;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const ONLINE_MIN_GAP: Duration = Duration::from_millis(3100);
const BREAKER_FAILURES: u32 = 3;
const BREAKER_COOLDOWN: Duration = Duration::from_secs(300);
/// 封面下载上限（600×600 JPEG 通常不到 200KB）。
const MAX_COVER_BYTES: usize = 20 * 1024 * 1024;
/// 时长容差（秒）：在线版本与本地文件的时长常有 ±2s 出入。
const DURATION_TOLERANCE_SECS: f64 = 3.0;

/// 在线候选记录（各数据源解析后的统一形态）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Candidate {
    pub title: String,
    /// 拆分后的艺术家（`許嵩 & 何曼婷` → ["許嵩", "何曼婷"]）。
    pub artists: Vec<String>,
    pub duration_ms: Option<u64>,
    pub album: Option<String>,
    pub cover_url: Option<String>,
}

/// 在线命中的结果。`cover` 为 None 表示只有专辑信息、没有可用封面图。
#[derive(Debug)]
pub(crate) struct OnlineMatch {
    pub album: Option<String>,
    pub cover: Option<Vec<u8>>,
}

// ===== 文本归一化 =====

const OPEN_BRACKETS: [char; 7] = ['(', '（', '[', '【', '「', '《', '〈'];
const CLOSE_BRACKETS: [char; 7] = [')', '）', ']', '】', '」', '》', '〉'];
/// 不带括号的版本限定词（`孤勇者 Live` / `十一年 DJ版`）。
const VERSION_KEYWORDS: &[&str] = &[
    "live", "remix", "instrumental", "acoustic", "karaoke", "demo", "version", "伴奏", "版",
];

/// 比对用归一化：繁→简、小写、只保留字母数字。
fn simplify(s: &str) -> String {
    fast2s::convert(s)
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// 去掉括号段：`孤勇者 (《英雄聯盟》主題曲)` → `孤勇者 `。
fn strip_bracketed(s: &str) -> String {
    let mut depth = 0usize;
    s.chars()
        .filter(|c| {
            if OPEN_BRACKETS.contains(c) {
                depth += 1;
                false
            } else if CLOSE_BRACKETS.contains(c) {
                depth = depth.saturating_sub(1);
                false
            } else {
                depth == 0
            }
        })
        .collect()
}

/// 拆分多艺术家（保留原文）：分隔符 `/`、`、`、`,`、`&`、`;`、`feat.`、`ft.`、`x`。
pub(crate) fn split_artists(artist: &str) -> Vec<String> {
    let lower = strip_bracketed(artist).to_lowercase();
    let unified = [" feat.", " ft.", " x "]
        .iter()
        .fold(lower, |s, sep| s.replace(sep, "/"));
    let mut out: Vec<String> = Vec::new();
    for part in unified.split(['/', '、', ',', '，', '&', ';', '；']) {
        let name = part.trim();
        if !name.is_empty() && !out.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            out.push(name.to_string());
        }
    }
    out
}

/// 艺术家名列表归一化（去空、去重）。
fn norm_names(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let s = simplify(n);
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// 标签里的艺术家是否可用（空或 `Unknown Artist` 占位值视为未知，匹配时只看时长）。
fn artist_is_known(artist: &str) -> bool {
    let names = norm_names(&split_artists(artist));
    !(names.is_empty() || (names.len() == 1 && names[0] == "unknownartist"))
}

/// 标题的三种形态：`strict` 保留括号内容，`core` 去掉括号段，`qualified` 标记是否带
/// 版本/副标题限定词（Live、DJ Version、《…》主题曲等）。
struct TitleNorm {
    strict: String,
    core: String,
    qualified: bool,
}

fn title_norm(title: &str) -> TitleNorm {
    let strict = simplify(title);
    let core = simplify(&strip_bracketed(title));
    let qualified =
        strict != core || VERSION_KEYWORDS.iter().any(|k| strict.ends_with(k));
    TitleNorm { strict, core, qualified }
}

// ===== 候选挑选 =====

/// 候选分级，数值越小越优：
/// - `0` 标题含括号内容完全一致（标签自身带限定词，如 `孤勇者 (Live)`）
/// - `1` 去括号后一致，且候选不带限定词（原版）
/// - `2` 去括号后一致，但候选带限定词（Live / 副标题版等）
/// - `3` 没有同名曲目，但候选所在专辑名 = 歌名且艺术家一致（整张专辑 rip 成一个文件，
///   如 37 分钟的《青年晚报》），拿专辑封面兜底
///
/// 接受规则：级别 0 直接接受；级别 1 需要艺术家一致**或**时长在容差内（艺术家未知时
/// 只看时长，否则同名翻唱会蒙混过关）；级别 2 必须时长在容差内（且艺术家已知时还要
/// 一致）——否则 `十一年` 会被 `十一年(DJ Version)` 这类同名不同版抢走封面；
/// 级别 3 必须艺术家一致。
///
/// 同级排序：艺术家一致优先，其次专辑名与标签一致（标签有专辑时避免挑到精选集封面），
/// 再看时长最接近，最后保持搜索结果原序。`album` 为标签里的专辑名（占位值传 None）。
pub(crate) fn pick_best<'a>(
    cands: &'a [Candidate],
    title: &str,
    artist: &str,
    album: Option<&str>,
    duration_secs: f64,
) -> Option<&'a Candidate> {
    let tag_title = title_norm(title);
    if tag_title.strict.is_empty() {
        return None;
    }
    let tag_artists = norm_names(&split_artists(artist));
    let artist_known = !tag_artists.is_empty()
        && !(tag_artists.len() == 1 && tag_artists[0] == "unknownartist");
    let tag_dur = (duration_secs > 0.0).then_some(duration_secs);
    let tag_album = album.map(simplify).filter(|a| !a.is_empty());

    struct Scored {
        tier: u8,
        artist_ok: bool,
        album_ok: bool,
        dur_delta: f64,
        idx: usize,
    }

    cands.iter()
        .enumerate()
        .filter_map(|(idx, c)| {
            let ct = title_norm(&c.title);
            let cand_artists = norm_names(&c.artists);
            let artist_ok = artist_known && cand_artists.iter().any(|a| tag_artists.contains(a));
            let cand_album = c.album.as_deref().map(simplify);
            let tier = if ct.strict.is_empty() {
                return None;
            } else if ct.strict == tag_title.strict && tag_title.qualified && ct.qualified {
                0
            } else if ct.core == tag_title.core && !ct.qualified {
                1
            } else if ct.core == tag_title.core {
                2
            } else if artist_ok && cand_album.as_deref() == Some(tag_title.core.as_str()) {
                3
            } else {
                return None;
            };
            let dur_delta = match (c.duration_ms, tag_dur) {
                (Some(ms), Some(secs)) if ms > 0 => Some((ms as f64 / 1000.0 - secs).abs()),
                _ => None,
            };
            let dur_ok = dur_delta.is_some_and(|d| d <= DURATION_TOLERANCE_SECS);
            let accepted = match tier {
                0 => true,
                1 => artist_ok || dur_ok,
                2 => dur_ok && (!artist_known || artist_ok),
                _ => true,
            };
            accepted.then(|| Scored {
                tier,
                artist_ok,
                album_ok: tag_album.is_some() && cand_album == tag_album,
                dur_delta: dur_delta.unwrap_or(f64::MAX),
                idx,
            })
        })
        .min_by(|a, b| {
            a.tier
                .cmp(&b.tier)
                .then(b.artist_ok.cmp(&a.artist_ok))
                .then(b.album_ok.cmp(&a.album_ok))
                .then(a.dur_delta.partial_cmp(&b.dur_delta).unwrap_or(Ordering::Equal))
                .then(a.idx.cmp(&b.idx))
        })
        .map(|s| &cands[s.idx])
}

/// 写回用的专辑名：按用户标签自身的简繁决定是否繁→简（繁体用户保留港台店原文）。
pub(crate) fn album_for_user(album: &str, title: &str, artist: &str) -> String {
    let tag = format!("{title}{artist}");
    if fast2s::convert(&tag) == tag {
        fast2s::convert(album)
    } else {
        album.to_string()
    }
}

// ===== iTunes Search API =====

/// `/search` 响应，只取 `results`。
#[derive(Deserialize)]
struct ItunesResponse {
    #[serde(default)]
    results: Vec<ItunesTrack>,
}

/// 字段全部可选：Apple 增删字段不会让反序列化整体失败（LRCLIB 改 schema 的教训）。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItunesTrack {
    #[serde(default)]
    wrapper_type: Option<String>,
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    collection_name: Option<String>,
    #[serde(default)]
    track_time_millis: Option<u64>,
    #[serde(default)]
    artwork_url100: Option<String>,
}

fn parse_itunes(json: &[u8]) -> AppResult<Vec<Candidate>> {
    let resp: ItunesResponse = serde_json::from_slice(json)
        .map_err(|e| AppError::OperationFailed(format!("iTunes 响应解析失败: {}", e)))?;
    Ok(resp
        .results
        .into_iter()
        .filter(|t| t.wrapper_type.as_deref().unwrap_or("track") == "track")
        .filter_map(|t| Some(Candidate {
            title: t.track_name?,
            artists: t.artist_name.map(|a| split_artists(&a)).unwrap_or_default(),
            duration_ms: t.track_time_millis.filter(|ms| *ms > 0),
            album: t.collection_name.map(|a| strip_release_suffix(&a).to_string()),
            cover_url: t.artwork_url100.map(|u| upscale_itunes_artwork(&u)),
        }))
        .collect())
}

/// 去掉 iTunes 给单曲/EP 发行加的后缀（`素顏 - Single` / `降臨 - EP`），专辑名更干净。
fn strip_release_suffix(album: &str) -> &str {
    const SUFFIXES: [&str; 2] = [" - Single", " - EP"];
    for suffix in SUFFIXES {
        if let Some(stripped) = album.strip_suffix(suffix) {
            return stripped.trim_end();
        }
    }
    album
}

/// `artworkUrl100` 是 100×100 缩略图，把尺寸段换成 600×600（同一张原图，约 100KB）。
fn upscale_itunes_artwork(url: &str) -> String {
    const THUMB_SEGMENT: &str = "/100x100bb";
    match url.rfind(THUMB_SEGMENT) {
        Some(i) => format!("{}/600x600bb{}", &url[..i], &url[i + THUMB_SEGMENT.len()..]),
        None => url.to_string(),
    }
}

/// 搜索 URL。艺术家未知（占位值）时只搜标题；多艺术家用空格连接而非 `/`。
fn itunes_search_url(title: &str, artist: &str) -> String {
    let term = if artist_is_known(artist) {
        format!("{} {}", title, split_artists(artist).join(" "))
    } else {
        title.to_string()
    };
    format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit=25&country=tw",
        urlencoding::encode(&term)
    )
}

// ===== 请求、节流与熔断 =====

/// 模块级带超时的 reqwest 客户端（与 `lyrics.rs` 同策略：10s 超时、自报身份）。
static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn client() -> &'static reqwest::Client {
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(concat!(
                "scx-music/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/shawicx/scx-music)"
            ))
            .build()
            .expect("reqwest client build failed")
    })
}

fn request_err(e: reqwest::Error) -> AppError {
    AppError::OperationFailed(format!("iTunes 请求失败: {}", e))
}

fn http_err(code: u16) -> AppError {
    AppError::OperationFailed(format!("iTunes HTTP {}", code))
}

async fn itunes_search(title: &str, artist: &str) -> AppResult<Vec<Candidate>> {
    let resp = client()
        .get(itunes_search_url(title, artist))
        .send()
        .await
        .map_err(request_err)?;
    let status = resp.status();
    if !status.is_success() {
        // 404/400 不会出现于 search（参数非法也返回 200 空结果）；其余非 2xx 均为服务端/限流
        return Err(http_err(status.as_u16()));
    }
    let body = resp.bytes().await.map_err(request_err)?;
    parse_itunes(&body)
}

/// 下载封面并解码校验：HTML 错误页、截断图不能当封面缓存。
async fn download_cover(url: &str) -> AppResult<Vec<u8>> {
    let resp = client().get(url).send().await.map_err(request_err)?;
    let status = resp.status();
    if !status.is_success() {
        return Err(http_err(status.as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > MAX_COVER_BYTES as u64) {
        return Err(AppError::OperationFailed("封面文件过大".to_string()));
    }
    let bytes = resp.bytes().await.map_err(request_err)?;
    if bytes.len() > MAX_COVER_BYTES {
        return Err(AppError::OperationFailed("封面文件过大".to_string()));
    }
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, image::ImageError> {
        image::load_from_memory(&bytes)?;
        Ok(bytes.to_vec())
    })
    .await
    .map_err(|e| AppError::from(format!("封面校验任务失败: {}", e)))?
    .map_err(|e: image::ImageError| AppError::OperationFailed(format!("封面解码失败: {}", e)))
}

/// 在线步骤的串行节流锁，值为上一次完成时间。持锁期间执行整个在线步骤（搜索 + 下载）。
static PACER: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);
/// 后台通道（曲库网格等批量触发）同时只有 1 个在途，排队任务不堆积；
/// 前台通道（当前播放歌曲）不占许可，最多只需等一个在途步骤。
static BACKGROUND_PERMITS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// 连续失败熔断状态（同步锁，临界区内无 await）。
struct Health {
    consecutive_failures: u32,
    breaker_until: Option<Instant>,
}

static HEALTH: Mutex<Health> = Mutex::new(Health { consecutive_failures: 0, breaker_until: None });

fn breaker_open() -> bool {
    HEALTH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .breaker_until
        .is_some_and(|t| Instant::now() < t)
}

fn record_outcome(ok: bool) {
    let mut h = HEALTH.lock().unwrap_or_else(|e| e.into_inner());
    if ok {
        h.consecutive_failures = 0;
        h.breaker_until = None;
        return;
    }
    h.consecutive_failures += 1;
    if h.consecutive_failures >= BREAKER_FAILURES {
        h.breaker_until = Some(Instant::now() + BREAKER_COOLDOWN);
        h.consecutive_failures = 0;
    }
}

/// 节流执行：按 `ONLINE_MIN_GAP` 拉开间隔，前后台共享同一节拍。
async fn paced<T, F, Fut>(priority: bool, job: F) -> AppResult<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = AppResult<T>>,
{
    let _permit = if priority {
        None
    } else {
        Some(
            BACKGROUND_PERMITS
                .acquire()
                .await
                .map_err(|_| AppError::OperationFailed("封面在线查询已关闭".to_string()))?,
        )
    };
    let mut last = PACER.lock().await;
    if let Some(t) = *last {
        let wait = ONLINE_MIN_GAP.saturating_sub(t.elapsed());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
    let result = job().await;
    *last = Some(Instant::now());
    result
}

/// 一次在线查询的输入。
pub(crate) struct OnlineQuery<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    /// 标签里的专辑名（占位值传 None），只参与候选排序。
    pub album: Option<&'a str>,
    pub duration_secs: f64,
    /// 当前播放歌曲：走前台通道，不排在曲库网格的批量请求后面。
    pub priority: bool,
    /// 为 false 时只取专辑信息、不下载封面（歌曲已有内嵌封面、只缺专辑名时）。
    pub want_cover: bool,
}

/// 查询 iTunes：搜索 → 挑候选 →（按需）下载封面。
pub(crate) async fn lookup_online(q: OnlineQuery<'_>) -> AppResult<Option<OnlineMatch>> {
    let OnlineQuery { title, artist, album, duration_secs, priority, want_cover } = q;
    if breaker_open() {
        return Err(AppError::OperationFailed(
            "在线查询暂时停用（连续失败，稍后自动恢复）".to_string(),
        ));
    }
    let result = paced(priority, || async {
        let cands = itunes_search(title, artist).await?;
        let Some(best) = pick_best(&cands, title, artist, album, duration_secs) else {
            return Ok(None);
        };
        let album = best
            .album
            .as_deref()
            .map(|a| album_for_user(a, title, artist));
        let cover = match &best.cover_url {
            Some(url) if want_cover => Some(download_cover(url).await?),
            _ => None,
        };
        Ok(Some(OnlineMatch { album, cover }))
    })
    .await;
    record_outcome(result.is_ok());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-01 的真实响应（`term=素颜 许嵩 何曼婷&country=tw`，截取前 2 条）。
    const LIVE_SEARCH_PAYLOAD: &str = r#"{"resultCount":2,"results":[
        {"wrapperType":"track","kind":"song","artistId":111,"artistName":"許嵩",
         "collectionName":"素顏 - Single","trackTimeMillis":238608,"country":"TWN","currency":"TWD",
         "primaryGenreName":"華語流行樂","isStreamable":false,
         "artworkUrl100":"https://is1-ssl.mzstatic.com/image/thumb/Music221/v4/f5/ba/72/ticket.bibixaxe.jpg/100x100bb.jpg",
         "trackName":"素顏 (with 何曼婷)","releaseDate":"2010-03-30T12:00:00Z"},
        {"wrapperType":"track","kind":"song","artistId":111,"artistName":"許嵩",
         "collectionName":"夢遊計","trackTimeMillis":273267,"country":"TWN","currency":"TWD",
         "primaryGenreName":"華語流行樂","isStreamable":false,
         "artworkUrl100":"https://is1-ssl.mzstatic.com/image/thumb/Music41/v4/52/2f/63/mzm.fubheoln.jpg/100x100bb.jpg",
         "trackName":"幻聽","releaseDate":"2012-07-10T07:00:00Z"}
    ]}"#;

    fn cand(title: &str, artist: &str, dur_secs: f64, album: Option<&str>) -> Candidate {
        Candidate {
            title: title.into(),
            artists: split_artists(artist),
            duration_ms: (dur_secs > 0.0).then(|| (dur_secs * 1000.0) as u64),
            album: album.map(Into::into),
            cover_url: Some("https://example.com/100x100bb.jpg".into()),
        }
    }

    // ===== 归一化 =====

    #[test]
    fn simplify_converts_script_and_drops_punctuation() {
        assert_eq!(simplify("陳奕迅"), "陈奕迅");
        assert_eq!(simplify("孤勇者 (Live)"), "孤勇者live");
        assert_eq!(simplify("  A & B! "), "ab");
    }

    #[test]
    fn strip_bracketed_removes_nested_segments() {
        assert_eq!(
            strip_bracketed("孤勇者 (《英雄聯盟:雙城之戰》動畫劇集中文主題曲)"),
            "孤勇者 "
        );
        assert_eq!(strip_bracketed("十一年(DJ Version)"), "十一年");
        assert_eq!(strip_bracketed("素顏 (with 何曼婷)"), "素顏 ");
        // 未闭合的左括号：其后内容全部丢弃，不会把副标题拼回标题
        assert_eq!(strip_bracketed("歌名 (Live"), "歌名 ");
    }

    #[test]
    fn split_artists_handles_common_separators() {
        assert_eq!(split_artists("许嵩/何曼婷"), ["许嵩", "何曼婷"]);
        assert_eq!(split_artists("DJ阿聖 & 邱永傳"), ["dj阿聖", "邱永傳"]);
        assert_eq!(split_artists("A feat. B"), ["a", "b"]);
        assert_eq!(split_artists("Nicholas 張棟樑"), ["nicholas 張棟樑"]);
        assert!(split_artists("").is_empty());
        assert!(split_artists("Unknown Artist").len() == 1);
    }

    // ===== 候选挑选 =====

    #[test]
    fn pick_best_matches_traditional_candidate_against_simplified_tag() {
        let cands = parse_itunes(LIVE_SEARCH_PAYLOAD.as_bytes()).unwrap();
        // 标签是简体「素颜」，港台店返回繁体「素顏 (with 何曼婷)」：副标题版，靠时长 238s 接受
        let best = pick_best(&cands, "素颜", "许嵩/何曼婷", None, 238.0).unwrap();
        assert_eq!(best.title, "素顏 (with 何曼婷)");
        assert_eq!(best.album.as_deref(), Some("素顏"));
    }

    #[test]
    fn pick_best_rejects_versioned_candidate_with_wrong_duration() {
        // 《十一年》在港台店只有 DJ 版：标题去括号后一致但带限定词，且时长差 85s → 拒绝
        let cands = vec![cand("十一年(DJ Version)", "DJ阿聖 & 邱永傳", 339.0, Some("舞曲精選集"))];
        assert!(pick_best(&cands, "十一年", "邱永传", None, 254.0).is_none());
    }

    #[test]
    fn pick_best_prefers_exact_artist_over_cover_version() {
        let cands = vec![
            cand("孤勇者", "田一名", 256.0, Some("翻唱")),
            cand("孤勇者", "陈奕迅", 257.0, Some("孤勇者")),
        ];
        let best = pick_best(&cands, "孤勇者", "陈奕迅", None, 256.0).unwrap();
        assert_eq!(best.album.as_deref(), Some("孤勇者"));
    }

    #[test]
    fn pick_best_ignores_duration_when_tag_duration_is_bogus() {
        // 整张专辑 rip 成一个文件的歌：标签时长 2262s 明显不对，标题 + 艺术家一致即接受
        let cands = vec![cand("青年晚報", "許嵩", 249.0, Some("青年晚報"))];
        let best = pick_best(&cands, "青年晚报", "许嵩", None, 2262.0).unwrap();
        assert_eq!(best.album.as_deref(), Some("青年晚報"));
    }

    #[test]
    fn pick_best_with_unknown_artist_requires_duration() {
        let cands = vec![cand("素顏 (with 何曼婷)", "許嵩", 238.0, None)];
        assert!(pick_best(&cands, "素颜", "", None, 238.0).is_some());
        assert!(pick_best(&cands, "素颜", "Unknown Artist", None, 300.0).is_none());
        // 艺术家未知时原版候选同样只靠时长
        let cands = vec![cand("素顏", "路人甲", 300.0, None)];
        assert!(pick_best(&cands, "素颜", "", None, 238.0).is_none());
        assert!(pick_best(&cands, "素颜", "", None, 300.0).is_some());
    }

    #[test]
    fn pick_best_returns_none_for_empty_input() {
        assert!(pick_best(&[], "素颜", "许嵩", None, 238.0).is_none());
        assert!(pick_best(&[cand("素顏", "許嵩", 238.0, None)], "", "许嵩", None, 238.0).is_none());
    }

    #[test]
    fn pick_best_strict_title_beats_looser_matches() {
        // 标签自身带括号：与候选括号内容完全一致者优先于去掉括号后同名的
        let cands = vec![
            cand("孤勇者 (《英雄聯盟》主題曲)", "陳奕迅", 256.0, None),
            cand("孤勇者 (Live)", "陳奕迅", 282.0, None),
        ];
        let best = pick_best(&cands, "孤勇者 (Live)", "陈奕迅", None, 282.0).unwrap();
        assert_eq!(best.title, "孤勇者 (Live)");
    }

    #[test]
    fn pick_best_prefers_release_matching_album_tag() {
        // 标签有专辑《我等你》：同样命中时挑该发行版，而不是排在前面的精选集（封面不同）
        let cands = vec![
            cand("後來", "劉若英", 341.0, Some("滾石香港黃金十年 - 劉若英精選")),
            cand("後來", "劉若英", 341.0, Some("我等你")),
        ];
        let best = pick_best(&cands, "后来", "刘若英", Some("我等你"), 341.0).unwrap();
        assert_eq!(best.album.as_deref(), Some("我等你"));
        // 标签专辑为占位值时不参与排序，维持搜索原序
        let best = pick_best(&cands, "后来", "刘若英", Some("Unknown Album"), 341.0).unwrap();
        assert!(best.album.as_deref().unwrap().contains("滾石"));
    }

    #[test]
    fn pick_best_matches_album_rip_by_album_title() {
        // 整张专辑 rip 成一个文件：没有同名曲目，专辑名 = 歌名 且艺术家一致 → 专辑封面兜底
        let cands = vec![cand("雅俗共賞", "許嵩", 249.0, Some("青年晚報"))];
        let best = pick_best(&cands, "青年晚报", "许嵩", None, 2262.0).unwrap();
        assert_eq!(best.album.as_deref(), Some("青年晚報"));
        // 艺术家对不上就不兜底
        assert!(pick_best(&cands, "青年晚报", "路人甲", None, 2262.0).is_none());
        // 艺术家未知也不兜底（规则太弱，只认艺术家一致）
        assert!(pick_best(&cands, "青年晚报", "", None, 2262.0).is_none());
    }

    // ===== iTunes 响应解析与 URL =====

    #[test]
    fn parse_itunes_fixture() {
        let cands = parse_itunes(LIVE_SEARCH_PAYLOAD.as_bytes()).unwrap();
        assert_eq!(cands.len(), 2);
        let first = &cands[0];
        assert_eq!(first.artists, ["許嵩"]);
        assert_eq!(first.duration_ms, Some(238608));
        // " - Single" 后缀被去掉；缩略图 URL 换成 600×600
        assert_eq!(first.album.as_deref(), Some("素顏"));
        assert!(first.cover_url.as_deref().unwrap().ends_with("/600x600bb.jpg"));
    }

    #[test]
    fn parse_itunes_tolerates_missing_fields_and_non_track_entries() {
        let cands = parse_itunes(br#"{"results":[{"wrapperType":"collection","collectionName":"x"},{"trackName":"t"}]}"#).unwrap();
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].title, "t");
        assert!(cands[0].cover_url.is_none());
        // 非法 JSON 是 Err（不缓存负结果）
        assert!(parse_itunes(b"<html>").is_err());
    }

    #[test]
    fn upscale_artwork_replaces_only_thumbnail_segment() {
        assert_eq!(
            upscale_itunes_artwork("https://x/y.jpg/100x100bb.jpg?a=1"),
            "https://x/y.jpg/600x600bb.jpg?a=1"
        );
        assert_eq!(upscale_itunes_artwork("https://x/y.jpg"), "https://x/y.jpg");
    }

    #[test]
    fn itunes_search_url_encodes_term_and_uses_tw_storefront() {
        let url = itunes_search_url("素颜", "许嵩/何曼婷");
        assert_eq!(
            url,
            "https://itunes.apple.com/search?term=%E7%B4%A0%E9%A2%9C%20%E8%AE%B8%E5%B5%A9%20%E4%BD%95%E6%9B%BC%E5%A9%B7&media=music&entity=song&limit=25&country=tw"
        );
        // 艺术家是占位值时只搜标题
        let url = itunes_search_url("素颜", "Unknown Artist");
        assert!(url.contains("term=%E7%B4%A0%E9%A2%9C&"));
    }

    #[test]
    fn album_for_user_follows_tag_script() {
        // 简体标签 → 专辑名转简体；繁体标签 → 保留原文；英文标签不受影响
        assert_eq!(album_for_user("自定義", "城府", "许嵩"), "自定义");
        assert_eq!(album_for_user("自定義", "城府", "許嵩"), "自定義");
        assert_eq!(album_for_user("Parachutes", "Yellow", "Coldplay"), "Parachutes");
    }

    // ===== 联网冒烟（默认忽略，手动跑：`cargo test itunes_live -- --ignored`） =====

    /// 走真实请求 + 解析 + 挑选 + 下载，Apple 再改 schema / 封面尺寸段时手动可发现。
    #[test]
    #[ignore = "需要访问 itunes.apple.com"]
    fn itunes_live_end_to_end() {
        use tauri::async_runtime::block_on;

        let hit = block_on(lookup_online(OnlineQuery { title: "素颜", artist: "许嵩/何曼婷", album: None, duration_secs: 238.0, priority: true, want_cover: true })).unwrap().unwrap();
        assert_eq!(hit.album.as_deref(), Some("素颜"));
        let cover = hit.cover.unwrap();
        assert!(image::load_from_memory(&cover).is_ok());

        // 繁体标签：专辑名保留繁体原文
        let trad = block_on(lookup_online(OnlineQuery { title: "素顏", artist: "許嵩", album: None, duration_secs: 238.0, priority: true, want_cover: true })).unwrap().unwrap();
        assert_eq!(trad.album.as_deref(), Some("素顏"));

        let west = block_on(lookup_online(OnlineQuery { title: "Yellow", artist: "Coldplay", album: Some("Parachutes"), duration_secs: 269.0, priority: true, want_cover: true })).unwrap().unwrap();
        assert_eq!(west.album.as_deref(), Some("Parachutes"));

        // 港台店没有的歌 → Ok(None)
        assert!(block_on(lookup_online(OnlineQuery { title: "心愿", artist: "四个女生", album: None, duration_secs: 160.0, priority: true, want_cover: true })).unwrap().is_none());
    }
}
