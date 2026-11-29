<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { storeToRefs } from 'pinia'
import { useMouse } from '@vueuse/core'
import { useLibraryStore } from '../stores/library'
import { useToast } from '../composables/useToast'
import { useI18n } from '../composables/useI18n'
import { useImportExport } from '../composables/useImportExport'
import type { Playlist } from '../types'
import AppIcon from './common/AppIcon.vue'
import { Button } from './ui/button'
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from './ui/context-menu'
import { Dialog, DialogClose, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './ui/dialog'
import { Input } from './ui/input'
import { Spinner } from './ui/spinner'

defineProps<{ activeView: string }>()
const emit = defineEmits<{ navigate: [view: string]; resize: [width: number] }>()

const libraryStore = useLibraryStore()
const { showSuccess, showWarning } = useToast()
const { t } = useI18n()
const { exportPlaylist } = useImportExport()

const {
  songs,
  playlists,
  playlistSongs,
  activePlaylistId,
} = storeToRefs(libraryStore)

const {
  addPlaylist,
  renamePlaylist,
  deletePlaylist,
  clearPlaylist,
  importToPlaylist,
  setActivePlaylist,
} = libraryStore

// 'fav'（我的收藏）显示在「资料库」组，其余歌单归「歌单」组
const customPlaylists = computed(() => playlists.value.filter((p) => p.id !== 'fav'))
const allCount = computed(() => songs.value.length)
const favCount = computed(() => playlistSongs.value['fav']?.length ?? 0)
const plCount = (id: string) => playlistSongs.value[id]?.length ?? 0

const showAddDialog = ref(false)
const newPlaylistName = ref('')
const showRenameDialog = ref(false)
const renameValue = ref('')
const renamingPlaylistId = ref('')
const isImporting = ref<string | null>(null)

// 拖拽调整宽度（写回 App.vue 的 --sb-w 网格列）
const { x: mouseX } = useMouse()
const isDragging = ref(false)
const dragStartX = ref(0)
const dragStartWidth = ref(236)
const sidebarWidth = ref(236)
const minWidth = 208
const maxWidth = 320

function startDrag(e: MouseEvent) {
  e.preventDefault()
  isDragging.value = true
  dragStartX.value = e.clientX
  dragStartWidth.value = sidebarWidth.value
}

const currentWidth = computed(() => {
  if (!isDragging.value) return sidebarWidth.value
  const delta = mouseX.value - dragStartX.value
  return Math.min(Math.max(dragStartWidth.value + delta, minWidth), maxWidth)
})

function stopDrag() {
  if (isDragging.value) {
    sidebarWidth.value = currentWidth.value
    emit('resize', sidebarWidth.value)
    isDragging.value = false
  }
}

onMounted(() => {
  document.addEventListener('mouseup', stopDrag)
})

onUnmounted(() => {
  document.removeEventListener('mouseup', stopDrag)
})

function handlePlaylistClick(id: string) {
  setActivePlaylist(id)
  emit('navigate', 'library')
}

async function handleAddPlaylist() {
  const name = newPlaylistName.value.trim()
  if (!name) return
  const id = await addPlaylist(name)
  newPlaylistName.value = ''
  showAddDialog.value = false
  setActivePlaylist(id)
  showSuccess(t('toast.playlistCreated', { name }))
}

function startRename(pl: Playlist) {
  renameValue.value = pl.name
  renamingPlaylistId.value = pl.id
  showRenameDialog.value = true
}

function handleRename() {
  const name = renameValue.value.trim()
  if (!name) return
  renamePlaylist(renamingPlaylistId.value, name)
  showRenameDialog.value = false
  showSuccess(t('toast.playlistRenamed'))
}

function handleClearPlaylist(pl: Playlist) {
  clearPlaylist(pl.id)
}

function handleDelete(pl: Playlist) {
  deletePlaylist(pl.id)
  showWarning(t('toast.playlistDeletedMsg', { name: pl.name }))
}

async function handleImport(pl: Playlist) {
  isImporting.value = pl.id
  try {
    const count = await importToPlaylist(pl.id)
    if (count !== undefined) {
      if (count > 0) {
        showSuccess(t('toast.songsImported', { count }))
      } else {
        showWarning(t('toast.noSongsFound'))
      }
    }
  } finally {
    isImporting.value = null
  }
}

function handleExportPlaylist(pl: Playlist) {
  exportPlaylist(pl.id, pl.name)
}
</script>

<template>
  <aside class="sidebar" :class="{ dragging: isDragging }">
    <div class="resize-handle" @mousedown.stop="startDrag" />

    <!-- 品牌 -->
    <div class="sb-brand">
      <span class="mark"><AppIcon icon="mdi-music" :size="13"></AppIcon></span>
      <span class="name">scx-music</span>
    </div>

    <!-- 资料库 -->
    <nav class="sb-group" :aria-label="t('sidebar.library')">
      <div class="sb-group-label">{{ t('sidebar.library') }}</div>
      <button
        class="sb-item"
        :aria-current="activePlaylistId === 'all' && activeView === 'library'"
        @click="handlePlaylistClick('all')"
      >
        <AppIcon icon="mdi-music" :size="17"></AppIcon>
        <span>{{ t('sidebar.allSongs') }}</span>
        <span class="count num">{{ allCount }}</span>
      </button>
      <button
        class="sb-item"
        :aria-current="activePlaylistId === 'fav' && activeView === 'library'"
        @click="handlePlaylistClick('fav')"
      >
        <AppIcon icon="mdi-heart-outline" :size="17"></AppIcon>
        <span>{{ t('sidebar.favorites') }}</span>
        <span class="count num">{{ favCount }}</span>
      </button>
    </nav>

    <!-- 歌单 -->
    <nav class="sb-group sb-group-playlists" :aria-label="t('sidebar.playlists')">
      <div class="sb-group-label">{{ t('sidebar.playlists') }}</div>
      <ContextMenu v-for="pl in customPlaylists" :key="pl.id">
        <ContextMenuTrigger as-child>
          <button
            class="sb-item"
            :aria-current="pl.id === activePlaylistId && activeView === 'library'"
            @click="handlePlaylistClick(pl.id)"
          >
            <AppIcon icon="mdi-playlist-music" :size="17"></AppIcon>
            <span class="pl-name">{{ pl.name }}</span>
            <Spinner v-if="isImporting === pl.id" class="count size-3" />
            <span v-else class="count num">{{ plCount(pl.id) }}</span>
          </button>
        </ContextMenuTrigger>
        <ContextMenuContent>
          <ContextMenuItem @select="handleImport(pl)">
            <AppIcon icon="mdi-folder-open" :size="16" />
            {{ t('sidebar.importFolder') }}
          </ContextMenuItem>
          <ContextMenuItem @select="handleExportPlaylist(pl)">
            <AppIcon icon="mdi-export" :size="16" />
            {{ t('sidebar.exportPlaylist') }}
          </ContextMenuItem>
          <ContextMenuItem @select="handleClearPlaylist(pl)">
            <AppIcon icon="mdi-playlist-remove" :size="16" />
            {{ t('sidebar.clearPlaylist') }}
          </ContextMenuItem>
          <ContextMenuItem @select="startRename(pl)">
            <AppIcon icon="mdi-pencil" :size="16" />
            {{ t('sidebar.rename') }}
          </ContextMenuItem>
          <ContextMenuItem variant="destructive" @select="handleDelete(pl)">
            <AppIcon icon="mdi-delete" :size="16" />
            {{ t('common.delete') }}
          </ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>
      <button class="sb-new" @click="showAddDialog = true">
        <AppIcon icon="mdi-plus" :size="15"></AppIcon>
        <span>{{ t('sidebar.newPlaylist') }}</span>
      </button>
    </nav>

    <!-- 底部入口 -->
    <nav class="sb-bottom" aria-label="更多">
      <button
        class="sb-item"
        :aria-current="activeView === 'stats'"
        @click="emit('navigate', 'stats')"
      >
        <AppIcon icon="mdi-chart-timeline-variant" :size="17"></AppIcon>
        <span>{{ t('sidebar.listeningStats') }}</span>
      </button>
      <button
        class="sb-item"
        :aria-current="activeView === 'analysis'"
        @click="emit('navigate', 'analysis')"
      >
        <AppIcon icon="mdi-chart-bar" :size="17"></AppIcon>
        <span>{{ t('sidebar.analysis') }}</span>
      </button>
      <button
        class="sb-item"
        :aria-current="activeView === 'settings'"
        @click="emit('navigate', 'settings')"
      >
        <AppIcon icon="mdi-cog" :size="17"></AppIcon>
        <span>{{ t('sidebar.settings') }}</span>
      </button>
    </nav>

    <!-- Add dialog -->
    <Dialog v-model:open="showAddDialog">
      <DialogContent class="sm:max-w-[25rem]" :show-close-button="false" :aria-describedby="undefined">
        <DialogHeader>
          <DialogTitle>{{ t('sidebar.newPlaylist') }}</DialogTitle>
        </DialogHeader>
        <Input
          v-model="newPlaylistName"
          :placeholder="t('sidebar.playlistName')"
          :aria-label="t('sidebar.playlistName')"
          @keyup.enter="handleAddPlaylist"
        />
        <DialogFooter>
          <DialogClose as-child>
            <Button variant="ghost">{{ t('common.cancel') }}</Button>
          </DialogClose>
          <Button @click="handleAddPlaylist">{{ t('common.create') }}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>

    <!-- Rename dialog -->
    <Dialog v-model:open="showRenameDialog">
      <DialogContent class="sm:max-w-[25rem]" :show-close-button="false" :aria-describedby="undefined">
        <DialogHeader>
          <DialogTitle>{{ t('sidebar.renamePlaylist') }}</DialogTitle>
        </DialogHeader>
        <Input
          v-model="renameValue"
          :placeholder="t('sidebar.playlistName')"
          :aria-label="t('sidebar.playlistName')"
          @keyup.enter="handleRename"
        />
        <DialogFooter>
          <DialogClose as-child>
            <Button variant="ghost">{{ t('common.cancel') }}</Button>
          </DialogClose>
          <Button @click="handleRename">{{ t('common.confirm') }}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </aside>
</template>

<style scoped>
.sidebar {
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--glass-bg);
  -webkit-backdrop-filter: blur(var(--glass-blur)) saturate(1.55);
  backdrop-filter: blur(var(--glass-blur)) saturate(1.55);
  border-right: var(--hairline-w) solid var(--hairline);
  padding: 6px 10px 10px;
  position: relative;
  z-index: 30;
  overflow: hidden;
}
/* 浅色：极简实底，不用玻璃 */
:global(.scx-light) .sidebar {
  background: var(--surface-0);
  -webkit-backdrop-filter: none;
  backdrop-filter: none;
}

.sidebar.dragging {
  user-select: none;
}

.resize-handle {
  position: absolute;
  right: -2px;
  top: 0;
  bottom: 0;
  width: 5px;
  cursor: col-resize;
  z-index: 5;
}
.resize-handle:hover {
  background: rgb(var(--accent-rgb) / 0.35);
}

.sb-brand {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 8px 8px 14px;
}
/* macOS 原生标题栏在场（Overlay 被系统忽略）时无自绘标题行，侧栏从 y=0 开始，
 * 品牌行需让开顶部 28pt 红绿灯区，落到「资料库」组上方 */
:global(.native-mac-bar) .sb-brand {
  padding-top: 34px;
}
.sb-brand .mark {
  width: 22px;
  height: 22px;
  border-radius: 7px;
  background: linear-gradient(135deg, var(--accent), rgb(var(--accent-rgb) / 0.55));
  display: grid;
  place-items: center;
  color: var(--on-accent);
  flex-shrink: 0;
}
.sb-brand .name {
  font-size: 13px;
  font-weight: 650;
  letter-spacing: 0.01em;
}

.sb-group {
  padding: 10px 4px 4px;
}
.sb-group-playlists {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overflow-x: hidden;
  scrollbar-width: thin;
}
.sb-group-label {
  font-size: 10.5px;
  font-weight: 640;
  letter-spacing: 0.09em;
  color: var(--text-3);
  padding: 6px 8px;
}

.sb-item {
  display: flex;
  align-items: center;
  gap: 9px;
  width: 100%;
  padding: 6px 8px;
  border-radius: 7px;
  color: var(--text-2);
  font-size: 13px;
  text-align: left;
  transition: background 0.14s, color 0.14s;
  cursor: pointer;
  background: none;
  border: none;
  font-family: inherit;
}
.sb-item > :deep(.app-icon) {
  flex-shrink: 0;
  opacity: 0.8;
}
.sb-item .pl-name {
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.sb-item:hover {
  background: var(--surface-2);
  color: var(--text-1);
}
.sb-item[aria-current='true'] {
  background: rgb(var(--accent-rgb) / 0.16);
  color: var(--text-1);
}
.sb-item[aria-current='true'] :deep(.app-icon) {
  color: var(--accent);
  opacity: 1;
}
.sb-item .count {
  margin-left: auto;
  font-size: 11px;
  color: var(--text-3);
  flex-shrink: 0;
}

.sb-new {
  display: flex;
  align-items: center;
  gap: 9px;
  width: 100%;
  padding: 6px 8px;
  border-radius: 7px;
  color: var(--text-3);
  font-size: 12.5px;
  margin-top: 2px;
  background: none;
  border: none;
  cursor: pointer;
  font-family: inherit;
  transition: background 0.14s, color 0.14s;
}
.sb-new:hover {
  background: var(--surface-2);
  color: var(--text-1);
}

.sb-bottom {
  margin-top: auto;
  border-top: var(--hairline-w) solid var(--hairline);
  padding-top: 6px;
}
</style>
