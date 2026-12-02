<script setup lang="ts">
import { ref, watch } from 'vue'
import { coverTick, getCoverUrl } from '../../composables/useCoverArt'
import AppIcon from '../common/AppIcon.vue'

const props = withDefaults(
  defineProps<{
    songId?: string | null
    /** 当前播放歌曲：后端在线匹配走前台通道，不排在曲库网格的批量请求后面 */
    priority?: boolean
    fallbackGradient?: string
    iconSize?: number
  }>(),
  {
    songId: undefined,
    priority: false,
    fallbackGradient: 'rgb(var(--accent-rgb) / 0.16)',
    iconSize: 20,
  },
)

const coverUrl = ref<string | null>(null)
const imgShown = ref(false)

// 歌曲切换，或同一首歌的封面被后端更新（coverTick，在线匹配晚到/手动重新匹配）时重取
watch(
  () => [props.songId, coverTick.value] as const,
  async ([id], old) => {
    const [oldId, oldTick] = old ?? [undefined, -1]
    if (id === oldId && coverTick.value === oldTick) return
    // 换歌先清空；同歌更新则保留旧图直到新 URL 就绪，避免闪一下占位图
    if (id !== oldId) {
      coverUrl.value = null
      imgShown.value = false
    }
    if (!id) return
    const url = await getCoverUrl(id, props.priority)
    // 等待期间 songId 已再变：丢弃过期结果
    if (props.songId !== id) return
    coverUrl.value = url
  },
  { immediate: true },
)
</script>

<template>
  <div class="cover-art-box" :style="{ background: coverUrl ? 'transparent' : fallbackGradient }">
    <AppIcon
      v-if="!coverUrl"
      icon="mdi-music-note"
      :size="iconSize"
      color="var(--text-3)"
    />
    <img
      v-else
      :src="coverUrl"
      class="cover-img"
      :class="{ shown: imgShown }"
      alt=""
      draggable="false"
      @load="imgShown = true"
    />
  </div>
</template>

<style scoped>
.cover-art-box {
  width: 100%;
  height: 100%;
  border-radius: inherit; /* 圆角跟随父级（PlayerBar 方角 / 全屏页大圆角） */
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
  position: relative;
}
.cover-img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
  opacity: 0;
  transition: opacity 0.35s ease;
}
.cover-img.shown { opacity: 1; }
</style>
