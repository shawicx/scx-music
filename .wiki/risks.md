# 风险点

## 高频 IPC

**风险：** 进度更新事件每 500ms 推送一次，频谱数据每 16ms 推送
**影响：** CPU 占用和前端渲染压力
**缓解：** 进度频率合理；频谱数据仅在播放且可视化开启时推送

## 外部依赖

### LRCLIB API
**风险：** LRCLIB 服务不可用或响应慢
**影响：** 歌词获取失败
**缓解：** 三级降级策略 (SQLite 缓存 → 内嵌歌词 → LRCLIB API)，缓存命中不依赖网络；`none` 负缓存 7 天过期 + 无歌词态可手动「重新搜索歌词」

**风险：** LRCLIB 单方面改响应 schema / 参数语义（已发生）
**教训（2026-12-01）：** LRCLIB 把响应字段从 snake_case 改成 camelCase，`lyrics.rs` 的 `LrclibSearchResult` 按旧字段名反序列化，**每一次在线请求都 `missing field track_name`**；错误走 `Err` 不缓存、前端静默 catch，表面上只是「很多歌没歌词」，没有任何明显报错，实际在线歌词整体失效而 `source='lrclib'` 缓存为 0 条。
**缓解：** ① 结构体 `#[serde(rename_all = "camelCase")]` + `alias` 兼容两代字段名；② 保留默认忽略的联网冒烟测试 `lrclib_live_end_to_end`（`cargo test lrclib_live -- --ignored`），发版前手跑一次即可发现 schema 漂移；③ 排查「没歌词」先查 `lyrics` 表 `source` 分布——`lrclib` 长期为 0 就是在线链路坏了，而不是曲库没歌词。

### iTunes Search API（在线封面/专辑，2026-12-02）
**风险：** 限流、服务不可用、单方面改 schema / 封面尺寸段
**影响：** 缺内嵌封面的歌拿不到封面、缺专辑标签的歌补不上专辑名
**缓解：** ① 全局串行节流 3.1s/次（Apple 文档建议约 20 次/分钟）+ 连续失败 3 次熔断 5 分钟；② `Ok(None)`（确认无，写 7 天负缓存）与 `Err`（网络错误，不缓存）严格区分，与歌词同策略；③ `ItunesTrack` 字段全 `Option`，`itunes_live_end_to_end` 联网冒烟（`cargo test itunes_live -- --ignored`）发版前手跑

**选型教训（2026-12-01 实测）：** iTunes `country=cn` 对中文歌全部返回空（0/28），必须用港台店 `tw`；港台店返回繁体，与简体标签逐字比不上，必须 `fast2s` 繁→简后再比对、写回时按用户标签简繁转换，否则「自定义/自定義」会裂成两张专辑。网易云非官方接口虽对华语覆盖最好、最快，但连续约 11 次请求后被反爬限流返回空，且与「真没有」形态相同，无法安全区分，不适合做自动链路。Deezer 在国内网络直接超时；MusicBrainz 大量 503 且每首 2–3 次请求

**匹配风险：** 同名不同版（Live / DJ / 翻唱）抢封面。缓解见 `online_metadata.rs::pick_best` 分级规则：带版本限定词的候选必须时长 ±3s 内；艺术家未知时只认时长；整张专辑 rip 的文件按「专辑名 = 歌名且艺术家一致」兜底拿专辑封面。手动入口：歌曲右键「在线匹配封面/专辑」可重新匹配；错配时同入口覆盖

## 阻塞 IO

### 文件扫描
**风险：** `scan_music_folder` 递归扫描大型文件夹可能阻塞
**影响：** UI 冻结
**缓解：** 目前在主线程，未来可改为异步。**2026-06-21：** 加递归深度上限 16、文件总数上限 50000、跳过符号链接（`symlink_metadata`），防止循环符号链接栈溢出和超大目录卡死

### 数据库操作
**风险：** 大批量 upsert 可能阻塞
**影响：** UI 冻结
**缓解：** 使用事务批量操作，bootstrap 单次加载

## Shell 风险

**当前状态：** 无直接 shell 调用
**未来风险：** 如果添加 shell plugin 需要严格参数验证

## Capability 风险（最小权限设计，2026-06-20 收紧）

**当前权限分布（按窗口）：**
- **主窗口 `default.json`**：`core:default` + `opener:default` + `dialog:default` + `updater:default` + 7 个具体 window 权限（含 `allow-get-all-windows`，`core:default` 隐含）。`process:default` 已随 `tauri-plugin-process` 于 2026-12-16 移除
- **`shortcuts.json`**：3 个具体 global-shortcut 权限（注册/注销/查询）
- **`desktop-lyrics.json`**：16 项（webview/app/event + 12 个 window allow-*，含 `allow-get-all-windows`）
- **`mini-player.json`**：17 项（同上 + set-always-on-top / is-visible / set-focus，含 `allow-get-all-windows`）
- **`desktop-lyrics-lock.json`**：4 项（webview/app/event listen/emit，36×36 锁按钮窗口最小集）

**风险：** 3 个子窗口已移除 `core:default` 聚合权限，改用具体 allow-* 列表。命令级权限（自定义 permission 文件）尚未引入，所有 `#[tauri::command]` 默认对拥有 `core:webview:default` 的窗口可达 —— 这是已知 P1 收紧方向。

**风险：** Tauri v2 权限模型按**发起调用的窗口**检查 capability。跨窗口调用（如 `mini-player` 窗口调 `main.setFocus()`）需要发起方持有相应权限，不是目标窗口。

> **⚠️ 踩坑记录（2026-06-26 修复）：** `ebf31ff`（2026-06-20 收紧）把子窗口的 `core:default` 拆解成精确 allow-* 列表时，**漏掉了 `allow-get-all-windows`**（它原本隐含在 `core:default` 中）。而 `WebviewWindow.getByLabel()` 内部调用 `get_all_windows` IPC 命令，任何子窗口用 `getByLabel()` 操作其他窗口都会权限拒绝、异常被 catch 静默吞掉。
>
> **两个由此引发的 bug：**
> 1. **mini-player 无法回到主窗口** —— `exit()` 里 `getByLabel('main')` 抛 `get_all_windows not allowed on window "mini-player"`，exit 失败
> 2. **桌面歌词锁定后无锁图标** —— `updateLockWindowVisibility()` 里 `getByLabel('desktop-lyrics-lock')` 抛同样异常进 catch，锁窗口 show 永不执行
>
> **修复：** 给 `mini-player.json` 和 `desktop-lyrics.json` 补 `core:window:allow-get-all-windows`。**教训：** 拆解聚合权限（`core:default`）时，必须逐项核对每个跨窗口 API 调用链的权限覆盖，尤其注意 `getByLabel` 这类隐式依赖多命令的 API。

**防回归：** 未来给子窗口加 `WebviewWindow.getByLabel(label)` / `getAll()` / `getCurrentWindow()` 之外的跨窗口操作时，确认该窗口的 capability 含 `allow-get-all-windows`（或改用 Rust 侧 `app.emit_to` + 事件驱动，避免前端跨窗口句柄操作）。

## CSP 风险（仅打包版强制执行，2026-12-13）

**当前状态：** `tauri.conf.json` → `app.security.csp`。打包版页面经 Tauri 自定义协议（`tauri://`）下发，CSP 作为 HTML 的响应头生效；`tauri dev` 时页面由 Vite dev server 直接提供、不经该协议，**没有任何 CSP 头** —— 所以 CSP 问题只在打包版暴露，dev 一切正常不能说明 CSP 没问题。Tauri 只自动给 `script-src` / `style-src` 补 nonce 和 hash，其余放行项（`connect-src` 的 IPC 协议、`img-src` 的 `blob:`）都要自己写。

> **⚠️ 踩坑记录（2026-12-13 修复，v0.0.9）：** 同一根因（CSP 只在打包版生效）引发两个 bug，表现都是「封面空白」。
>
> **1. 所有封面空白 —— `img-src` 缺 `blob:`。** 封面走 Blob URL（`useCoverArt.ts`），WebKit 不把 `blob:` 算作 `'self'`，`<img>` 被拦、`@load` 不触发、`opacity` 停在 0。封面功能在上个发版之后才引入，v0.0.9 是第一个带封面的发版，所以到发版才暴露。
>
> **2. 无封面的歌也是空白方框、不显示占位图标 —— `connect-src` 没放行 IPC 协议。** Tauri 的 IPC 首选 `fetch('ipc://localhost/<cmd>')`（Windows 为 `http://ipc.localhost`）；被 CSP 拦掉后 Tauri **静默回退**到 postMessage 通道。回退通道里 raw 响应（`tauri::ipc::Response`）不是 `ArrayBuffer` 而是数字数组，空 body 是 `[]`：`[].byteLength` 为 `undefined`，原先的 `!buf || buf.byteLength === 0` 判空失效 → 给空 Blob 建了 URL → `<img>` 加载失败。副作用：回退通道下封面字节被序列化成 JSON 数组再 `eval`，体积约 4 倍。单测 mock 的是 `ArrayBuffer(0)`，所以测不出来。
>
> **识别特征：** `CoverArt` 的空白方框 = `coverUrl` 非空（占位图标已撤）但图画不出来；带底色 + 音符图标才是占位态（加载中 / 无封面）。后端封面缓存目录（`app_cache_dir()/covers`）里有文件、界面却空白 → 问题 1；只有无封面的歌空白、有封面的正常 → 问题 2。
>
> **修复：** `img-src` 增加 `blob:`；`connect-src` 按 Tauri 文档写法增加 `ipc: http://ipc.localhost`，打包版回到与 dev 相同的 IPC 通道；`useCoverArt` 先把响应统一成 `Uint8Array` 再判空，两种形态都正确（回退通道仍可能出现，前端不能假定 `ArrayBuffer`）。

**防回归：** 前端新增图片来源（`blob:`、外链域名）或新的 `fetch`/WebSocket 目标域名时，必须同步放行对应 CSP 指令（`img-src` / `connect-src`），**不要删掉 `blob:` 和 `ipc: http://ipc.localhost`**；消费 raw IPC 响应的代码要兼容 `ArrayBuffer` 与数字数组两种形态。改动 CSP 或 IPC 后用**打包产物**验证，dev 模式验证不了 CSP。

## P0 加固（2026-06-20）

本次加固修复了全量代码审查发现的 8 个 P0 级问题。详细 spec/plan 见 `superpowers/specs|plans/2026-06-20-p0-hardening-*.md`。

### SQL 注入
**风险点：** `commands/stats.rs::build_time_filter` 曾用 `format!()` 把前端传入的 `start`/`end` 日期字符串拼进 SQL
**缓解：** 重构返回 `(String, Vec<SqlValue>)` 元组，绝对日期模式改用 `?` 占位符 + `SqlValue::Text` 参数化绑定。5 个 `stats_*` 命令全部改用 `params_from_iter`

### 统计数据口径一致性
**风险点：** `stats_listening_overview.play_count` 曾累计 `songs.play_count`（全库），不参与时间过滤；`stats_top_songs`/`stats_top_artists` 同问题
**缓解：** 三处 `play_count` 字段统一改为 `COUNT(*) FROM play_history`，与同函数其他指标（duration/genre/artist）保持口径一致。前端报告 Tab 选「周/月/年」时显示的播放次数现在会随周期变化

### 配置注入（set_setting 白名单）
**风险点：** `set_setting(key, value)` 曾接受任意 key
**缓解：** `ALLOWED_EXACT_KEYS`（9 项）+ `ALLOWED_KEY_PREFIXES`（4 项 `mini-player.` / `desktop-lyrics.` / `shortcut.` / `lyric.offset.`）白名单，前缀匹配要求非空子键（`shortcut.` 本身会被拒绝）。`get_setting`/`get_all_settings` 不加白名单（读取无副作用）

### 路径遍历
**风险点：** `export_playlist_m3u`/`export_playlist_pls`/`export_backup`/`export_settings`/`import_backup`/`import_settings` 共 6 个命令曾直接 `fs::write/read` 前端传入的任意路径
**缓解：** 新增 `validate_user_path` 函数，要求绝对路径 + 拒绝 `..` 段。6 个命令开头统一调用。合法用户流程（dialog 返回的路径都是绝对且无 `..`）不受影响

### Mutex 中毒连锁 panic
**风险点：** 音频模块 14 处 `lock().unwrap()`，任一线程 panic 让 Mutex 中毒后所有 lock 都会连锁 panic
**缓解：** 新增 `audio::lock_or_recover` 辅助函数，中毒时 `unwrap_or_else(|e| e.into_inner())` 取出内部数据继续服务。**使用策略（见函数 doc）：** 进度线程和批量操作（player_set_queue/next/previous）用本函数；单步 IPC 命令（player_pause/resume/seek 等）保留 `.lock().map_err(...)?`，让前端能感知错误。另：`commands/playlists.rs` 的 `UNIX_EPOCH.unwrap()` 同步改为 `unwrap_or_default()`

### Sequential/Shuffle 行为
**风险点：** `engine.rs::next_index` 中 `Sequential` 和 `RepeatAll` 行为完全相同（都循环），`Shuffle` 不是真随机（只是顺序往后走）
**缓解：**
- **Sequential**：到末尾返回 `None`（不再循环）；`player_next` 命令检测到 None 不切歌；歌曲自然播完时进度线程检测到 None 不触发下一首，播放自然停止 —— 这是 Sequential 的正确语义
- **Shuffle**：用 `rand::seq::SliceRandom::choose` 从「非当前 index」中随机选，避免连续两次同一首；单曲队列（len==1）特判返回 `Some(0)`

### 监听器累积泄漏
**风险点：** `useMiniPlayer`/`useDesktopLyrics`/`useLyrics` 三处 composable 在主窗口被多次调用时每次都注册新的 Tauri 事件监听器，组件挂载/卸载累积导致监听器数量单调增长
**缓解：**
- **useMiniPlayer/useDesktopLyrics**：模块级状态 + 幂等 init guard（参考 `usePlayer.ts::listenersSetup` 模式）。删除 `onUnmounted` 中对模块级 unlistens 的清理（监听器随 webview 销毁自动回收）
- **useLyrics**：因为接受 `currentSong` ref 参数不能完全单例化，改用 `_listenPromise` 追踪 listen 的 promise，`onUnmounted` 改为 async 先 await promise 再 unlisten —— 修复"组件在 listen 完成前卸载导致监听器泄漏"的竞态

### useDesktopLyrics lyrics 实例缓存
**风险点：** `useDesktopLyrics` 在 lyrics 窗口内调用 `useLyrics(currentSong)`，每次调用 useDesktopLyrics 都会新建 useLyrics 实例（叠加多个 audio:progress 监听）
**缓解：** `lyricsInstance` 模块级缓存，仅在 lyrics 窗口首次调用时创建 useLyrics 实例。`currentSong` 是模块级 ref，lyrics 实例的 `watch(currentSong)` 只注册一次

## P1 后端健壮性（2026-06-21）

本次修复了后端架构债务 + 5 项命令级健壮性问题。详细 spec/plan 见 `superpowers/specs|plans/2026-06-21-p1-backend-robustness-*.md`。

### AppError 全量迁移（架构债务）
**风险点：** `error.rs` 的 `AppError`/`AppResult` 曾是死代码（未编译进 crate），50+ 命令返回 `Result<T, String>` 用 `.map_err(|e| e.to_string())?` 样板
**缓解：** 启用 `mod error` + `serde::Serialize`，全量迁移 commands/*.rs 和 audio/*.rs 到 `AppResult`。`From<String>/From<io::Error>/From<rusqlite::Error>/From<serde_json::Error>` 自动转换让 `?` 直接工作。前端 `errorHandler.ts` 适配 `{type, message}` 结构（`AppInvokeError` 类保留 payload 供分类处理）

### rename_song 原子性
**风险点：** `rename_song` 6 步操作无事务，文件重命名成功后 DB 更新失败导致文件找不到；Lofty 写失败静默跳过
**缓解：** DB UPDATE 包裹在 `conn.transaction()` 内；若 DB 失败且文件已重命名，best-effort 回滚文件名（`rename(new→old)`，失败打日志含两路径）；Lofty 读/写失败显式报错（不再静默跳过）

### fetch_lrclib 错误区分
**风险点：** `fetch_lrclib` 曾把所有错误 `.ok()?` 吞掉返回 `None`，前端把 `source='none'` 缓存 —— 一次网络抖动后这首歌歌词永久被判无
**缓解：** 区分「无歌词」（HTTP 200 空结果 → `Ok(None)`，缓存 `source='none'`）和「网络错误」（请求失败/非 2xx/JSON 解析失败 → `Err(AppError)`，不缓存，向上传播让用户可重试）。模块级 `OnceLock<reqwest::Client>` 10s 超时

### scan_music_folder 递归防护
**风险点：** `scan_music_folder` 递归无深度上限，跟随符号链接，无文件数上限 —— 循环符号链接可致栈溢出，超大目录可卡死
**缓解：** `MAX_RECURSION_DEPTH=16` + `MAX_FILES_TOTAL=50_000` + `symlink_metadata` 跳过符号链接。超限静默截断/跳过（用户可能不知道有循环符号链接）

### bootstrap N+1 prepare
**风险点：** `get_bootstrap_data` 循环内对每个 playlist 重复 prepare 同一 SQL（N+1 prepare）
**缓解：** 改单条 `SELECT playlist_id, song_id FROM playlist_songs ORDER BY playlist_id, sort_order` + Rust 侧 `HashMap::entry().or_default()` 分组。行为无变化（每个 playlist 内歌曲顺序仍按 sort_order 保留）

## P2 D4 AppError 残留清理（2026-06-21）

P1 启用 AppError 时保留了 60 处 `.map_err(|e| e.to_string())?` 残留（依赖 `From<String>` 自动转 `OperationFailed`，前端拿不到细分 variant）。本次清理替换了 **45 处**：

- 所有 `db.0.lock().map_err(|e| e.to_string())?` → `crate::audio::lock_or_recover(&db.0)`（P0 中毒自愈模式，bootstrap/settings/playlists/stats/songs/lyrics/import_export/device 共 41 处）
- `commands/window.rs`（2 处）：`win.hide()`/`win.show()` → 裸 `?`，依赖新增的 `From<tauri::Error>`
- `commands/shortcuts.rs` 的 `register/unregister`（2 处）：→ 裸 `?`，依赖新增的 `From<tauri_plugin_global_shortcut::Error>`
- rusqlite/fs/serde_json 调用在 P1 迁移时已改为直接 `?`（走 `From<rusqlite::Error>`→Database、`From<io::Error>`→FileOperation、`From<serde_json::Error>`→OperationFailed），本计划无需再改

**新增 2 个 `From` 实现**（`error.rs`）：`From<tauri::Error>` 和 `From<tauri_plugin_global_shortcut::Error>`，均转 `OperationFailed`。

**保留 11 处**（设计性决策）：
- `audio/commands.rs`（7）+ `audio/device.rs`（2）+ `audio/analyzer_cmds.rs`（2）共 11 处 **AudioState 锁**：单步 IPC 命令保留 `.map_err(|e| e.to_string())?`，让前端能感知 lock 中毒错误（与 P0 doc 中 `lock_or_recover` 的使用策略一致 —— 进度线程/批量操作用自愈，单步命令保留错误传播）

**另保留 9 处**（技术限制 + 自定义上下文）：
- `commands/shortcuts.rs`（4）：`parse::<Shortcut>()` 的 `HotKeyParseError` 来自非直接依赖 crate（`global_hotkey`），无法在 `error.rs` 写 `From`，仍经 `From<String>` 桥接
- `commands/songs.rs::rename_song`（5）：`format!("Song not found: {}", e)?` 等自定义上下文 —— 有上下文价值，依赖 `From<String>` 转 OperationFailed

**前端影响**：`AppInvokeError.errorType` 现在能拿到 `FileOperation` / `Database` 等细分 variant，便于按错误类别分类显示 toast（实际改造留待 P3）。

## 大文件风险

### 音频文件
**风险：** 大型音频文件 (如 FLAC 专辑) 可能占用大量内存
**影响：** 内存占用增加
**缓解：** Rodio 流式解码，不一次性加载整个文件

### 数据库
**风险：** 大量歌曲元数据导致数据库增大
**影响：** 启动加载时间
**缓解：** 已添加索引，bootstrap 单次加载

## 内存风险

### 进度线程
**风险：** 线程未正确停止导致内存泄漏
**缓解：** 使用 `Arc<AtomicBool>` 控制线程生命周期

### 音频引擎
**风险：** OutputStream 未正确释放
**缓解：** 使用 `_stream` 字段保持生命周期，stop 时正确清理

### 音频输出设备兼容性
**风险：** CPAL/CoreAudio 在部分 macOS 设备上 `default_output_config()` 和 `supported_output_configs()` 均失败
**影响：** 用户无法切换到特定输出设备
**缓解：** 三层回退链（标准路径 → supported_configs → 硬编码配置），复合设备优先使用 `default_output_device()` 句柄避免匹配到输入变体

### 前端状态
**风险：** 大量歌曲数据占用内存
**影响：** 浏览器内存压力
**缓解：** 已实现虚拟滚动 (VirtualSongTable.vue)，仅渲染可见节点

## 并发风险

### 音频状态
**风险：** 多个 Command 同时修改 AudioState
**缓解：** 使用 `Arc<Mutex<T>>` 保护

### 数据库
**风险：** 并发写入导致锁定
**缓解：** Tauri 单进程 + WAL 模式

## 文件系统风险

### 路径处理
**风险：** 符号链接、相对路径可能导致文件重复或丢失
**缓解：** 使用绝对路径，upsert_songs 基于 file_path UNIQUE 约束去重

### 权限问题
**风险：** 文件权限不足导致读取失败
**缓解：** 错误处理和用户提示

### 文件删除
**风险：** 音频文件被删除后数据库中有 orphaned records
**缓解：** 未来可添加文件存在性检查

## 线程安全

### 进度线程
**风险：** 访问共享状态时数据竞争
**缓解：** 正确使用 Mutex，及时释放锁

### 音频引擎
**风险：** 跨线程传递不安全的类型
**缓解：** 使用 `unsafe impl Send for AudioEngine` (已验证安全性)

### FFT 分析线程
**风险：** SampleBuffer 并发读写
**缓解：** Mutex 保护 buffer，批量读写减少竞争
**备注（2026-09-19 重设计）：** FFT_SIZE 升到 1024、60fps 推送后线程负载仍可忽略（单次 1024 点 FFT ≈ 微秒级）；通道为 Channel 点对点，仅可视化开启且全屏页挂载时存在

## 错误处理

### IPC 调用
**风险：** 网络错误、序列化错误
**缓解：** 使用 `Result<T, String>` 返回，前端 try-catch

### 文件 IO
**风险：** 文件不存在、权限不足
**缓解：** 使用 `?` 传播错误，前端显示错误提示

## 桌面歌词窗口跨平台风险

- **macOS 打包后透明失效（2026-08 修复）**：部分 macOS 版本/打包场景下 WKWebView 原生层绘制不透明背景，`transparent: true` 失效（tauri#13415）。已做双保险：`app.macOSPrivateApi: true` + Cargo `macos-private-api` feature + `lib.rs::make_nswindow_transparent`（objc 直接设 `NSWindow setOpaque:NO` + clearColor 背景，绕过 Tauri 抽象层）。若未来升级 Tauri 版本后原生层行为变化，此 objc 路径仍需保留观察
- **macOS 透明窗口在某些桌面壁纸下出现黑边**：已通过 `shadow: false` + 圆角 8px 缓解，但仍可能在动态壁纸/特定主题下出现
- **Windows 透明窗口 + alwaysOnTop 在部分全屏应用（游戏、视频播放器全屏）下可能被遮挡**：MVP 接受此限制，用户可退出全屏或调整 always-on-top 行为（未来扩展）
- **锁定后无法从窗口本身解锁**：`setIgnoreCursorEvents(true)` 是整窗穿透，LockBadge 也不可点击；依赖 SettingsView "锁定"复选框作为唯一解锁入口（已加 tooltip 提示"锁定后窗口点击穿透，可在此解锁"）
- **窗口位置在多显示器场景的持久化**：拖到副屏后位置仍持久化，但若副屏被移除/分辨率变化，Tauri 自动夹紧到主屏可见区
- **跨 webview 的事件订阅开销**：`audio:progress` 每 500ms 广播到所有 webview，desktop-lyrics 窗口隐藏时仍接收；useLyrics 内部仅更新 `currentLineIndex` ref，开销可忽略

## 窗口生命周期风险（2026-12-16）

> **⚠️ 踩坑记录（2026-12-16 修复）：Windows 点关闭按钮后界面与任务栏图标全部消失，只剩任务管理器里的后台进程；再点快捷方式只会再堆一个进程。**
>
> **根因：** 没有任何关闭拦截。Tauri 只在**所有**窗口销毁后才退出进程，`main` 被真正销毁后，三个 `visible: false` 的辅助窗口（`desktop-lyrics` / `desktop-lyrics-lock` / `mini-player`）仍让进程常驻；主窗口 webview 一并销毁，`shortcut-triggered` 无人监听，`app_toggle_main_window` 报 "main window not found"——任何方式都唤不回。又因为没接单实例插件，每点一次快捷方式就多起一个进程。
>
> **修复（`app_lifecycle.rs`，设计见 [architecture.md](architecture.md#关闭按钮与后台驻留2026-12-16)）：** ① `main` / `mini-player` 的关闭请求在 Rust 侧拦截为隐藏；② 单实例插件——再次启动 = 唤回已运行的窗口；③ Windows 托盘提供「显示主界面 / 退出」；④ macOS `RunEvent::Reopen` 唤回。**教训：** 只要存在「默认 `visible: false`、靠代码 show」的窗口，就必须同时保证「从隐藏回到可见」的入口覆盖每个平台（Windows 没有 Dock），以及后台驻留时的退出入口。

**风险：后台驻留期间的退出入口。**
- Windows：只有托盘菜单「退出」。Windows 11 默认把新应用的托盘图标收进溢出区（`^`），用户可能一时找不到；再次启动应用能唤回窗口，但无法由此退出
- macOS：Cmd+Q
- Linux：未启用托盘，关闭主窗口后只能靠再次启动 / 全局快捷键唤回，没有退出入口（项目未发布 Linux 包，暂不处理）

**风险：重启与单实例的竞态。** Tauri 的 `app.restart()`（及已移除的 `tauri-plugin-process::relaunch()`）先启动新进程再退出，新实例会被单实例插件判成第二次启动而自行退出。已用交接锁解决（`app_lifecycle::relaunch`）；今后任何「拉起新实例」的代码都必须走这条路径，不能直接 spawn。

**防回归：**
- 新增窗口时确认关闭语义：承载事件监听的窗口（目前是 `main`）绝不能被销毁；需要「关闭」效果的，在 `on_run_event` 里加 `prevent_close` 分支
- 不要把单实例插件挪到其他插件之后注册
- 验证环境限制：Windows 专属代码（`app_lifecycle/tray.rs`）在 macOS 上只能验证 API 签名，行为需在 Windows 实机确认

## 前端样式陷阱

### scoped 样式里的 `:global()` 误用（2026-11-29 修复）
**风险：** `<style scoped>` 中写 `:global(.scx-light) .foo`，本意是「祖先全局、`.foo` 受作用域」。Vue 编译时会用括号内的内容**替换整个选择器**，得到 `.scx-light { … }`——`.foo` 被丢弃，规则落到 `<html>` 上
**影响：** 全项目 13 处浅色覆盖（正在播放层、侧栏、播放条、播放队列、设置 tab、分段控件）自 UI 重构起从未生效：正在播放层在浅色主题下是白字配 `#ececea` 浅底；`:global(.native-mac-bar) .sb-brand` 则落到 `.app-shell` 上，把整个外壳垫高 34px。编译不报错，暗色主题下也看不出异常
**缓解：** 祖先类直接写 `.scx-light .foo`——Vue 只给末位复合选择器加 `data-v`，祖先天然是全局的。新增浅色覆盖沿用此写法（见 frontend.md 主题系统）

### 沉浸层标题被歌词列压扁（2026-11-29 修复）
**风险：** `.np-title` 带 `overflow: hidden`（单行省略号），作为歌词列的 flex 子项其最小高度按规范视为 0；歌词一长、列放不下时会被 `flex-shrink` 压到 18–40px（应为 56px），字形上下被裁
**缓解：** `flex-shrink: 0`，高度压力全部由歌词滚动区吸收。窗口极矮时歌词区会先被压没，标题保持完整

### 当前行歌词放大裁掉首字左侧（2026-11-30 修复）
**风险：** `useLyricsAnimation` 给当前行做 `scale: 1.02`，原点默认在元素中心；歌词行是撑满容器宽度的块，左右各外扩 1% 宽度（1200 宽窗口下约 5.8px），左缘伸出 `.lyrics-display`（`overflow-x: hidden`）被裁，首字左侧被切，且与其它行的左对齐错开
**缓解：** 补间设 `transformOrigin: 'left center'`，只向右生长。给撑满宽度的块级整行加缩放/位移动画时都要留意变换原点

### 原生毛玻璃跟随系统外观而非应用主题（未修复）
**风险：** `lib.rs::apply_main_window_vibrancy` 用 `UnderWindowBackground` 且未指定 `EffectState`，材质明暗跟随**系统**外观；而 `.np` 只铺 55–58% 不透明的着色，沉浸层文字色跟随**应用内**主题设置
**影响：** 两者不一致时（应用深色 + 系统浅色，或反之）着色后的底色变成中灰，文字对比度明显下降（按混色估算，深色应用 + 浅色系统时非活跃歌词约 2.7:1）。两者一致时无影响
**缓解：** 暂未处理。方向：主题切换时经 IPC 让 Rust 侧重设 effects，并按明暗指定 `EffectState`（Active / Inactive 分别对应深色 / 浅色材质，需实测确认）；或提高 `.np` 着色不透明度（代价是桌面透出感变弱）
