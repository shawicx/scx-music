<script setup lang="ts">
import MiniPlayer from './MiniPlayer.vue'
</script>

<template>
  <div class="mini-root">
    <MiniPlayer />
  </div>
</template>

<style src="../styles/window-reset.css"></style>
<style>
/* 迷你窗口固定深色表面 */
html, body, #app {
  background: #1b1b23;
}
.mini-root {
  display: flex;
  flex: 1 1 auto;
  height: 100%;
}
</style>
