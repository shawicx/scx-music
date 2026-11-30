import { watch, type Ref } from 'vue'
import gsap from 'gsap'
import { useAnimation } from './useAnimation'

export function useLyricsAnimation(
  containerRef: Ref<HTMLElement | null>,
  currentLineIndex: Ref<number>,
  userScrolling: Ref<boolean>,
) {
  const { easings, createTimeline } = useAnimation()

  function applySpotlight() {
    const container = containerRef.value
    if (!container) return

    const lineElements = container.querySelectorAll('.lyric-line')
    const currentIdx = currentLineIndex.value

    lineElements.forEach((el, i) => {
      const distance = Math.abs(i - currentIdx)
      // 衰减放缓（对齐原型：非当前行保持可读），色阶由行基色 --np-fg-3 提供
      let opacity: number
      if (distance === 0) opacity = 1
      else if (distance === 1) opacity = 0.85
      else if (distance === 2) opacity = 0.7
      else opacity = 0.55

      if (distance === 0) {
        // 原点设在左缘：歌词行是撑满容器宽度的块，按默认的中心原点放大时左右各外扩 1% 宽度，
        // 左缘会伸出滚动容器、被 overflow-x:hidden 裁掉（首字左侧被切），也会与其它行错开
        gsap.to(el, {
          opacity,
          scale: 1.02,
          transformOrigin: 'left center',
          duration: 0.3,
          ease: easings.gentle,
        })
      } else {
        gsap.set(el, { opacity, scale: 1 })
      }
    })
  }

  function scrollToCurrent() {
    if (userScrolling.value) return
    const container = containerRef.value
    if (!container) return

    const active = container.querySelector('.lyric-line.active') as HTMLElement
    if (!active) return

    const containerHeight = container.clientHeight
    const targetScroll = active.offsetTop - containerHeight / 2 + active.clientHeight / 2

    gsap.to(container, {
      scrollTo: { y: Math.max(0, targetScroll), autoKill: false },
      duration: 0.35,
      ease: 'power2.inOut',
    })
  }

  function animateSongChange() {
    const container = containerRef.value
    if (!container) return

    const tl = createTimeline()

    const existingLines = container.querySelectorAll('.lyric-line')
    if (existingLines.length > 0) {
      tl.to(existingLines, {
        opacity: 0,
        y: -8,
        duration: 0.2,
        stagger: 0.02,
        ease: 'power2.in',
      })
    }
  }

  // Watch current line index for spotlight + scroll
  watch(currentLineIndex, () => {
    applySpotlight()
    scrollToCurrent()
  })

  return { applySpotlight, scrollToCurrent, animateSongChange }
}
