# 后端结构

## 错误处理

**文件位置：** `src-tauri/src/error.rs`

**统一错误类型：** `AppError` 枚举
- `FileOperation` - 文件操作错误
- `Database` - 数据库错误
- `AudioParse` - 音频解析错误
- `AudioPlayback` - 音频播放错误
- `DeviceNotFound` - 设备未找到
- `UnsupportedFormat` - 不支持的音频格式
- `InvalidArgument` - 无效参数
- `OperationFailed` - 操作失败

**特性：**
- 使用 `thiserror` crate 自动生成错误信息
- 自动转换常见错误类型 (std::io::Error, rusqlite::Error)
- 统一的 `AppResult<T>` 类型别名
- 自动转换为 String 以便通过 Tauri IPC 传递

### 错误处理（2026-06-21 重构）

所有 `#[tauri::command]` 现在返回 `AppResult<T>` 而非 `Result<T, String>`。
`AppError` 定义在 `src-tauri/src/error.rs`，8 个 variant 通过
`#[serde(tag = "type", content = "message")]` 序列化为
`{"type": "...", "message": "..."}` 传到前端（字段统一为 `String`，
因为 `std::io::Error`/`rusqlite::Error` 不实现 `Serialize`）。

前端 `utils/errorHandler.ts` 通过 `AppInvokeError` 类保留原始 payload，调用方可按
`errorType` 区分错误类别（`InvalidArgument` / `Database` / `FileOperation` 等）。

**`From` 自动转换**（让 `?` 操作符直接工作）：
- `From<std::io::Error>` → `FileOperation`
- `From<rusqlite::Error>` → `Database`
- `From<serde_json::Error>` → `OperationFailed`
- `From<String>` → `OperationFailed`（用于迁移期间残留 `Result<T, String>` 桥接，
  以及 `parse::<Shortcut>()` 等返回非标准错误的调用）

**注意**：`audio/error` 事件仍发送字符串（`app.emit("audio:error", e.to_string())`），
与前端既有监听兼容；命令的 `Err` 分支才走结构化 `AppError` 序列化。

## Commands (IPC 处理)

### 核心模块

**audio/** - 音频播放引擎模块
- `player_set_queue` - 设置播放队列并开始播放 (`commands.rs`)
- `player_pause` / `player_resume` / `player_stop` - 播放控制 (`commands.rs`)
- `player_seek` - 跳转播放位置 (`commands.rs`)
- `player_set_volume` - 设置音量 (`commands.rs`)
- `player_next` / `player_previous` - 切换曲目 (`commands.rs`)
- `player_set_mode` - 设置播放模式 (sequential/repeat_all/repeat_one/shuffle) — 切歌逻辑见 `engine.rs::next_index`：Sequential 到末尾返回 `None`（自然停止）、RepeatAll 取模循环、RepeatOne 保持当前、Shuffle 用 `rand::seq::SliceRandom::choose` 从「非当前 index」随机选（避免连续两次同一首）(`commands.rs`)
- `player_get_state` - 获取当前播放状态（恢复用）(`commands.rs`)
- `player_get_output_devices` - 枚举音频输出设备 (`device.rs`)
- `player_set_output_device` - 切换音频输出设备 (`device.rs`)
- `player_get_current_device` - 获取当前输出设备名 (`device.rs`)
- `analyzer_start` / `analyzer_stop` - 启动/停止音频频谱分析 (`analyzer_cmds.rs`)。**`analyzer_start` 于 2026-06-26 改用 Channel API**：接收 `on_data: Channel<Vec<f32>>` 参数（2026-09-19 起为 f32 归一化幅值），FFT 线程通过 `channel.send()` 点对点推送（不再 `emit('audio:spectrum')` 广播），channel 销毁即自动停推
- `player_list_eq_presets` / `player_get_eq` / `player_set_eq_preset` / `player_set_eq_enabled` - EQ 音效命令（`effects_cmds.rs`，2026-09-21 新增）。切换预设只更新 `AudioStateInner.effects` 共享参数并 bump 版本号，播放中的 `EffectsSource` 在块边界（512 样本）感知后经 1024 样本系数平滑过渡实时生效，不重启 Sink

**commands/songs.rs** - 歌曲数据操作
- `get_all_songs` - 获取所有歌曲
- `upsert_songs` - 批量插入/更新歌曲（返回实际 DB ID）。**2026-06-26 优化：用 `INSERT ... ON CONFLICT ... RETURNING id` 单条 upsert 同时取回 id，消除原 N 次 `SELECT id WHERE file_path=?` 回查（N+1 → N）**。要求 SQLite ≥ 3.35（rusqlite 0.31 bundled 捆绑 3.45，满足）
- 2026-12-02：`album` 列改为 `CASE WHEN excluded.album IN ('', 'Unknown Album') THEN songs.album ELSE excluded.album END`——重新导入时文件标签仍无专辑则**保留库里现有的专辑名**，在线匹配回写的专辑不会被冲掉（`upsert_songs_inner(&Connection)` 纯函数有单测）
- `delete_songs` - 删除歌曲
- `rename_song` - 重命名歌曲（更新元数据标签 + 重命名文件 + 更新数据库）

**commands/playlists.rs** - 播放列表管理
- `get_playlists` - 获取所有播放列表
- `create_playlist` - 创建播放列表
- `rename_playlist` - 重命名播放列表
- `delete_playlist` - 删除播放列表
- `get_playlist_songs` - 获取播放列表中的歌曲
- `add_songs_to_playlist` - 添加歌曲到播放列表
- `remove_song_from_playlist` - 从播放列表移除歌曲
- `clear_playlist` - 清空播放列表（保留列表本身）
- `replace_playlist_songs` - **原子替换歌单全部歌曲（2026-06-26 新增）**：单事务内 DELETE + 批量 INSERT，替代前端 clear_playlist + add_songs_to_playlist 两次 IPC，保证半途崩溃不会留下空歌单

**commands/settings.rs** - 设置管理
- `get_all_settings` - 获取所有设置
- `get_setting` - 获取单个设置
- `set_setting` - 设置单个键值对（白名单精确 key：language/theme/theme_color/theme_mode/visualization_style/visualization_enabled/output_device/eq_preset/eq_enabled + 库视图/启动恢复 key；前缀 key：mini-player./desktop-lyrics./shortcut./lyric.offset.）
- `set_window_position` - **批量写入窗口位置（2026-06-26 新增）**：单事务双 key（keyX/keyY），复用 set_setting 的白名单校验，用于窗口拖动持久化（替代两次 set_setting 串行 IPC）
- `get_system_locale` - 获取系统语言

**commands/bootstrap.rs** - 启动批量加载
- `get_bootstrap_data` - 单次 IPC 返回全部应用数据（songs + playlists + playlist_songs + settings）

**commands/lyrics.rs** - 歌词管理
- `get_lyrics` - 获取歌词（缓存 → 内嵌 → LRCLIB API；`source='none'` 负缓存超过 TTL 视同未命中）
- `refresh_lyrics` - 强制刷新歌词（跳过缓存：LRCLIB 优先、内嵌兜底；前端 `useLyrics.refreshLyrics` 在无歌词态「重新搜索歌词」按钮调用）
- `set_lyric_offset` - 持久化歌词偏移（`UPDATE lyrics SET offset_secs`；前端 `useLyrics.adjustOffset/resetOffset` 调用，步进 0.1s、范围 ±10s）

**commands/cache.rs** - 缓存与冗余数据清理（2026-06-30 新增）
- `get_lyrics_cache_stats` / `get_play_history_stats` - 统计规模（条数/大小/孤儿数/最早时间）
- `clear_lyrics_cache` - 清空全部歌词缓存（含 source='none' 负缓存）
- `clear_orphan_lyrics` - 清理孤儿歌词（song_id 不在 songs 表，删歌曲残留）
- `clear_play_history(before_days)` - 按时间段清理播放历史（None=全部，Some(n)=保留近 n 天）

设计：核心 SQL 提取为 `_inner(&Connection)` 纯函数，命令做薄包装调 `lock_or_recover`，便于内存 SQLite 单元测试。`clear_play_history` 用 SQLite 内置 `datetime('now', '-N days')` 计算阈值避免时区问题；before_days=0 或负数返回 `InvalidArgument`。

**commands/covers.rs** - 专辑封面提取、文件缓存与在线补全（2026-08-27 新增，2026-12-02 接入在线层）
- `get_song_cover(song_id, priority?)` - 获取封面 raw bytes（`tauri::ipc::Response` 直传，前端收 ArrayBuffer；空 body = 无封面）。管线与歌词同构：`{app_cache_dir}/covers/{song_id}.{ext}` 文件缓存 → `{song_id}.none` 负缓存（未过期直接判无）→ Lofty 提取内嵌 picture（`Probe` + `read_properties(false)` 跳过帧扫描）→ **在线查询**（`online_metadata.rs`，iTunes）下载封面写缓存。`priority=true`（当前播放歌曲）走前台节流通道，不排在曲库网格的批量请求后面
- `refresh_song_cover(song_id)` - 手动重新匹配（歌曲右键菜单「在线匹配封面/专辑」）：跳过缓存与负缓存，在线优先、内嵌兜底（与 `refresh_lyrics` 同策略），覆盖现有封面并补专辑名；返回 `{found, album}`
- 负缓存标记内容为写入时间（Unix 秒），`NEGATIVE_CACHE_TTL_SECS = 7 天`后过期重查；**旧版空内容标记视为已过期**，存量 `.none` 下次访问自动走在线。网络错误/熔断不写标记
- 并发：`SONG_LOCKS` 每歌曲一把 `tokio::sync::Mutex`，多窗口同时请求同一首歌只触发一次在线查询，其余等锁后命中缓存
- 专辑回写 `fill_album`：在线命中专辑名且 `songs.album` 仍是占位值（`''` / `Unknown Album`）时 `UPDATE`，成功广播 `song:metadata_updated {songId, album}`；有封面但专辑是占位值的歌，`Local::Hit` 分支会 `spawn` `fill_album_online` 后台只查专辑名（`want_cover=false`，不下载封面），结果写 `{song_id}.album.none` 负缓存
- 在线封面写入后：作废 `ACCENT_CACHE` 主色记忆并广播 `cover:updated`（payload: songId）
- `get_cover_accent(song_id)` - **封面动态取色（2026-10-22 新增）**：走完整封面管线（含在线）拿 bytes → `image` crate（default-features=false，仅 jpeg/png/webp/bmp/gif/tiff）在 `spawn_blocking` 解码 48×48 缩略图 → 36 色相桶 × 3 明度档直方图（饱和度加权，跳过过暗/过亮像素）→ 桶内 RGB 均值转 HSL 返回 `AccentHsl{h,s,l}`；`static OnceLock<Mutex<HashMap>>` 进程内缓存；无封面/解码失败返回 `Ok(None)`（前端回退六色主题）。明暗钳制在前端完成
- 设计：本地层级（`local_cover`：缓存/内嵌/负缓存）与在线编排（`resolve_cover_with`，接收假 `lookup` 闭包与副作用回调）都不依赖 Tauri，可离线单测；`resolve_cover` 是接 DB/AppHandle 的薄包装

设计：核心逻辑为接收 `&Path`/`&Connection` 的纯函数，命令层薄包装 State/AppHandle；测试用手构造的最小 FLAC（fLaC 魔数 + STREAMINFO + PICTURE 块）夹具，无外部资源依赖。

**commands/import_export.rs** - 数据导入导出
- `export_playlist_m3u` - 导出播放列表为 M3U 格式
- `export_playlist_pls` - 导出播放列表为 PLS 格式
- `export_backup` - 导出完整备份（歌曲+歌单+歌词+设置 → JSON）
- `import_backup` - 导入备份（支持 replace/merge 策略）
- `export_settings` - 导出设置为 JSON 文件
- `import_settings` - 从 JSON 文件导入设置

**commands/stats.rs** - 统计分析
- `get_library_stats` - 曲库聚合统计（歌曲/艺术家/专辑总量、存储大小、艺术家排行、专辑排行、流派/音质/时长分布）
- `stats_listening_overview` - 听歌概览（播放次数、时长、流派数、歌手数、独立歌曲数），支持 `range?`（7d/30d/all）或 `start`/`end` 绝对日期范围
- `stats_top_songs` - 最爱歌曲 Top N（按播放次数排序）
- `stats_top_artists` - 最爱歌手 Top N（按播放次数排序）
- `stats_genre_distribution` - 流派播放时长分布
- `stats_trend` - 按天聚合的播放时长趋势
- `stats_heatmap` - 最近 365 天每日播放时长（GitHub 风格热力图数据）
- `stats_hourly_distribution(start, end)` — 指定时间范围内按小时（0-23，本地时区）聚合的听歌时长分布。用于周/月/年报告的时段分布图表。返回 `Vec<HourDuration>`。
- `stats_dashboard` - **统计 Tab 仪表盘聚合（2026-06-26 新增）**：单次 IPC 返回 `StatsDashboard { overview, top_songs, top_artists, genre_distribution, trend, heatmap }`，替代前端 Promise.all 发 6 个命令。一次锁、一次 prepare，消除 6 次往返与重复锁竞争。原 6 个 `stats_*` 命令保留（报告 Tab 仍用 overview + hourly_distribution）

**参数签名变化（所有 `stats_*` 命令）：** `range: String` → `range: Option<String>`，并新增可选 `start`/`end` 参数（绝对日期，格式 `YYYY-MM-DD HH:MM:SS` UTC）。向后兼容：统计 Tab 传 `range`，报告 Tab 传 `start`/`end`。

**commands/shortcuts.rs** - 全局快捷键管理
- `shortcuts_list_defaults` - 返回内置动作清单（11 项，3 默认开 + 8 默认关）+ 默认绑定
- `shortcuts_register` - 注册单个快捷键（`action_id`, `combo`），失败返回错误
- `shortcuts_unregister` - 注销快捷键（`action_id`）
- `shortcuts_is_registered` - 检查组合键是否已被注册（`combo`）— 系统层冲突预检
- `shortcuts_register_all` - 批量注册（`bindings: Vec<(String, String)>`，启动场景）

**commands/window.rs** - 窗口可见性管理
- `app_toggle_main_window` - 切换主窗口可见性（hide ↔ 唤到前台）；仅操作 main 窗口，不影响 mini-player / desktop-lyrics
- `app_relaunch` - 重启应用（更新安装后）：先持有重启交接锁再拉起新实例并退出（见 app_lifecycle.rs）

**commands/autostart.rs** - 开机自启
- `app_get_autostart` - 查询 OS 启动项真实状态（**不读 settings 表**，避免与系统脱节）
- `app_set_autostart` - 开/关开机自启（`tauri-plugin-autostart`，lib.rs 注册时用 `MacosLauncher::LaunchAgent`：macOS LaunchAgent / Windows 注册表 / Linux .desktop）。状态不落库

**commands/songs.rs - rename_song 详解**

**文件位置：** `src-tauri/src/commands/songs.rs`

**参数：**
- `song_id` (String) - 歌曲 ID
- `new_title` (String) - 新标题
- `new_artist` (Option<String>) - 新艺术家（None 则保留原值）
- `new_album` (Option<String>) - 新专辑（None 则保留原值）

**返回：** 更新后的 `Song` 对象

**处理流程（原子性，2026-06-21 重构）：**
1. 从数据库查询当前歌曲（获取 file_path、artist、album），锁内读取后立即释放
2. 验证文件存在且可写
3. 使用 Lofty 写入元数据标签（TrackTitle、TrackArtist、AlbumTitle）—— **解析/写入失败显式报错**（不再静默跳过）
4. 构建新文件名（基于 new_title，通过 `sanitize_filename` 清理非法字符）
5. 文件名冲突解决：若目标文件已存在且非自身，添加 `(2)`, `(3)` ... 后缀（TOCTOU，接受）
6. 重命名磁盘文件（`std::fs::rename`）
7. **事务内更新数据库**（`conn.transaction()` 包裹 UPDATE），保证 DB 更新原子提交
8. **若 DB 更新失败且文件已被重命名，尽力回滚文件名**（`rename(new → old)`，失败仅打日志含两路径）
9. 重新取锁读取并返回更新后的完整 Song 对象

**错误情况：**
- 歌曲未找到（DB 查询失败）
- 文件在磁盘上不存在
- 文件只读（permissions.readonly）
- 元数据读取/写入失败（Lofty 错误，**不再静默跳过**）
- 文件重命名失败（`std::fs::rename` 错误）
- DB 更新失败（事务回滚 + 文件名回滚兜底）

**辅助函数：** `sanitize_filename(name)` — 将 `/ \ : * ? " < > |` 替换为 `_`

**lib.rs** - 文件扫描
- `scan_music_folder` - 扫描音乐文件夹并提取元数据（含 genre、file_size）
  - **递归防护（2026-06-21）：** `MAX_RECURSION_DEPTH=16`（防循环符号链接栈溢出）、
    `MAX_FILES_TOTAL=50_000`（防超大目录卡死）、`symlink_metadata` 跳过符号链接。
    超限静默截断/跳过，不报错（用户可能不知道有循环符号链接）。

**lib.rs** - macOS 桌面歌词窗口透明（双保险，2026-08）

部分 macOS 版本/打包场景下，即使 `tauri.conf.json` 已设 `transparent: true`，WKWebView 原生层仍会绘制不透明背景（tauri#13415）。三层保障：

- `tauri.conf.json`：`app.macOSPrivateApi: true`
- `Cargo.toml`：`tauri` 加 feature `macos-private-api`；`[target.'cfg(target_os = "macos")'.dependencies]` 增加 `objc = "0.2"`
- `lib.rs::make_nswindow_transparent(win)`：setup 阶段对 `desktop-lyrics` / `desktop-lyrics-lock` 两窗口调用，通过 objc 直接 `msg_send![ns_window, setOpaque: NO]` + `setBackgroundColor: clearColor`，绕过 Tauri 抽象层。窗口此时可能未显示，但 NSWindow 对象已随配置创建，可立即设置。仅 macOS 编译，其他平台空实现（保持调用点跨平台，避免 cfg 污染 setup 逻辑）



## 自动更新

**依赖：** `tauri-plugin-updater`（安装后的重启走自带命令 `app_relaunch`；`tauri-plugin-process` 已于 2026-12-16 移除）

**插件注册（lib.rs）：**
- `tauri_plugin_updater::Builder::new().build()` — 更新检查与下载

**重启（2026-12-16 改造）：** 前端 `useAutoUpdate.restart()` 调 `invoke('app_relaunch')` → `app_lifecycle::relaunch`。不再用插件 `relaunch()`——它先启动新进程再退出，新实例会被单实例插件当成第二次启动而自行退出；交接做法见 [app_lifecycle.rs](#app_lifecyclers---应用生命周期)。

**配置（tauri.conf.json）：**
- `bundle.createUpdaterArtifacts: true` — 构建时生成更新签名产物
- `plugins.updater.endpoints` — 更新 JSON 端点（GitHub Releases）
- `plugins.updater.pubkey` — 签名验证公钥

**权限（capabilities/default.json）：**
- `updater:default` — 允许前端调用更新 API

**签名密钥：**
- 私钥：`~/.tauri/scx-music.key`（CI 通过 `TAURI_SIGNING_PRIVATE_KEY` 环境变量注入）
- 公钥：嵌入 `tauri.conf.json`

## Capabilities（权限配置）

**文件位置：** `src-tauri/capabilities/*.json`

Tauri v2 ACL 权限系统，按**发起调用的窗口**（不是目标窗口）检查 capability。每个 capability 文件用 `windows` 数组声明它授权哪些窗口，`permissions` 数组列出允许的命令/权限集。

| 文件 | 授权窗口 | 关键权限 | 说明 |
|------|---------|---------|------|
| `default.json` | `main` | `core:default` + 3 个插件 default + 7 个 window allow-* | 主窗口，权限最全（含 `core:default` 隐含的 `allow-get-all-windows`） |
| `shortcuts.json` | `main` | 3 个 global-shortcut 权限 | 全局快捷键（注册/注销/查询） |
| `desktop-lyrics.json` | `desktop-lyrics` | webview/app/event + 12 个 window allow-*（**含 `allow-get-all-windows`**） | 桌面歌词窗口，需操作 `desktop-lyrics-lock` 锁窗口 |
| `mini-player.json` | `mini-player` | webview/app/event + 13 个 window allow-*（**含 `allow-get-all-windows`**） | 迷你播放器，需操作 `main` 窗口（exit 时 show+focus） |
| `desktop-lyrics-lock.json` | `desktop-lyrics-lock` | 仅 webview/app/event listen/emit | 36×36 锁按钮窗口，只 emit 事件不操作其他窗口（最小权限） |

### 跨窗口操作权限陷阱

**`WebviewWindow.getByLabel(label)` 内部调用 `get_all_windows` 命令**，因此任何用 `getByLabel()` 操作其他窗口的子窗口，其 capability 必须含 `core:window:allow-get-all-windows`（该权限隐含在 `core:default` 中）。

**踩坑记录（2026-06-26）：** `ebf31ff`（2026-06-20）把子窗口的 `core:default` 拆解成精确 allow-* 列表时漏掉 `allow-get-all-windows`，导致：
1. mini-player 的 `exit()` 里 `getByLabel('main')` 抛权限拒绝 → 无法回到主窗口
2. desktop-lyrics 的 `updateLockWindowVisibility()` 里 `getByLabel('desktop-lyrics-lock')` 抛权限拒绝 → 锁定后锁窗口不显示

**修复后**，`mini-player.json` 和 `desktop-lyrics.json` 均补上 `allow-get-all-windows`。

**防回归规则：** 给子窗口加 `WebviewWindow.getByLabel(label)` / `getAll()` 等跨窗口句柄操作时，确认该窗口 capability 含 `allow-get-all-windows`。或改用 Rust 侧 `app.emit_to(label, ...)` + 事件驱动，避免前端跨窗口句柄操作（更安全）。详见 [risks.md#capability-风险](risks.md#capability-风险最小权限设计2026-06-20-收紧)。

## Services

### audio/ - 音频引擎模块

**文件位置：** `src-tauri/src/audio/`

**模块结构：**
- `mod.rs` — 模块入口：Re-exports + `AudioState` 类型别名 + `start_progress_thread()` + `lock_or_recover()` 辅助函数（Mutex 中毒自愈，策略见函数 doc）
- `types.rs` — Serde 类型：`PlaybackMode`、`PlaybackState`、`QueuedSong`、`PlayerStatePayload`、`AudioDeviceInfo`、`AudioDevicesResponse`
- `engine.rs` — `AudioEngine`（Rodio OutputStream/Sink 封装）+ `AudioStateInner`（播放状态与逻辑）
- `commands.rs` — 10 个播放控制命令（player_set_queue、player_pause 等）
- `device.rs` — 设备辅助函数（`try_output_stream_for_device` 等）+ 3 个设备命令
- `effects.rs` — **EQ 音效核心（2026-09-21 新增）**：10 频段 ISO 倍频程 biquad EQ（RBJ Cookbook 纯函数系数：31Hz 低架、16kHz 高架、中间 8 个 peaking Q=1.41）+ 内置预设表（flat/pop/rock/classical/jazz/vocal/bass_boost/electronic）+ `EffectsHandle`（`Arc<Mutex<EqParams>>` + AtomicU64 版本号共享）+ `EffectsSource<S>` Source 包装器（仿 TeeSource：每 512 样本轮询版本、系数 1024 样本线性平滑防爆音、disabled/flat 精确直通零开销、f0 钳制 0.45×奈奎斯特防失稳）。播放链：`Decoder → skip → convert_samples::<f32> → EffectsSource → TeeSource → Sink`（EQ 在频谱采样前，可视化反映实际听感）；`engine.rs::build_play_source` 为 play/seek 两处共用 helper
- `effects_cmds.rs` — 4 个 EQ 命令（player_list_eq_presets / player_get_eq / player_set_eq_preset / player_set_eq_enabled），预设查找失败返回 `InvalidArgument`
- `analyzer_cmds.rs` — `analyzer_start` / `analyzer_stop` 命令
- `tracker.rs` — 播放会话追踪（`PlaySession` struct + `flush_session` 写入数据库）

**核心结构：**
- `AudioStateInner` - 音频状态（队列、模式、音量、进度、分析器、输出设备、播放会话）
- `AudioEngine` - Rodio OutputStream 和 Sink 封装
- `QueuedSong` - 队列中的歌曲数据结构

**被谁调用：** 所有 `player_*` Commands 和 `analyzer_*` Commands

### 音频输出设备处理

**涉及函数：** `find_device_by_name`、`try_output_stream_for_device`、`try_build_hardcoded_stream`

**问题背景：**
macOS CoreAudio 通过 CPAL 暴露设备时存在两个已知问题：
1. **复合设备变体混淆** — 带麦克风的音箱（如 EDIFIER Halo Soundbar）在 `host.devices()` 中会出现两次（输入变体 + 输出变体），`find` 匹配到第一个（输入变体）时，创建输出流必然返回 `StreamTypeNotSupported`
2. **设备配置查询失败** — 部分内置设备（如 Mac mini扬声器）的 `default_output_config()` 和 `supported_output_configs()` 均返回 `BackendSpecificError { description: "Invalid property value" }`，无法获取有效的音频配置

**修复方案 — 三层回退链：**

```
1. find_device_by_name: 优先使用 default_output_device() 句柄匹配名称
   └─ 确保拿到输出变体而非输入变体

2. try_output_stream_for_device: 三级流创建回退
   ├─ 第一级: OutputStream::try_from_device（标准路径，依赖 default_output_config）
   ├─ 第二级: 遍历 supported_output_configs 逐个尝试
   └─ 第三级: try_build_hardcoded_stream（硬编码标准配置）

3. try_build_hardcoded_stream: 绕过 CPAL 配置查询，直接尝试常见配置
   └─ 48kHz/44.1kHz/96kHz × 1ch/2ch × F32/I16 共 7 种组合
```

**调用点：**
- `player_set_output_device` — 验证设备可用性时使用 `try_output_stream_for_device`
- `ensure_engine` — 创建音频引擎时使用 `try_output_stream_for_device`，失败后回退到 `OutputStream::try_default()`

### analyzer.rs - FFT 频谱分析器

**文件位置：** `src-tauri/src/analyzer.rs`

**作用：** 从音频流中提取频谱数据，通过 Tauri Channel 点对点推送到前端

**核心结构：**
- `AnalyzerHandle` - 分析器句柄（SampleBuffer + 运行状态）
- `TeeSource<S>` - Source 包装器，在流经时复制 f32 样本到分析器

**工作流程：**
1. `TeeSource` 在音频播放时，将 f32 样本批量 (1024个) 推入 SampleBuffer，并把真实采样率同步到 handle（AtomicU32）
2. `AnalyzerHandle::start(channel)` 启动后台线程，每 16ms 从 buffer 读取 1024 个样本
3. 应用 Hann 窗函数 → 1024 点 FFT → **对数分箱**（20Hz–16kHz 几何级数划分，按真实采样率计算边界，奈奎斯特钳制）→ 各频段取峰值幅值 → **dB 归一化**（Hann 相干增益 FFT_SIZE/4 为 0dB 参考，-60dB→0.0，0dB→1.0）
4. 得到 64 个 f32（0..1）通过 `channel.send(bins)` 点对点推送到前端

> **2026-06-26 改造：** 从 `app.emit("audio:spectrum", bins)` 广播改为 Channel 点对点推送。`send` 失败（channel 销毁/前端断开）时退出线程并置 running=false,无需前端手动 `analyzer_stop` 配对。原广播方式会向全部 4 个 webview 推 30Hz 事件,但仅可视化渲染器消费。
>
> **2026-09-19 重设计：** FFT_SIZE 256→1024（高频分辨率）、线性分箱→**对数分箱**（人耳对数感知，根治低频满屏高频死寂）、u8 线性缩放→**f32 dB 归一化**（小音量细节不被压平）、30fps→60fps（与 rAF 对齐）。纯函数 `log_bin_edges` / `magnitude_to_normalized` / `spectrum_from_fft` 有单元测试。

**关键参数：**
- FFT_SIZE = 1024, NUM_BINS = 64, F_MIN = 20Hz, F_MAX = 16kHz（奈奎斯特钳制），DB_FLOOR = -60dB，~60fps
- 依赖 `rustfft` crate

### lyrics.rs - 歌词服务

**文件位置：** `src-tauri/src/commands/lyrics.rs`

**作用：** 多源歌词获取与缓存

**获取链：**
1. 查询 SQLite `lyrics` 表缓存（`cached_lyrics`：无行或 `none` 已过期 → 未命中）
2. 使用 Lofty 从音频文件提取内嵌歌词
3. 调用 LRCLIB API：先 `/api/get` 精确匹配，再回退 `/api/search`
4. 结果写入 SQLite 缓存（`upsert_lyrics`：`INSERT … ON CONFLICT(song_id) DO UPDATE`，多窗口并发写同一首歌不撞主键，并保留已有 offset）

**负缓存过期（2026-12-01）：**
- `lyrics.fetched_at`（V7 迁移，Unix 秒）记录写入时间；`NEGATIVE_CACHE_TTL_SECS = 7 天`
- `is_negative_cache_stale()`：仅对 `source='none'` 生效，`fetched_at` 为 NULL（迁移前旧行）或超过 TTL 即过期；正缓存永不过期
- 迁移后**存量 `none` 行自动视为过期**，无需手动清缓存即可在下次播放重查

**LRCLIB 查询策略（2026-12-01 修复）：**
- 两步：`/api/get?artist_name&track_name&duration`（时长 ±2s 容差，单请求）拿到**同步歌词**才直接用；404 / 400 视为未命中、无歌词或仅纯文本时回退 `/api/search?q="<title> <artist>"`（最多 20 条、不分页），搜索也没有再退回 get 的纯文本（`choose_lyrics`）
- 实测依据（27 首被误缓存为无歌词的歌）：get 单独命中 19、search `q` 命中 22、合并 22；get 会返回纯文本甚至空歌词的记录（城府/庐州月/月亮惹的祸），所以不能把 200 当命中。**`album_name` 不传**（带上后命中从 19 降到 10，专辑标签差异大）；**多艺术家保留完整字符串**（`素颜` 用 `许嵩/何曼婷` 精确命中，只取 `许嵩` 404）；search 的 `duration` 参数现行文档已不列、实测被忽略，已去掉
- 404/400 以外的非 2xx、网络错误、解析失败均为 `Err`（429/5xx 时不再追加 search 请求）
- 客户端带 `User-Agent: scx-music/<version> (https://github.com/shawicx/scx-music)`（LRCLIB 要求自报身份，未识别客户端限流更严）
- 响应字段为 **camelCase**（`trackName`/`artistName`/`syncedLyrics`/`plainLyrics`），`LrclibTrack` 用 `#[serde(rename_all = "camelCase")]` + `alias` 兼容旧 snake_case。**故障记录：旧版只认 snake_case，LRCLIB 切换 schema 后每次请求都 `missing field track_name` → 走 Err 不缓存 → 前端 `useLyrics` 静默 catch → 显示「暂无歌词」；库里 `source='lrclib'` 的缓存为 0 条**
- `pick_best()`：先过滤掉无任何歌词字段的结果（instrumental 记录两字段皆 null，不能让它凭时长更接近遮蔽有歌词的结果），再优先 syncedLyrics、其次时长最接近
- 持久化 source 标记 (embedded / lrclib / none)。手动重试入口：播放页无歌词态「重新搜索歌词」→ `refresh_lyrics`（在线没有时回退内嵌，避免把已有内嵌歌词覆盖成 none）→ 广播 `lyrics:refreshed` 让各窗口 `useLyrics` 重读
- 测试：纯函数（解析/选曲/TTL/缓存读写）有单测；`lrclib_live_end_to_end` 为默认忽略的联网冒烟测试（`cargo test lrclib_live -- --ignored`），走真实请求覆盖两步查询，LRCLIB 再改 schema 时可手动发现

**错误区分（2026-06-21 重构）：**
- 模块级 `OnceLock<reqwest::Client>`（10s 超时，避免每次调用重建）
- **`Ok(Some)`** — 命中歌词，缓存 source='lrclib'
- **`Ok(None)`** — LRCLIB 确认无歌词（HTTP 200 空结果 / 全部结果无歌词字段），
  调用方缓存 source='none'，避免重复请求
- **`Err(AppError::OperationFailed)`** — 网络/服务器错误（请求失败、非 2xx、JSON 解析失败），
  调用方**不缓存**，向上传播让用户可重试（修复了旧版 `.ok()?` 吞错导致一次抖动后永久判无歌词）

### online_metadata.rs - 在线元数据（封面 + 专辑名）

**文件位置：** `src-tauri/src/commands/online_metadata.rs`（2026-12-02 新增）

**作用：** 内嵌标签缺封面/专辑时的在线来源，与歌词的「缓存 → 内嵌 → 在线」第三级对应。

**数据源：** iTunes Search API（Apple 官方、免 key）。LRCLIB 响应只有 `albumName`、没有封面字段，不能复用。选型实测（2026-12-01，本机网络 + 28 首缺封面的华语歌）：
- iTunes `country=tw` / `hk`：真实覆盖 26/28（约 0.4s/次，未被限流）；`country=cn` 对中文歌 **0/28**（大陆店搜索返回空），不可用
- 网易云非官方 `api/search/get/web`：前 11 次全中，随后**被反爬限流返回空**，且与「真没有」返回形态一样；未采用
- MusicBrainz + Cover Art Archive：部分命中、大量 503（限速 1 次/秒）、每首 2–3 次请求；未采用
- Deezer：当前网络连接超时

**匹配（`pick_best`）：**
- 难点：港台店返回繁体（`陳奕迅` / `戀人心`），与简体标签逐字比不上。`simplify()` = `fast2s` 繁→简 + 小写 + 只留字母数字；`strip_bracketed()` 去括号段（`孤勇者 (《英雄聯盟》主題曲)` → `孤勇者`）
- 分级（小者优）：`0` 标题含括号完全一致；`1` 去括号一致且候选无版本限定词；`2` 去括号一致但候选带限定词（Live / 副标题 / DJ Version）；`3` 无同名曲目但候选专辑名 = 歌名且艺术家一致（整张专辑 rip 成一个文件，如 37 分钟的《青年晚报》）
- 接受规则：级别 0 直接接受；级别 1 需艺术家一致**或**时长 ±3s 内（艺术家未知时只看时长）；级别 2 必须时长 ±3s 内（艺术家已知还要一致）——否则《十一年》会被 `十一年(DJ Version)` 抢走；级别 3 必须艺术家一致
- 同级排序：艺术家一致 → 专辑名与标签一致（标签有专辑时避免挑到精选集封面，如《后来》选《我等你》而非滚石精选）→ 时长最接近 → 搜索原序
- `split_artists()` 按 `/`、`、`、`,`、`&`、`;`、`feat.`、`ft.`、`x` 拆多艺术家；`Unknown Artist` / 空视为未知
- 写回专辑名 `album_for_user()`：用户标签自身繁→简后不变（简体或无可转换字符）→ 专辑名转简体；繁体标签保留原文。`strip_release_suffix()` 去掉 iTunes 的 ` - Single` / ` - EP` 后缀

**节流与熔断：**
- `ONLINE_MIN_GAP = 3.1s`（Apple 文档建议约 20 次/分钟），`PACER: tokio::sync::Mutex<Option<Instant>>` 全局串行，持锁期间执行整个在线步骤（搜索 + 下载）
- `BACKGROUND_PERMITS: Semaphore(1)`：后台通道（曲库网格批量触发）同时只 1 个在途；前台通道（当前播放歌曲，`priority=true`）不占许可，最多等一个在途步骤
- `HEALTH`：连续失败 3 次熔断 5 分钟，熔断期间直接返回 `Err`（调用方不缓存）

**返回值语义（与 `fetch_lrclib` 一致）：** `Ok(Some)` 命中 / `Ok(None)` 在线确认无（调用方写负缓存）/ `Err` 网络、服务错误或熔断中（调用方不缓存）。封面下载上限 20MB，`image::load_from_memory` 解码校验（HTML 错误页、截断图不入缓存）；`artworkUrl100` 的 `/100x100bb` 段换成 `/600x600bb` 取 600×600（约 100KB）

**测试：** 归一化 / 分级挑选 / URL / 响应解析有单测（fixture 取自 2026-12-01 真实响应，字段全 `Option` + `wrapperType` 过滤，Apple 增删字段不会整体失败）；`itunes_live_end_to_end` 为默认忽略的联网冒烟（`cargo test itunes_live -- --ignored`）

### commands/shortcuts.rs - 全局快捷键

**文件位置：** `src-tauri/src/commands/shortcuts.rs`

**作用：** 通过 `tauri-plugin-global-shortcut` 注册 OS 级全局快捷键，触发时 emit `shortcut-triggered` 事件给前端。

**核心结构：**
- `ShortcutDefault` — 内置动作定义（`action_id`、`description`、`default_combo`、`default_enabled`）
- `ShortcutRegistry` — App state，保存「combo → action_id」映射；线程安全（`Mutex<HashMap<String, String>>`）

**关键函数：**
- `defaults() -> Vec<ShortcutDefault>` — 内置动作清单（11 项，3 默认开 + 8 默认关）
- `shortcut_to_string(&Shortcut) -> String` — 把 Tauri 的 Shortcut 结构序列化为字符串（用于反查；macOS 与 Windows 分别识别 SUPER/CONTROL 作为 CommandOrCtrl）
- `find_combo_by_action` — 私有助手，反向查找当前 action_id 绑定的 combo

**命令（5 个 `#[tauri::command]`）：**
- `shortcuts_list_defaults` / `shortcuts_register` / `shortcuts_unregister` / `shortcuts_is_registered` / `shortcuts_register_all`

### commands/window.rs - 窗口可见性

**文件位置：** `src-tauri/src/commands/window.rs`

**作用：** 提供主窗口可见性切换与应用重启命令。

**命令：**
- `app_toggle_main_window` — 切换主窗口可见性（hide ↔ `app_lifecycle::reveal` 唤到前台）；仅操作 `main` 窗口，不影响 `mini-player` / `desktop-lyrics`
- `app_relaunch`（async）— 重启应用（更新安装后由前端调用）。新实例拉起后本进程随即退出，正常不返回；拉起失败返回 `OperationFailed` 且进程保留。必须 async：同步命令跑在主线程，而重启要等事件循环退出

### app_lifecycle.rs - 应用生命周期

**文件位置：** `src-tauri/src/app_lifecycle/mod.rs`（Windows 托盘在 `app_lifecycle/tray.rs`，仅 Windows 编译）

**作用：** 窗口关闭拦截、唤回窗口、单实例回调、重启交接、Windows 托盘。设计背景见 [architecture.md#关闭按钮与后台驻留](architecture.md#关闭按钮与后台驻留2026-12-16)。

**公开函数：**
- `wait_for_relaunch_handoff()` — `run()` 的第一行。环境变量 `SCX_MUSIC_RELAUNCH_LOCK` 存在时，轮询等该文件的独占锁可获取（持有者 = 上一实例，已退出），上限 10s；随后移除环境变量。必须早于 Builder：单实例插件一初始化，发现「已有实例」就会让本进程退出
- `on_run_event(app, event)` — `App::run` 回调。`CloseRequested`：`main` → `prevent_close` + `hide`；`mini-player` → `prevent_close` + `emit_to("mini-player:close-requested")`。macOS `RunEvent::Reopen { has_visible_windows: false }` → `reveal_player`
- `reveal(window)` — `unminimize → show → set_focus`
- `reveal_player(app)` — mini 可见则唤出 mini，否则唤出 main
- `relaunch(app)` — 持交接锁 → `Command::new(current_binary).env(锁路径)` 拉起新实例 → `app.exit(0)`；另起看门狗线程 3s 后强退兜底
- `setup_tray(app)` / `refresh_tray_locale(app)` — 仅 Windows 有实现，其他平台空实现（保持调用点跨平台）；`commands::settings::set_setting` 写入 `language` 时调用后者

**注意事项：**
- 单实例插件必须最先 `.plugin()` 注册：第二个实例在插件 setup 阶段 `process::exit(0)`，后面的插件 / 窗口 / setup 都不会执行
- 文件锁语义靠 OS：`File::try_lock` 在持有进程退出时自动释放，是「上一实例已退出」的唯一判据；`RELAUNCH_LOCK` 放进 static 就是为了持有到进程结束
- `set_setting` 里先 `drop(conn)` 再刷新托盘：刷新会重新读库，同线程二次加 `Db` 锁会死锁
- macOS 上做不了 Windows 目标的整链 `cargo check`（`ring` 等 crate 的 build script 需要 MSVC 头文件）；`tray.rs` 的 API 跨平台同一套签名，可临时放宽 cfg 到 macOS 编译验证

### bootstrap.rs - 启动数据聚合

**文件位置：** `src-tauri/src/commands/bootstrap.rs`

**作用：** 单次数据库查询返回全部应用初始化数据

**返回 `BootstrapData`：**
- `songs` - 全部歌曲
- `playlists` - 全部播放列表
- `playlist_songs` - HashMap<playlist_id, Vec<song_id>>
- `settings` - HashMap<key, value>

### db/mod.rs - 数据库管理

**文件位置：** `src-tauri/src/db/mod.rs`

**作用：** SQLite 数据库连接和初始化

**被谁调用：** lib.rs 在应用启动时初始化

### db/migrations.rs - 数据库初始化

**Schema 结构：**
- `INIT_SCHEMA` — 核心表（songs、playlists、playlist_songs、settings、lyrics）
- `V6_PLAY_HISTORY` — 播放历史表（play_history）+ songs 缓存字段（play_count、total_play_duration）
- `V7_LYRICS_FETCHED_AT` — `lyrics.fetched_at`（Unix 秒，可空），负缓存过期判断用；`column_exists()` 先查 `PRAGMA table_info` 再 `ALTER TABLE ADD COLUMN`，重复启动幂等

**play_history 表：** id (自增主键), song_id (FK), played_at (时间戳), duration_secs (播放时长)
**songs 缓存字段：** play_count (播放次数), total_play_duration (累计播放时长)
**lyrics.fetched_at：** 缓存写入时间，仅 `source='none'` 行据此判断是否过期（TTL 7 天）；存量行为 NULL = 已过期

### db/models.rs - 数据模型

**Rust 结构体：**
- `Song` - id, title, artist, album, duration, duration_secs, quality, file_path, art_gradient, genre, file_size
- `Playlist` - id, name, sort_order
- `PlaylistSong` - playlist_id, song_id, sort_order
- `Lyric` - song_id, raw_lrc, source, offset_secs, fetched_at（**2026-06-26 补全**：原 model 遗漏 `offset_secs` 字段,与 lyrics 表列不对应,导致备份/恢复丢失歌词偏移。现加 `#[serde(default)]` 确保旧备份文件兼容。**2026-12-01 补全 `fetched_at`**：同样 `#[serde(default)]`，旧备份无此字段 → None → 恢复出的 `none` 行视为已过期，下次播放重查）
- `ListeningOverview` - 总播放次数、总播放时长、流派数、歌手数、**独立歌曲数（unique_song_count）**
- `HourDuration` - 小时（0-23）+ 累计播放时长（用于时段分布图）

### build_time_filter

`stats.rs` 中的私有函数，支持两种时间过滤模式：

- `range: Option<"7d" | "30d" | "all">` — 滚动窗口（统计 Tab 使用）
- `start/end: Option<String>` — 绝对日期范围（报告 Tab 使用，格式 `YYYY-MM-DD HH:MM:SS` UTC）

当 `start` + `end` 同时提供时优先使用绝对日期，否则回退到滚动窗口。所有 `stats_*` 命令的 `range` 参数为 `Option<String>` 以兼容此函数签名。

### 时区约定

`play_history.played_at` 使用 SQLite `datetime('now')` 默认值，存储为 **UTC 时间**。

- **过滤**：前端将本地时间转为 UTC 字符串后传入 `start`/`end`，SQL 直接比较原始列（索引友好）
- **小时聚合**：`strftime('%H', played_at, 'localtime')` 将 UTC 转为本地时间后提取小时

## Async Task

**audio/mod.rs** 中的进度跟踪线程
- 独立线程每 500ms 推送播放进度（**2026-06-26 优化：仅 Playing 状态推送，Paused/Stopped 跳过，避免重复推相同进度值**）
- 检测曲目播放完毕并自动播放下一曲
- 每 30 秒自动 flush 播放会话到数据库（防崩溃丢数据）
- 使用 `Arc<AtomicBool>` 控制线程生命周期

**播放会话追踪（tracker.rs）：**
- `PlaySession` 追踪当前歌曲的播放时长（支持暂停/恢复累积）
- 播放/暂停/恢复/切歌时更新会话状态
- 切歌或停止时将累计时长 >= 5s 的会话写入 play_history 表
- 事务内同时更新 songs.play_count 和 songs.total_play_duration 缓存字段

## 多线程

**进度跟踪线程** - audio/mod.rs
```rust
pub fn start_progress_thread(state: AudioState, app: AppHandle) {
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(500));
            // 推送进度事件
            // 检测曲目结束并自动下一曲
        }
    });
}
```

**线程安全：**
- 使用 `Arc<Mutex<T>>` 保护共享状态
- 使用 `AtomicBool` 进行线程间通信
- 及时释放锁避免死锁

## 文件系统

**调用位置：**
- `lib.rs::scan_music_folder()` - 扫描音乐文件夹
- `audio/engine.rs` - Rodio 读取音频文件
- `lyrics.rs` - Lofty 读取音频文件内嵌歌词
- `covers.rs` - Lofty 读取音频文件内嵌封面（`read_properties(false)` 只读元数据区）

**支持格式：** MP3, FLAC, WAV, AAC, OGG, M4A, Opus, WMA

## Shell 调用

无直接 shell 调用，所有操作通过 Rust API 完成。
