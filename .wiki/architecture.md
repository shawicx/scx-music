# 架构设计

## 前端结构

- **框架：** Vue 3.5 Composition API
- **状态管理：** Pinia 3.0 (stores/player.ts, stores/library.ts, stores/settings.ts)
- **UI 库：** shadcn-vue（reka-ui 无头原语 + Tailwind CSS v4；组件源码在 `src/components/ui/`，配置 `components.json`。2026-11-29 由 Vuetify 4.0 迁移）
- **工具库：** VueUse 14.3
- **动画：** GSAP (with Flip, ScrollTo plugins)
- **图表：** ECharts 6 + vue-echarts 8
- **构建：** Vite 6.0
- **国际化：** vue-i18n v11

## Rust 结构

- **音频引擎：** Rodio 0.19 + Symphonia
- **数据库：** SQLite (Rusqlite 0.31, WAL 模式)
- **IPC：** Tauri Commands + Events
- **线程：** 独立进度跟踪线程
- **频谱分析：** rustfft (1024 点 FFT → 对数分箱 64 bins → f32 dB 归一化, 60fps)
- **元数据：** Lofty (音频标签解析 + 内嵌歌词提取)
- **歌词源：** LRCLIB API (网络歌词搜索)

## IPC 通信方式

**前端 -> 后端：** `invoke('command', {args})`（请求-响应）
**后端 -> 前端：** `emit('event', payload)`（事件广播，多消费者）
**后端 -> 前端：** `Channel<T>`（流式点对点，单消费者+高频）

> **2026-06-26 优化：** 频谱分析器从 `emit` 广播改为 `Channel<T>` 点对点。三种原语按场景选型:多窗口消费用 `emit`(如 audio:state_change)、单消费者高频流用 `Channel`(如频谱)、一次性请求用 `invoke`。详见 [ipc.md#通信原语选型](ipc.md#通信原语选型)。

## Plugin 使用

- `tauri-plugin-opener` - URL 打开
- `tauri-plugin-dialog` - 文件对话框
- `tauri-plugin-global-shortcut` - 系统级全局快捷键
- `tauri-plugin-updater` - 自动更新检查/下载（详见 [backend.md](backend.md) 自动更新）；安装后的重启走自带命令 `app_relaunch`（带重启交接，见 [窗口系统](#窗口系统)），`tauri-plugin-process` 已于 2026-12-16 移除
- `tauri-plugin-single-instance` - 单实例：必须**最先**注册；再次启动时通知首实例唤回窗口，第二个实例在插件 setup 阶段立即退出
- `tauri-plugin-autostart` - 开机自启（macOS LaunchAgent / Windows 注册表 / Linux .desktop；状态由 OS 托管，不落库）

## 全局快捷键 (Global Shortcuts)

通过 `tauri-plugin-global-shortcut` 在 OS 层注册系统级快捷键，应用未聚焦时也能触发。

**架构：** Rust 侧（`commands/shortcuts.rs`）维护「组合字符串 → action_id」反查表（`ShortcutRegistry`），OS 触发回调仅做 `app.emit("shortcut-triggered", action_id)`；前端 `useGlobalShortcuts` composable 监听该事件并按 action_id 路由到现有 stores/composables。

**默认行为：** 媒体键 Play/Pause/Next/Previous 默认开，其他 8 个动作默认关。

**存储：** 复用 SQLite `settings` 表，键名 `shortcut.<action-id>` 和 `shortcut.<action-id>.enabled`，懒写入。

**关键约束：** 主窗口必须用 `hide()` 而非 `close()`，否则 webview 销毁后 `shortcut-triggered` 事件无监听者。该约束由 Rust 侧强制执行：`app_lifecycle::on_run_event` 拦截 `main` 的关闭请求改为隐藏（2026-12-16，见下文「关闭按钮与后台驻留」）。

## 数据流

```
用户操作 -> Vue Component -> Pinia Store -> IPC Command -> Rust Handler
Rust Handler -> IPC Event -> Pinia Store -> UI Update
```

## 窗口系统

应用包含 4 个 Tauri 窗口（在 `tauri.conf.json` 中声明），通过 `src/main.ts` 根据 `window.location.hash` 挂载不同根组件：

| Label | Hash | 根组件 | 用途 |
|-------|------|--------|------|
| `main` | (默认) | `App.vue` | 主窗口，CSS Grid 骨架（44px 自绘标题栏 + 侧边栏 + 主区域 + 64px PlayerBar 常驻） |
| `desktop-lyrics` | `#desktop-lyrics` | `DesktopLyricsApp.vue` | 桌面歌词悬浮窗口（透明、置顶、双行） |
| `desktop-lyrics-lock` | — | — | 锁定态辅助窗口（36×36 锁按钮，光标穿透占位） |
| `mini-player` | `#mini-player` | `MiniPlayerApp.vue` | 迷你播放器悬浮窗口，与主窗口互斥切换 |

> **主窗口标题栏（2026-10-22）：** `titleBarStyle: "overlay"`（仅 macOS 生效）——红绿灯悬浮于 webview 内容之上，前端以 `AppTitlebar.vue` 自绘 44px 拖拽栏（`data-tauri-drag-region`，左侧 58px 让位红绿灯）；Windows 保持系统原生标题栏（组件按 UA 不挂载，Grid 首行收起为 0）。

> 各窗口的根组件结构见 [frontend.md#多窗口架构](frontend.md#多窗口架构)；跨窗口状态来源与同步见 [state.md#多窗口状态来源](state.md#多窗口状态来源)。四个窗口各自独立 JS 上下文，composable 模块级状态在窗口内单例；跨窗口通过 `app.emit()` 广播 + 各窗口 `listen()` 接收同步。

> **macOS 透明双保险（2026-08）：** 桌面歌词两窗口（`desktop-lyrics` / `desktop-lyrics-lock`）依赖 `transparent: true`，但部分 macOS 版本/打包场景下 WKWebView 原生层仍绘制不透明背景（tauri#13415）。三层保障：① `tauri.conf.json` 开 `app.macOSPrivateApi: true`；② `Cargo.toml` 的 `tauri` 加 `macos-private-api` feature（macOS-only 依赖 `objc`）；③ `lib.rs` setup 中对两窗口调 `make_nswindow_transparent()`——objc 直接 `[nsWindow setOpaque:NO]` + `[NSColor clearColor]` 背景，绕过 Tauri 抽象层。仅 macOS 编译，其他平台空实现。

### 关闭按钮与后台驻留（2026-12-16）

**规则：** `main` 和 `mini-player` 的关闭请求一律在 Rust 侧拦截（`app_lifecycle::on_run_event` 处理 `RunEvent::WindowEvent { CloseRequested }`），**隐藏而非销毁**：

| 窗口 | 关闭按钮 / Alt+F4 / 任务栏关闭 的效果 |
|---|---|
| `main` | `prevent_close()` + `hide()`，播放、全局快捷键、桌面歌词照常 |
| `mini-player` | `prevent_close()` + 向 mini 窗口 `emit_to("mini-player:close-requested")`，前端 `MiniPlayer.vue` 收到后走 `exit()`（落库 + 切回主窗口）；退出迷你模式的状态机仍只在前端一处 |
| `desktop-lyrics*` | 不拦截（`closable: false`，本就没有关闭入口） |

**为什么不能销毁：** Tauri 只在**所有**窗口销毁后才退出进程。修复前 Windows 上点关闭会真正销毁主窗口，而另外三个 `visible: false` 的窗口仍让进程常驻——界面与任务栏图标全部消失，只剩任务管理器里的后台进程；主窗口 webview 没了，`shortcut-triggered` 无人监听，`app_toggle_main_window` 报 "main window not found"，任何方式都唤不回。

**唤回入口**（都走 `app_lifecycle::reveal`：`unminimize → show → set_focus`，顺序不能换——tao 的 `set_focus` 对最小化 / 不可见窗口是空操作）：
- 再次启动应用 → 单实例插件回调 `reveal_player`（迷你模式唤出 mini，否则唤出主窗口）
- 全局快捷键 `app.toggle-window` → `app_toggle_main_window`
- Windows：托盘图标左键 / 菜单「显示主界面」；菜单「退出」→ `app.exit(0)`，是后台驻留期间唯一的退出入口
- macOS：所有窗口隐藏时点 Dock 图标 → `RunEvent::Reopen`

**Windows 托盘**（`app_lifecycle/tray.rs`，`tauri` 的 `tray-icon` feature）：仅 Windows 创建——macOS 有 Dock 与 Cmd+Q。图标复用窗口图标（`default_window_icon`，即 `icons/32x32.png`）；菜单文案由 Rust 按语言设置生成，`set_setting` 写入 `language` 时调 `refresh_tray_locale` 就地改文案。

**重启交接**（`app_lifecycle::relaunch`，命令 `app_relaunch`）：不能「拉起新进程再退出」——新实例启动时旧进程多半还没退干净，单实例插件会把它当成第二次启动，通知完就自行退出，新旧实例都不剩。做法：旧实例先持有 `app_data_dir/relaunch.lock` 的独占文件锁（`File::try_lock`，随进程退出由 OS 释放），经环境变量 `SCX_MUSIC_RELAUNCH_LOCK` 把路径交给新实例；新实例在 `run()` 最开头 `wait_for_relaunch_handoff()` 等锁释放（上限 10s）再初始化，之后移除该环境变量。

### mini-player 窗口

**用途：** 迷你播放器悬浮窗口，与主窗口互斥切换。

**配置（`tauri.conf.json`）：**
- Label: `mini-player`
- URL: `index.html#mini-player`
- 尺寸：固定 360×120（不可调整）
- 装饰：无边框（`decorations: false`），不透明背景，系统阴影
- 默认置顶（`alwaysOnTop: true`），可通过按钮切换
- `visible: false` 初始隐藏，由 `useMiniPlayer` composable 控制

**互斥切换：** 主窗口 `main` 和迷你窗口 `mini-player` 互斥 — 进入迷你模式时主窗口完全 `hide()`，反之亦然。状态通过 `mini-player.active` settings 持久化，启动时恢复。

**触发入口：**
- PlayerBar 上的迷你模式按钮
- Cmd/Ctrl+Shift+M 快捷键（App.vue onKeyStroke，Shift 修饰避开 macOS Cmd+M 系统最小化加速器）

## 启动数据流

```
App.vue onMounted
  -> useLibraryStore.loadFromDb()
  -> invokeCommand('get_bootstrap_data')   # 单次 IPC 获取全部数据
  -> 返回 { songs, playlists, playlistSongs, settings }
  -> Store 状态初始化
```

## 架构图

```mermaid
graph TB
    UI[Vue Components] --> STORES[Pinia Stores]
    STORES --> IPC[invoke/listen]
    IPC --> CMDS[Rust Commands]
    CMDS --> AUDIO[Audio Engine]
    CMDS --> DB[(SQLite)]
    CMDS --> LYRICS[Lyrics System]
    AUDIO --> EVENTS[Events]
    EVENTS --> STORES
    UTILS[Utils / Composables] --> STORES
    UTILS --> UI
    LYRICS --> LRCLIB[LRCLIB API]
    LYRICS --> DB
```

## 模块职责

| 模块 | 作用 | 关键文件 |
|------|------|----------|
| 播放器 | 音频播放控制 | stores/player.ts, audio/ |
| 音乐库 | 歌曲和播放列表管理 | stores/library.ts, commands/ |
| 设置主题 | 深色/浅色模式 + 主题颜色 | stores/settings.ts |
| 歌词 | LRC 解析 + 同步显示 | composables/useLyrics.ts, commands/lyrics.rs, LyricsDisplay.vue |
| 桌面歌词窗口 | 悬浮透明歌词 | composables/useDesktopLyrics.ts, components/desktop-lyrics/ |
| 迷你播放器窗口 | 悬浮迷你模式（与主窗口互斥） | composables/useMiniPlayer.ts, mini-player/ |
| 曲库分析 | 音乐库统计图表 | AnalysisView.vue, commands/stats.rs |
| 音频可视化 | FFT 频谱渲染 | visualization/, analyzer.rs |
| 启动加载 | 单次批量数据获取 | commands/bootstrap.rs |
| 数据库 | 数据持久化 | db/mod.rs, db/migrations.rs |
| 虚拟滚动 | 大数据性能优化 | utils/virtualScroll.ts |
| 错误处理 | 统一错误处理 | utils/errorHandler.ts |
| 类型系统 | TypeScript 类型定义 | types/index.ts |

## TypeScript 类型系统

项目使用完整的 TypeScript 类型定义：

**核心数据类型：**
- `Song` - 歌曲信息 (id, title, artist, album, duration, durationSecs, quality, filePath, artGradient, genre, fileSize)
- `Playlist` - 播放列表

**播放器类型：**
- `PlaybackMode` - 播放模式 (sequential/repeat_all/repeat_one/shuffle)
- `PlaybackState` - 播放状态

**主题类型：**
- `ThemeColor` - 主题颜色（六色回退）
- `ThemeMode` - 主题模式 (light/dark/system)
- `AccentHsl` - 封面提取主色 `{h, s, l}`（composables/useTheme.ts，对应 Rust `get_cover_accent` 返回）

**视图类型：**
- `ViewMode` - 视图模式
- `DisplayMode` - 显示模式 (songs/albums/artists)
- `SortBy` - 排序字段
- `SortOrder` - 排序顺序

**歌词类型：**
- `LrcLine` - 歌词行 (time + text)

**API 类型：**
- `ApiResponse<T>` - API 响应包装
- `Result<T>` - Result 类型

**音频设备类型：**
- `AudioDeviceInfo` - 音频设备信息
- `AudioDevicesResponse` - 音频设备列表响应

**曲库分析类型：**
- `LibraryStats` - 聚合统计（总量 + 艺术家/专辑排行 + 流派/音质/时长分布）
- `ArtistCount`, `AlbumCount`, `GenreCount`, `QualityCount`, `DurationBucket` - 各分布项

## 性能优化

- **Bootstrap 启动：** `get_bootstrap_data` 单次 IPC 加载全部应用数据
- **虚拟滚动：** VirtualSongTable.vue 处理大量歌曲数据
- **防抖搜索：** useDebounceSearch 300ms 防抖，减少计算频率
- **排序缓存：** useOptimizedSort 缓存排序结果
- **懒加载图片：** useLazyImages IntersectionObserver 按需加载
- **计算属性缓存：** Pinia computed properties 避免重复计算
- **事件监听优化：** 合理管理事件监听器生命周期
- **类型安全：** 完整的 TypeScript 类型系统确保编译时错误检查
- **WAL 模式：** SQLite WAL 模式提升并发读写性能
- **IPC 聚合（2026-06-26）：** 统计页 `stats_dashboard` 单次返回 6 类数据（原 Promise.all 发 6 个命令）；导入流程 `replace_playlist_songs` 单事务原子替换（原 clear+add 两次 IPC）；拖动持久化 `set_window_position` 单次双 key（原两次 set_setting）
- **流式原语（2026-06-26）：** 频谱分析器改用 `Channel<T>` 点对点推送，替代 30Hz 广播给全部 webview；channel 销毁即停推，生命周期自洽
- **N+1 消除（2026-06-26）：** `upsert_songs` 用 `RETURNING id` 单条取回 id，消除原 N 次 SELECT 回查
- **进度推送降频（2026-06-26）：** 进度线程仅 Playing 状态推送，Paused/Stopped 跳过重复值
