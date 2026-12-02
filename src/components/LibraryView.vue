<script setup lang="ts">
import { computed, ref } from 'vue'
import { storeToRefs } from 'pinia'
import { useLibraryStore } from '../stores/library'
import { usePlayerStore } from '../stores/player'
import type { Song } from '../types'
import LibraryHeader from './library/LibraryHeader.vue'
import SongTable from './library/SongTable.vue'
import SongGrid from './library/SongGrid.vue'
import BrowseCards from './library/BrowseCards.vue'
import EmptyStates from './library/EmptyStates.vue'
import RenameDialog from './library/RenameDialog.vue'
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuLabel, ContextMenuSeparator, ContextMenuTrigger } from './ui/context-menu'
import { useI18n } from '../composables/useI18n'
import { usePlaylistTransition } from '../composables/usePlaylistTransition'
import { useViewModeFlip } from '../composables/useViewModeFlip'

const libraryStore = useLibraryStore()
const playerStore = usePlayerStore()
const { t } = useI18n()

const {
  songs,
  searchQuery,
  viewMode,
  activePlaylist,
  activePlaylistId,
  displayMode,
  drilldown,
  sortBy,
  sortOrder,
  displayedSongs,
  filteredAlbums,
  filteredArtists,
  playlists,
  playlistSongs,
} = storeToRefs(libraryStore)

const contentRef = ref<HTMLElement | null>(null)
const { onEnter: onContentEnter, onLeave: onContentLeave } = usePlaylistTransition()

const { flipOnChange } = useViewModeFlip(contentRef, displayMode)

const {
  setDrilldown,
  clearDrilldown,
  setSortBy,
  setSortOrder,
  toggleSortOrder,
  addSongToPlaylist,
  removeSongFromPlaylist,
  matchOnlineCover,
} = libraryStore

const {
  currentSong,
  isPlaying,
} = storeToRefs(playerStore)

const {
  playFromQueue,
} = playerStore

const pageTitle = computed(() => {
  if (drilldown.value) {
    return drilldown.value.value
  }
  if (activePlaylistId.value === 'all') return t('sidebar.allSongs')
  if (activePlaylistId.value === 'fav') return t('sidebar.favorites')
  if (!activePlaylist.value) return t('library.selectPlaylist')
  return activePlaylist.value.name
})

const pageSubtitle = computed(() => {
  if (!activePlaylist.value && activePlaylistId.value !== 'all' && activePlaylistId.value !== 'fav') return ''
  if (drilldown.value) {
    return 'drilldown'
  }
  return ''
})

const totalDurationSecs = computed(() =>
  displayedSongs.value.reduce((sum, s) => sum + (s.durationSecs || 0), 0),
)

// 内容区过渡 key：歌单 / 浏览模式（歌曲·专辑·艺术家）/ 钻取目标任一变化都触发滑动过渡
const contentKey = computed(() => {
  const d = drilldown.value
  const drill = d ? `${d.type}:${d.value}` : '-'
  return `${activePlaylistId.value ?? 'none'}::${displayMode.value}::${drill}`
})

// Whether to show card browse view (no drilldown, and displayMode is albums or artists)
const showCardView = computed(() => !drilldown.value && (displayMode.value === 'albums' || displayMode.value === 'artists'))

// Cards to show in browse mode
const browseCards = computed(() => {
  if (displayMode.value === 'albums') return filteredAlbums.value
  if (displayMode.value === 'artists') return filteredArtists.value
  return []
})

function onSongClick(index: number) {
  playFromQueue(displayedSongs.value, index)
}

// 收藏（fav 歌单）
const likedIds = computed(() => new Set(playlistSongs.value['fav'] ?? []))
async function handleToggleLike(songId: string) {
  if (likedIds.value.has(songId)) {
    await removeSongFromPlaylist('fav', songId)
  } else {
    await addSongToPlaylist('fav', songId)
  }
}

async function handleViewModeChange(mode: 'list' | 'grid') {
  await flipOnChange(() => {
    viewMode.value = mode
  })
}

function onCardClick(name: string) {
  if (displayMode.value === 'albums') {
    setDrilldown('album', name)
  } else if (displayMode.value === 'artists') {
    setDrilldown('artist', name)
  }
}

// 歌曲右键菜单。菜单由 ContextMenuTrigger 包住整个歌曲列表来承载（在指针位置弹出），
// 右键的是哪首歌由 SongTable / SongGrid 的 songMenu 事件回填
const menuSongId = ref('')

const showRenameDialog = ref(false)
const renameSongData = ref<Song | null>(null)

function onSongMenu(_e: MouseEvent, songId: string) {
  menuSongId.value = songId
}

/** 右键落在歌曲行之外时不弹菜单：reka-ui 在事件已被 preventDefault 时会跳过自己的打开逻辑 */
function guardListContextMenu(e: MouseEvent) {
  if (!(e.target as HTMLElement).closest('[data-song-id]')) {
    e.preventDefault()
  }
}

function handleAddToPlaylist(playlistId: string) {
  addSongToPlaylist(playlistId, menuSongId.value)
}

function handleRemoveFromPlaylist() {
  const pid = activePlaylistId.value
  if (pid) {
    removeSongFromPlaylist(pid, menuSongId.value)
  }
}

function handleRenameSong() {
  const song = displayedSongs.value.find((s) => s.id === menuSongId.value)
  if (song) {
    renameSongData.value = song
    showRenameDialog.value = true
  }
}

function handleMatchOnline() {
  // 失败提示已由 matchOnlineCover 弹出，这里吞掉 rejection 避免未处理 Promise
  void matchOnlineCover(menuSongId.value).catch(() => {})
}

function handleSortBy(value: 'title' | 'artist' | 'album' | 'duration' | 'default') {
  if (sortBy.value === value && value !== 'default') {
    toggleSortOrder()
  } else {
    setSortBy(value)
    if (value !== 'default') {
      setSortOrder('asc')
    }
  }
}

// Empty state type
const emptyStateType = computed(() => {
  if (!activePlaylistId.value) return 'noPlaylist'
  if (!songs.value.length || (displayedSongs.value.length === 0 && !searchQuery.value && !showCardView.value)) return 'emptyPlaylist'
  if (displayedSongs.value.length === 0 && searchQuery.value && !showCardView.value) return 'noResults'
  return null
})
</script>

<template>
  <div class="library">
    <!-- Header -->
    <LibraryHeader
      :page-title="pageTitle"
      :page-subtitle="pageSubtitle"
      :song-count="displayedSongs.length"
      :total-duration-secs="totalDurationSecs"
      :search-query="searchQuery"
      :display-mode="displayMode"
      :view-mode="viewMode"
      :sort-by="sortBy"
      :sort-order="sortOrder"
      :show-sort-option="!showCardView && !drilldown"
      @update:search-query="searchQuery = $event"
      @update:display-mode="displayMode = $event"
      @update:view-mode="handleViewModeChange"
      @sort="handleSortBy"
      @back="clearDrilldown"
    />

    <Transition :css="false" mode="out-in" @enter="onContentEnter" @leave="onContentLeave">
      <div :key="contentKey" class="library-content" ref="contentRef">
        <!-- Empty states -->
        <EmptyStates v-if="emptyStateType" :type="emptyStateType" />

        <!-- Album/Artist card browse -->
        <BrowseCards
          v-else-if="showCardView"
          :cards="browseCards"
          :type="displayMode as 'albums' | 'artists'"
          @card-click="onCardClick"
        />

        <!-- 歌曲列表 / 网格（右键菜单的触发区） -->
        <ContextMenu>
          <ContextMenuTrigger as-child class="select-text" @contextmenu="guardListContextMenu">
            <!-- List view (SongTable 内部按 songs.length > 100 自动切换虚拟滚动) -->
            <SongTable
              v-if="viewMode === 'list'"
              :songs="displayedSongs"
              :current-song-id="currentSong?.id"
              :is-playing="isPlaying"
              :liked-ids="likedIds"
              @song-click="onSongClick"
              @song-menu="onSongMenu"
              @toggle-like="handleToggleLike"
            />

            <!-- Grid view -->
            <SongGrid
              v-else
              :songs="displayedSongs"
              :current-song-id="currentSong?.id"
              :is-playing="isPlaying"
              @song-click="onSongClick"
              @song-menu="onSongMenu"
            />
          </ContextMenuTrigger>

          <!-- Song context menu (add to playlist / remove) -->
          <ContextMenuContent>
            <ContextMenuLabel>{{ t('library.addToPlaylist') }}</ContextMenuLabel>
            <ContextMenuItem
              v-for="pl in playlists"
              :key="pl.id"
              @select="handleAddToPlaylist(pl.id)"
            >
              {{ pl.name }}
            </ContextMenuItem>
            <template v-if="activePlaylistId">
              <ContextMenuSeparator />
              <ContextMenuItem @select="handleRemoveFromPlaylist">
                {{ t('library.removeFromPlaylist') }}
              </ContextMenuItem>
            </template>
            <ContextMenuSeparator />
            <ContextMenuItem @select="handleRenameSong">
              {{ t('library.rename') }}
            </ContextMenuItem>
            <ContextMenuItem @select="handleMatchOnline">
              {{ t('library.matchOnline') }}
            </ContextMenuItem>
          </ContextMenuContent>
        </ContextMenu>

        <RenameDialog
          v-model="showRenameDialog"
          :song="renameSongData"
          @renamed="() => {}"
        />
      </div>
    </Transition>
  </div>
</template>

<style scoped>
.library {
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.library-content {
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
</style>
