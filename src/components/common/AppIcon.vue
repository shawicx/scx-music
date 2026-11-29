<script setup lang="ts">
/**
 * MDI 字体图标（@mdi/font），图标名沿用 `mdi-xxx`。
 * 默认 1em 见方、颜色跟随 currentColor；size 指定像素尺寸。
 */
withDefaults(
  defineProps<{
    icon: string
    size?: number
    color?: string
  }>(),
  { size: undefined, color: undefined },
)
</script>

<template>
  <i
    class="mdi app-icon"
    :class="icon"
    :style="{ fontSize: size ? `${size}px` : undefined, color }"
    aria-hidden="true"
  />
</template>

<style scoped>
.app-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 1em;
  min-width: 1em;
  height: 1em;
  flex-shrink: 0;
  line-height: 1;
  letter-spacing: normal;
  text-align: center;
  vertical-align: middle;
  user-select: none;
  font-feature-settings: "liga";
}
</style>
