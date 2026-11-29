<script setup lang="ts">
import { computed } from 'vue'
import AppIcon from './common/AppIcon.vue'
import { Tooltip, TooltipContent, TooltipTrigger } from './ui/tooltip'

interface Props {
  icon: string
  iconActive?: string
  active?: boolean
  disabled?: boolean
  tooltip: string | (() => string)
  color?: string
  /** 按钮的占位尺寸；图标本身不随之缩小，x-small 用于播放条上更紧凑的间距 */
  size?: 'x-small' | 'small'
}

const props = withDefaults(defineProps<Props>(), {
  active: false,
  disabled: false,
  size: 'small',
})

const emit = defineEmits<{
  click: [e: Event]
}>()

const tooltipText = computed(() =>
  typeof props.tooltip === 'function' ? props.tooltip() : props.tooltip
)
</script>

<template>
  <Tooltip>
    <TooltipTrigger as-child>
      <button
        type="button"
        class="ib-btn"
        :class="[`ib-btn--${size}`, { 'ib-active': active }]"
        :style="active && color ? { color } : undefined"
        :disabled="disabled"
        :aria-label="tooltipText"
        @click="emit('click', $event)"
      >
        <AppIcon :icon="active && iconActive ? iconActive : icon" :size="size === 'x-small' ? 15 : 18"></AppIcon>
      </button>
    </TooltipTrigger>
    <TooltipContent side="top" class="scx-tip">
      {{ tooltipText }}
    </TooltipContent>
  </Tooltip>
</template>

<style scoped>
/* 播放条上的纯图标按钮：无底色，平时 62% 不透明，悬停/聚焦时才完全显现 */
.ib-btn {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  width: 20px;
  height: 20px;
  padding: 0;
  border: none;
  border-radius: 50%;
  background: none;
  color: inherit;
  opacity: 0.62;
  outline: none;
  user-select: none;
  transition: opacity 0.2s ease-in-out;
}
.ib-btn--x-small {
  width: 12px;
  height: 12px;
}
.ib-btn:hover,
.ib-btn:focus-visible {
  opacity: 1;
}
.ib-btn:focus-visible::after {
  content: "";
  position: absolute;
  inset: 0;
  border: 2px solid currentColor;
  border-radius: inherit;
  opacity: 0.25;
}
.ib-btn:disabled {
  pointer-events: none;
}
</style>
