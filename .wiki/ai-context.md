# AI 快速上下文

## 核心架构

Tauri v2 桌面应用：Vue 3 前端 + Rust 后端

**通信：** IPC (invoke + emit + Channel) — 三种原语按场景选型,详见 [ipc.md](ipc.md)
**数据：** SQLite 数据库 (WAL 模式)
**音频：** Rodio 引擎
**状态管理：** Pinia 3.0
**国际化：** vue-i18n v11

## 关键文件

### 前端
```
src/stores/player.ts             # 播放器状态和控制 (usePlayerStore)
src/stores/library.ts            # 音乐库数据管理 (useLibraryStore)
src/stores/settings.ts           # 设置和主题管理 (useSettingsStore)
src/composables/useLyrics.ts     # 歌词获取 + LRC 解析 + 同步
src/composables/useToast.ts      # Toast 通知
src/composables/useI18n.ts       # 国际化
src/composables/usePlaybackMode.ts # 播放模式
src/composables/useDebounceSearch.ts # 搜索防抖
src/composables/useOptimizedSort.ts  # 排序缓存
src/composables/useLazyImages.ts # 图片懒加载
src/components/PlayerBar.vue     # 播放控制 UI
src/components/LibraryView.vue   # 音乐库视图
src/components/LyricsDisplay.vue # 歌词显示
src/components/NowPlayingOverlay.vue # 正在播放覆盖层
src/visualization/               # (已删除) 前端频谱展示 2026-09-19 移除，后端保留待重设计
src/utils/virtualScroll.ts       # 虚拟滚动工具
src/utils/errorHandler.ts        # 统一错误处理
src/stores/stats.ts              # 听歌统计 (useStatsStore，薄封装 useListeningStats)
src/composables/useListeningStats.ts # 统计 Tab 仪表盘聚合 (stats_dashboard 单次 IPC)
src/composables/useSleepTimer.ts # 睡眠定时器（X 分钟后停止播放，末 30s 音量渐弱）
src/composables/useCache.ts      # 缓存清理（歌词缓存/播放历史统计与清理）
src/composables/useStartupOptions.ts # 开机自启 + 启动恢复播放
```

### 后端
```
src-tauri/src/lib.rs              # Tauri 主入口 (命令注册)
src-tauri/src/audio/             # 音频引擎模块 (engine.rs 核心、commands.rs 播放、device.rs 设备、tracker.rs 统计)
src-tauri/src/analyzer.rs         # FFT 频谱分析器
src-tauri/src/error.rs            # 统一 AppError 枚举
src-tauri/src/commands/bootstrap.rs  # 启动批量加载
src-tauri/src/commands/lyrics.rs  # 歌词获取 (缓存→内嵌→LRCLIB)
src-tauri/src/commands/online_metadata.rs  # 在线封面/专辑（iTunes Search，繁简归一化匹配、限速熔断）
src-tauri/src/commands/covers.rs   # 封面管线（文件缓存→内嵌→在线；专辑回写 songs.album）
src-tauri/src/commands/songs.rs   # 歌曲数据操作
src-tauri/src/commands/playlists.rs  # 播放列表操作
src-tauri/src/commands/settings.rs   # 设置管理
src-tauri/src/commands/cache.rs      # 缓存清理（歌词缓存/播放历史统计与清理）
src-tauri/src/commands/autostart.rs  # 开机自启（读/写 OS 启动项，不落库）
src-tauri/src/db/mod.rs           # 数据库管理
src-tauri/src/db/migrations.rs    # 数据库迁移 (INIT_SCHEMA + V6_PLAY_HISTORY)
src-tauri/src/db/models.rs        # 数据模型 (Song, Playlist)
```

## 调用链

### 应用启动
```
App.vue onMounted
-> useLibraryStore.loadFromDb()
-> invokeCommand('get_bootstrap_data')
-> 单次 IPC 获取 { songs, playlists, playlistSongs, settings }
-> Store 初始化
```

### 播放歌曲
```
UI -> usePlayerStore.playFromQueue()
-> invokeCommand('player_set_queue')
-> audio/commands.rs::player_set_queue()
-> audio/engine.rs::play_file_at_index()
-> emit('audio:state_change')
-> usePlayerStore 监听器
-> UI 更新
```

### 导入歌曲
```
UI -> useLibraryStore.importToPlaylist()
-> invokeCommand('scan_music_folder')
-> lib.rs::scan_music_folder()
-> invokeCommand('upsert_songs')
   └─ RETURNING id（2026-06-26）：单条 upsert 同时取回 id
-> invokeCommand('replace_playlist_songs')
   └─ 单事务 DELETE+INSERT（2026-06-26，替代原 clear+add 两次 IPC）
-> useLibraryStore 状态更新
```

### 获取歌词
```
歌曲切换 -> useLyrics.fetchLyrics(song)
-> invoke('get_lyrics', {songId, filePath, title, artist, durationSecs})
-> lyrics.rs: SQLite 缓存（none 负缓存 7 天过期）→ Lofty 内嵌 → LRCLIB（/api/get 精确匹配 → /api/search 兜底）
-> 前端 LRC 解析 -> LyricsDisplay 同步显示
无歌词态「重新搜索歌词」-> refresh_lyrics -> emit('lyrics:refreshed') -> 各窗口 useLyrics 重读缓存
```

### 获取封面 / 补专辑（2026-12-02）
```
CoverArt 挂载 -> getCoverUrl(songId, priority) -> invoke('get_song_cover', {songId, priority})
-> covers.rs: 文件缓存 → .none 负缓存（7 天 TTL，旧版空标记视为过期）→ Lofty 内嵌 → 在线 iTunes（限速 3.1s/次、熔断）
   命中：写缓存 + emit('cover:updated')；专辑名仅补占位值 Unknown Album → emit('song:metadata_updated')
   确认无：写 .none（带时间戳）；网络错误：不缓存
-> useCoverArt 收 cover:updated 作废 blob URL 重取；useLibrary 收 song:metadata_updated 更新曲库与队列
歌曲右键「在线匹配封面/专辑」-> refresh_song_cover（在线优先、内嵌兜底）
```

## 模块职责

| 模块 | 职责 | 关键点 |
|------|------|--------|
| usePlayerStore | 播放器状态 | 进度跟踪 (500ms)、队列管理、事件监听、状态恢复 |
| useLibraryStore | 音乐库 | Bootstrap 加载、搜索/筛选/排序、播放列表 CRUD |
| useSettingsStore | 设置主题 | CSS 设计令牌（useTheme 写 `<html>` 标记类与 `--accent` 变量组）、系统检测、数据库持久化 |
| useLyrics | 歌词 | LRC 解析、多源获取、实时同步 |
| audio/ | 音频引擎 | Rodio 封装、线程安全、设备切换 |
| analyzer.rs | 频谱分析（后端保留，前端展示 2026-09-19 移除待重设计） | 1024 点 FFT→对数分箱 64 bins→f32 dB 归一化、60fps 推送。Channel<T> 点对点，channel 销毁即停推 |
| bootstrap.rs | 启动加载 | 单次 IPC 全量数据 |
| lyrics.rs | 歌词后端 | 缓存→内嵌→LRCLIB 三级获取 |
| covers.rs + online_metadata.rs | 封面后端 | 文件缓存→内嵌→iTunes 三级；港台店繁体结果经 fast2s 转简体后匹配/回写专辑名 |
| db/ | 数据库 | SQLite WAL、迁移管理 (INIT_SCHEMA + V6) |
| useSleepTimer | 睡眠定时器 | 倒计时到点调 `player_stop` 完全停止，末 30s 音量线性渐弱；**不持久化**（2026-07-01） |
| cache.rs | 缓存清理 | 歌词缓存/孤儿歌词/播放历史的统计与清理命令（2026-06-30） |
| autostart.rs + useStartupOptions | 启动选项 | 开机自启写 OS 启动项（不落库）；启动恢复上次播放（`last_position` 等 settings key，2026-06-29） |

## 注意事项

### 前端
- 所有 IPC 调用通过 Pinia Stores，组件不直接调用
- 使用 Composition API + Pinia 状态管理
- TypeScript 严格模式
- 虚拟滚动处理大数据列表
- 防抖搜索 + 排序缓存优化性能

### 后端
- 所有 Command 返回 `AppResult<T>`（统一 `AppError` 枚举，非 `Result<T, String>`）
- 使用 `?` 传播错误（`From` 自动转换常见错误类型）
- 线程安全：Arc<Mutex<T>>
- 进度线程独立运行，需要正确管理生命周期
- SQLite WAL 模式 + 外键约束
- 桌面歌词窗口 macOS 透明双保险（2026-08）：`tauri.conf.json` `macOSPrivateApi: true` + Cargo `tauri` feature `macos-private-api` + `lib.rs::make_nswindow_transparent`（objc 直接调 `NSWindow setOpaque:NO`），防打包后 WKWebView 原生层不透明（tauri#13415）

### 风险点
- 音频设备切换需要重建引擎
- 大型音乐库扫描性能
- 数据库迁移要谨慎
- 文件路径变化需要更新数据库
- LRCLIB API 不可用时的降级处理
- iTunes Search API 限流/改 schema（在线封面）：限速 + 熔断 + 负缓存；`country=cn` 对中文歌返回空，必须用 `tw`
- CSP 仅打包版强制执行（dev 由 Vite 提供页面、无 CSP 头）：`img-src` 需放行封面的 `blob:`，`connect-src` 需放行 IPC 的 `ipc: http://ipc.localhost`，否则封面全部空白 / 无封面的歌不显示占位图标（2026-12-13 修复 v0.0.9，详见 risks.md「CSP 风险」）
- Pinia Store 事件监听器生命周期管理

### 开发规范
- 前端组件：PascalCase
- 前端函数：camelCase
- Store 命名：useXxxStore
- Composable 命名：useXxx
- 后端结构体：PascalCase
- 后端函数：snake_case
- Command 命名：snake_case

## CI / 发布

- GitHub Actions: `.github/workflows/build.yml`
- 触发: 推送 `v*` tag
- 发布流程: changelog job 先建 **draft release** → 三个平台构建 job 用 `releaseId` 直传产物到同一 release（tauri-action 合并多平台 latest.json）→ publish job 全部成功后 draft 转正式
- ⚠️ 各平台 job 禁止改回按 `tagName` 自建 release：并发建 release 会把 latest.json 覆盖成单平台条目，arm 机器更新器会装到 x86_64 包（应用被识别为 Intel）
- Changelog: `git-cliff` 从 Conventional Commits 自动生成，经 persist_notes（heredoc 多行 output）传入 releaseBody
- 配置: `cliff.toml`（过滤 feat/fix/perf/refactor，中文分组）

## 快速开始

```bash
# 开发
pnpm app:dev

# 构建
pnpm app:build

# 前端测试（vitest）
pnpm test              # 单次运行
pnpm test:watch        # watch 模式
pnpm test:coverage     # 生成 coverage 报告（coverage/）

# Rust 后端测试
cd src-tauri && cargo test
```

## 测试约定

- **前端**：测试文件与源码同目录，命名 `*.test.ts`（如 `src/utils/format.test.ts`）。配置在 `vitest.config.ts`（与 `vite.config.ts` 分离，避免影响 dev server）。首批覆盖 `src/utils/**` 与 `src/composables/usePlayQueue.ts`。
- **Rust**：测试内联在源文件的 `#[cfg(test)] mod tests`（如 `audio/engine.rs`、`commands/stats.rs`）。
- **CI**：`build.yml` 在 `pnpm install` 后、打包前自动跑 `pnpm test` 与 `cargo test`。
