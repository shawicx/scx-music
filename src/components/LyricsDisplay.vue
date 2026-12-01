<script setup lang="ts">
import { ref, computed } from 'vue'
import type { LrcLine } from '../composables/useLyrics'
import { useI18n } from '../composables/useI18n'
import { useLyricsAnimation } from '../composables/useLyricsAnimation'
import AppIcon from './common/AppIcon.vue'

const props = defineProps<{
  lines: LrcLine[]
  currentLineIndex: number
  isLoading: boolean
  getSeekTime: (lineTime: number) => number
  /** 有当前歌曲时才显示「重新搜索」（未播放时同样是空态，但搜索无意义） */
  canRefresh: boolean
  isRefreshing: boolean
}>()

const emit = defineEmits<{
  seek: [time: number]
  refresh: []
}>()

const { t } = useI18n()
const containerRef = ref<HTMLElement | null>(null)
const userScrolling = ref(false)
let scrollTimer: ReturnType<typeof setTimeout> | null = null

useLyricsAnimation(
  containerRef,
  computed(() => props.currentLineIndex),
  userScrolling,
)

function onScroll() {
  userScrolling.value = true
  if (scrollTimer) clearTimeout(scrollTimer)
  scrollTimer = setTimeout(() => {
    userScrolling.value = false
  }, 3000)
}

function onClickLine(line: LrcLine) {
  const seekTime = props.getSeekTime(line.time)
  if (seekTime > 0) {
    emit('seek', seekTime)
  }
}
</script>

<template>
  <div class="lyrics-container">
    <div class="lyrics-display" ref="containerRef" @wheel="onScroll" @touchstart="onScroll">
      <div v-if="isLoading" class="lyrics-skeleton">
        <div class="skeleton-line" v-for="i in 6" :key="i" />
      </div>
      <div v-else-if="lines.length === 0" class="lyrics-empty">
        <span>{{ t('lyrics.noLyrics') }}</span>
        <button
          v-if="canRefresh"
          class="lyrics-refresh"
          :disabled="isRefreshing"
          @click="emit('refresh')"
        >
          <AppIcon icon="mdi-refresh" :size="15" :class="{ spinning: isRefreshing }" />
          <span>{{ isRefreshing ? t('lyrics.refreshing') : t('lyrics.refresh') }}</span>
        </button>
      </div>
      <template v-else>
        <div class="lyric-spacer" />
        <div
          v-for="(line, i) in lines"
          :key="i"
          class="lyric-line"
          :class="{ active: i === currentLineIndex }"
          @click="onClickLine(line)"
        >
          {{ line.text }}
        </div>
        <div class="lyric-spacer" />
      </template>
    </div>
  </div>
</template>

<style scoped>
.lyrics-container {
  flex: 1;
  display: flex;
  flex-direction: column;
  width: 100%;
  min-height: 0;
  position: relative;
  z-index: 1;
}

.lyrics-display {
  /* basis auto + min-height:0：短内容撑开容器（列内居中）、长内容收缩为内部滚动区；
   * 缺 min-height:0 时 flex 子项默认下限是内容全高，会把歌词推出面板外 */
  flex: 1 1 auto;
  min-height: 0;
  /* 定位锚点：歌词行 offsetTop 以此容器为基准（scrollToCurrent 的滚动数学依赖它，
   * 若锚点落到更外层的 .np-body，每次滚动都会多滚一个头部高度、把歌词推到面板外） */
  position: relative;
  overflow-y: auto;
  overflow-x: hidden;
  -webkit-mask-image: linear-gradient(transparent 0%, black 10%, black 90%, transparent 100%);
  mask-image: linear-gradient(transparent 0%, black 10%, black 90%, transparent 100%);
  scrollbar-width: none;
}
.lyrics-display::-webkit-scrollbar { display: none; }

/* 行颜色：正在播放沉浸层通过 --np-fg* 覆盖；其他场景回退主题文本色 */
.lyric-line {
  padding: 8px 0;
  font-size: 18px;
  line-height: 1.6;
  color: var(--np-fg-3, color-mix(in srgb, var(--text-1) 30%, transparent));
  cursor: pointer;
  text-align: left;
  transition: color 0.4s, opacity 0.4s;
}
.lyric-line:hover {
  color: var(--np-fg-2, color-mix(in srgb, var(--text-1) 55%, transparent));
}
.lyric-line.active {
  color: var(--np-fg, var(--text-1));
  font-family: var(--font-display);
  font-size: 26px;
  font-weight: 560;
}
.lyric-spacer {
  height: 38%;
}
.lyrics-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
  height: 100%;
  color: var(--np-fg-3, var(--text-3));
  font-size: var(--text-md);
}
/* 「重新搜索」：沿用沉浸层玻璃按钮的明暗两套配方（同 .np-glass-btn） */
.lyrics-refresh {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 6px 14px;
  border-radius: 999px;
  font-size: var(--text-md);
  color: var(--np-fg-2, var(--text-2));
  background: rgb(255 255 255 / 0.07);
  border: 1px solid rgb(255 255 255 / 0.1);
  cursor: pointer;
  transition: background 0.2s, color 0.2s;
}
.lyrics-refresh:hover:not(:disabled) {
  background: rgb(255 255 255 / 0.15);
  color: var(--np-fg, var(--text-1));
}
.lyrics-refresh:disabled {
  opacity: 0.6;
  cursor: default;
}
.scx-light .lyrics-refresh {
  background: rgb(255 255 255 / 0.55);
  border-color: rgb(0 0 0 / 0.08);
}
.scx-light .lyrics-refresh:hover:not(:disabled) {
  background: rgb(255 255 255 / 0.8);
}
.lyrics-refresh .spinning {
  animation: lyrics-spin 0.8s linear infinite;
}
@keyframes lyrics-spin {
  to { transform: rotate(360deg); }
}
.lyrics-skeleton {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 38% 20px 0;
}
.skeleton-line {
  height: 14px;
  border-radius: 7px;
  background: var(--np-fg-3, color-mix(in srgb, var(--text-1) 8%, transparent));
  animation: skeleton-pulse 1.5s ease-in-out infinite;
}
.skeleton-line:nth-child(2) { width: 75%; }
.skeleton-line:nth-child(4) { width: 85%; }
.skeleton-line:nth-child(6) { width: 60%; }
@keyframes skeleton-pulse {
  0%, 100% { opacity: 0.4; }
  50% { opacity: 1; }
}
</style>
