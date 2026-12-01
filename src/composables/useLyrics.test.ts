import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'

// mock invoke（get_lyrics / set_lyric_offset）与 invokeCommand（refresh_lyrics）
const invokeMock = vi.fn<(cmd: string, args?: Record<string, unknown>) => Promise<unknown>>()
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (cmd: string, args?: Record<string, unknown>) => invokeMock(cmd, args),
}))

const invokeCommandMock = vi.fn<(cmd: string, args?: Record<string, unknown>) => Promise<unknown>>()
vi.mock('../utils/errorHandler', () => ({
  invokeCommand: (cmd: string, args?: Record<string, unknown>) => invokeCommandMock(cmd, args),
}))

// mock 事件：listen 记录各事件处理器以便测试中触发；emit / unlisten 记录调用
type Handler = (e: { payload: unknown }) => void
const handlers = new Map<string, Handler>()
const listenMock = vi.fn((name: string, handler: Handler) => {
  handlers.set(name, handler)
  return Promise.resolve(unlistenMock)
})
const emitMock = vi.fn((..._args: unknown[]) => Promise.resolve())
const unlistenMock = vi.fn()
vi.mock('@tauri-apps/api/event', () => ({
  listen: (name: string, handler: Handler) => listenMock(name, handler),
  emit: (...args: unknown[]) => emitMock(...args),
}))

import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { defineComponent, ref } from 'vue'
import { useLyrics, LYRICS_REFRESHED_EVENT } from './useLyrics'
import type { Song } from '../types'

function song(id: string): Song {
  return {
    id,
    title: `title-${id}`,
    artist: 'artist',
    album: 'album',
    duration: '3:20',
    durationSecs: 200,
    quality: '',
    filePath: `/music/${id}.flac`,
    artGradient: '',
    genre: '',
    fileSize: 0,
  }
}

const lrc = (text: string) => ({ rawLrc: `[00:01.00]${text}`, source: 'lrclib', offsetSecs: 0 })
const SONG_ARGS = { filePath: '/music/a.flac', title: 'title-a', artist: 'artist', durationSecs: 200 }

let wrapper: VueWrapper | null = null

/** 在最小组件里挂载 useLyrics（需要组件实例承载 onUnmounted），返回 api 与可控的 currentSong。 */
function setup(initial: Song | null) {
  const currentSong = ref<Song | null>(initial)
  let api!: ReturnType<typeof useLyrics>
  wrapper = mount(
    defineComponent({
      setup() {
        api = useLyrics(currentSong)
        return () => null
      },
    }),
  )
  return { api, currentSong }
}

beforeEach(() => {
  invokeMock.mockReset()
  invokeMock.mockResolvedValue(lrc('hello'))
  invokeCommandMock.mockReset()
  invokeCommandMock.mockResolvedValue(null)
  handlers.clear()
  listenMock.mockClear()
  emitMock.mockClear()
  unlistenMock.mockReset()
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = null
})

describe('useLyrics', () => {
  it('切歌时按歌曲字段调用 get_lyrics 并解析 LRC', async () => {
    const { api } = setup(song('a'))
    await flushPromises()

    expect(invokeMock).toHaveBeenCalledWith('get_lyrics', { songId: 'a', ...SONG_ARGS })
    expect(api.lines.value).toEqual([{ time: 1, text: 'hello' }])
    expect(api.source.value).toBe('lrclib')
    expect(api.isLoading.value).toBe(false)
  })

  describe('refreshLyrics', () => {
    it('跳过缓存调用 refresh_lyrics，广播 lyrics:refreshed，有歌词返回 true', async () => {
      invokeCommandMock.mockResolvedValue(lrc('fresh'))
      const { api } = setup(song('a'))
      await flushPromises()

      await expect(api.refreshLyrics()).resolves.toBe(true)
      expect(invokeCommandMock).toHaveBeenCalledWith('refresh_lyrics', { songId: 'a', ...SONG_ARGS })
      expect(emitMock).toHaveBeenCalledWith(LYRICS_REFRESHED_EVENT, { songId: 'a' })
      expect(api.isRefreshing.value).toBe(false)
    })

    it('仍未找到时返回 false，但同样广播让各窗口重读', async () => {
      const { api } = setup(song('a'))
      await flushPromises()

      await expect(api.refreshLyrics()).resolves.toBe(false)
      expect(emitMock).toHaveBeenCalledWith(LYRICS_REFRESHED_EVENT, { songId: 'a' })
    })

    it('请求失败时向上抛错、不广播，并复位 isRefreshing', async () => {
      invokeCommandMock.mockRejectedValue(new Error('LRCLIB HTTP 500'))
      const { api } = setup(song('a'))
      await flushPromises()

      await expect(api.refreshLyrics()).rejects.toThrow('LRCLIB HTTP 500')
      expect(emitMock).not.toHaveBeenCalled()
      expect(api.isRefreshing.value).toBe(false)
    })

    it('没有当前歌曲时不发请求', async () => {
      const { api } = setup(null)
      await expect(api.refreshLyrics()).resolves.toBe(false)
      expect(invokeCommandMock).not.toHaveBeenCalled()
    })
  })

  describe('lyrics:refreshed 监听', () => {
    it('当前歌曲被刷新时重读 get_lyrics 回填歌词', async () => {
      const { api } = setup(song('a'))
      await flushPromises()
      expect(api.lines.value).toEqual([{ time: 1, text: 'hello' }])

      invokeMock.mockResolvedValue(lrc('fresh'))
      handlers.get(LYRICS_REFRESHED_EVENT)!({ payload: { songId: 'a' } })
      await flushPromises()

      expect(invokeMock).toHaveBeenCalledTimes(2)
      expect(api.lines.value).toEqual([{ time: 1, text: 'fresh' }])
    })

    it('其他歌曲的刷新事件不触发重读', async () => {
      setup(song('a'))
      await flushPromises()

      handlers.get(LYRICS_REFRESHED_EVENT)!({ payload: { songId: 'other' } })
      await flushPromises()

      expect(invokeMock).toHaveBeenCalledTimes(1)
    })
  })

  it('快速切歌时上一首晚到的响应不会覆盖当前歌词', async () => {
    let resolveA: (v: unknown) => void = () => {}
    invokeMock.mockImplementation((_cmd: string, args?: Record<string, unknown>) =>
      args?.songId === 'a' ? new Promise((resolve) => { resolveA = resolve }) : Promise.resolve(lrc('b')),
    )
    const { api, currentSong } = setup(song('a'))

    currentSong.value = song('b')
    await flushPromises()
    expect(api.lines.value).toEqual([{ time: 1, text: 'b' }])

    resolveA(lrc('a'))
    await flushPromises()
    expect(api.lines.value).toEqual([{ time: 1, text: 'b' }])
    expect(api.isLoading.value).toBe(false)
  })

  it('卸载时注销全部事件监听', async () => {
    setup(song('a'))
    await flushPromises()
    expect(listenMock).toHaveBeenCalledWith('audio:progress', expect.any(Function))
    expect(listenMock).toHaveBeenCalledWith(LYRICS_REFRESHED_EVENT, expect.any(Function))

    wrapper!.unmount()
    wrapper = null
    await flushPromises()
    expect(unlistenMock).toHaveBeenCalledTimes(2)
  })
})
