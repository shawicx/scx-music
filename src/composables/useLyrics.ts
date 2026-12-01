import { ref, watch, onUnmounted, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { Song } from '../types'
import { invokeCommand } from '../utils/errorHandler'
import { parseLrc, type LrcLine } from '../utils/lyrics'

export type { LrcLine }

interface LyricsResult {
  rawLrc: string | null
  source: string
  offsetSecs: number
}

/** 歌词刷新完成后广播的事件（payload: { songId }）：
 * useLyrics 在主窗口和桌面歌词窗口各有一个实例，收到后各自重读缓存（命中缓存，无网络）。 */
export const LYRICS_REFRESHED_EVENT = 'lyrics:refreshed'

const OFFSET_MIN = -10.0
const OFFSET_MAX = 10.0

export function useLyrics(currentSong: Ref<Song | null>) {
  const lines = ref<LrcLine[]>([])
  const currentLineIndex = ref(-1)
  const isLoading = ref(false)
  const isRefreshing = ref(false)
  const rawLrc = ref<string | null>(null)
  const source = ref('')
  const offsetSecs = ref(0)
  let _unlisteners: UnlistenFn[] = []
  let _listenPromise: Promise<void> | null = null

  async function fetchLyrics(song: Song) {
    isLoading.value = true
    try {
      const invokeP = invoke<LyricsResult | null>('get_lyrics', {
        songId: song.id,
        filePath: song.filePath,
        title: song.title,
        artist: song.artist,
        durationSecs: song.durationSecs,
      })
      // 兜底超时：LRCLIB 网络挂住时 8s 后先放行 UI（显示暂无歌词），
      // 真实结果晚到时若仍是同一首歌则补填歌词
      const timeoutP = new Promise<null>((resolve) => setTimeout(() => resolve(null), 8000))
      void invokeP.then((late) => {
        if (late?.rawLrc && currentSong.value?.id === song.id && !isLoading.value) {
          lines.value = parseLrc(late.rawLrc)
        }
      })
      const result = await Promise.race([invokeP, timeoutP])
      // 快速切歌时上一首的响应可能晚到，只接受仍是当前歌曲的结果
      if (currentSong.value?.id !== song.id) return
      if (result && result.rawLrc) {
        rawLrc.value = result.rawLrc
        source.value = result.source
        offsetSecs.value = result.offsetSecs
        lines.value = parseLrc(result.rawLrc)
      } else {
        rawLrc.value = null
        source.value = ''
        offsetSecs.value = result?.offsetSecs ?? 0
        lines.value = []
      }
    } catch {
      if (currentSong.value?.id !== song.id) return
      rawLrc.value = null
      lines.value = []
      offsetSecs.value = 0
    } finally {
      if (currentSong.value?.id === song.id) {
        isLoading.value = false
        currentLineIndex.value = -1
      }
    }
  }

  /** 跳过缓存重新解析当前歌曲歌词。返回是否拿到了歌词；请求失败抛错由调用方提示。 */
  async function refreshLyrics(): Promise<boolean> {
    const song = currentSong.value
    if (!song || isRefreshing.value) return false
    isRefreshing.value = true
    try {
      const result = await invokeCommand<LyricsResult | null>('refresh_lyrics', {
        songId: song.id,
        filePath: song.filePath,
        title: song.title,
        artist: song.artist,
        durationSecs: song.durationSecs,
      })
      // 后端已覆盖缓存，广播让各窗口实例重读
      await emit(LYRICS_REFRESHED_EVENT, { songId: song.id })
      return !!result?.rawLrc
    } finally {
      isRefreshing.value = false
    }
  }

  function computeCurrentLine(progressSecs: number) {
    if (lines.value.length === 0) return
    const adjusted = progressSecs + offsetSecs.value
    let idx = -1
    for (let i = 0; i < lines.value.length; i++) {
      if (lines.value[i].time <= adjusted) {
        idx = i
      } else {
        break
      }
    }
    currentLineIndex.value = idx
  }

  async function adjustOffset(delta: number) {
    const next = Math.round((offsetSecs.value + delta) * 10) / 10
    if (next < OFFSET_MIN || next > OFFSET_MAX) return
    offsetSecs.value = next
    const song = currentSong.value
    if (song) {
      try {
        await invoke('set_lyric_offset', { songId: song.id, offsetSecs: next })
      } catch {
        // silently fail — offset still works in memory
      }
    }
  }

  async function resetOffset() {
    offsetSecs.value = 0
    const song = currentSong.value
    if (song) {
      try {
        await invoke('set_lyric_offset', { songId: song.id, offsetSecs: 0 })
      } catch {
        // silently fail
      }
    }
  }

  function getSeekTime(lineTime: number): number {
    return lineTime - offsetSecs.value
  }

  function setupListeners() {
    if (_listenPromise) return // 已在注册中
    // 各监听独立注册：任一失败不影响其余，unlisten 逐个回收
    const register = (name: string, p: Promise<UnlistenFn>) =>
      p.then(
        (un) => {
          _unlisteners.push(un)
        },
        (e) => {
          console.error(`[useLyrics] listen ${name} failed:`, e)
        },
      )
    _listenPromise = Promise.all([
      register(
        'audio:progress',
        listen<{ current: number; duration: number }>('audio:progress', (e) => {
          computeCurrentLine(e.payload.current)
        }),
      ),
      register(
        LYRICS_REFRESHED_EVENT,
        listen<{ songId: string }>(LYRICS_REFRESHED_EVENT, (e) => {
          const song = currentSong.value
          if (song && song.id === e.payload.songId) void fetchLyrics(song)
        }),
      ),
    ]).then(() => {})
  }

  watch(currentSong, async (song, oldSong) => {
    if (song && song.id !== oldSong?.id) {
      await fetchLyrics(song)
    } else if (!song) {
      lines.value = []
      rawLrc.value = null
      currentLineIndex.value = -1
      offsetSecs.value = 0
      // 在途请求的 finally 会因 currentSong 已清空而跳过收尾，这里兜底
      isLoading.value = false
    }
  }, { immediate: true })

  setupListeners()

  onUnmounted(async () => {
    // 等待 listen promise 完成后再 unlisten，避免 cleanup 早于 listen 完成导致泄漏
    if (_listenPromise) {
      await _listenPromise.catch(() => {})
    }
    _unlisteners.forEach((un) => un())
    _unlisteners = []
    _listenPromise = null
  })

  return {
    lines,
    currentLineIndex,
    isLoading,
    isRefreshing,
    rawLrc,
    source,
    offsetSecs,
    refreshLyrics,
    adjustOffset,
    resetOffset,
    getSeekTime,
  }
}
