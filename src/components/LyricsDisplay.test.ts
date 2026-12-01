import { describe, it, expect, vi } from 'vitest'

// 组件树不发起 IPC（i18n / 封面等模块在导入期可能引用 invoke）
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(() => Promise.resolve(null)),
}))

import { mount } from '@vue/test-utils'
import i18n from '../i18n'
import LyricsDisplay from './LyricsDisplay.vue'

function mountDisplay(props: Record<string, unknown> = {}) {
  return mount(LyricsDisplay, {
    props: {
      lines: [],
      currentLineIndex: -1,
      isLoading: false,
      getSeekTime: (t: number) => t,
      canRefresh: false,
      isRefreshing: false,
      ...props,
    },
    global: { plugins: [i18n] },
  })
}

describe('LyricsDisplay 空态', () => {
  it('无歌词显示「暂无歌词」；未播放（canRefresh=false）不显示重新搜索按钮', () => {
    const wrapper = mountDisplay()
    expect(wrapper.find('.lyrics-empty').text()).toContain('暂无歌词')
    expect(wrapper.find('.lyrics-refresh').exists()).toBe(false)
  })

  it('canRefresh=true 时显示重新搜索按钮，点击 emit refresh', async () => {
    const wrapper = mountDisplay({ canRefresh: true })
    const btn = wrapper.find('.lyrics-refresh')
    expect(btn.exists()).toBe(true)
    expect(btn.text()).toContain('重新搜索歌词')

    await btn.trigger('click')
    expect(wrapper.emitted('refresh')).toHaveLength(1)
  })

  it('刷新中：按钮禁用、文案切换为搜索中、图标旋转', () => {
    const wrapper = mountDisplay({ canRefresh: true, isRefreshing: true })
    const btn = wrapper.find('.lyrics-refresh')
    expect((btn.element as HTMLButtonElement).disabled).toBe(true)
    expect(btn.text()).toContain('搜索中…')
    expect(btn.find('.spinning').exists()).toBe(true)
  })

  it('加载中显示骨架屏而非空态', () => {
    const wrapper = mountDisplay({ isLoading: true, canRefresh: true })
    expect(wrapper.find('.lyrics-skeleton').exists()).toBe(true)
    expect(wrapper.find('.lyrics-refresh').exists()).toBe(false)
  })

  it('有歌词时不显示空态', () => {
    const wrapper = mountDisplay({ canRefresh: true, lines: [{ time: 1, text: 'a' }] })
    expect(wrapper.find('.lyrics-empty').exists()).toBe(false)
    expect(wrapper.findAll('.lyric-line')).toHaveLength(1)
  })
})
