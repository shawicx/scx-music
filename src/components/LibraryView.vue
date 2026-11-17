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
import SortMenu from './library/SortMenu.vue'
import RenameDialog from './library/RenameDialog.vue'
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

// Add to playlist menu
const songMenu = ref<{ show: boolean; x: number; y: number; songId: string }>({
  show: false, x: 0, y: 0, songId: '',
})

const showRenameDialog = ref(false)
const renameSongData = ref<Song | null>(null)

function openSongMenu(e: MouseEvent, songId: string) {
  e.preventDefault()
  songMenu.value = { show: true, x: e.clientX, y: e.clientY, songId }
}

function handleAddToPlaylist(playlistId: string) {
  addSongToPlaylist(playlistId, songMenu.value.songId)
  songMenu.value.show = false
}

function handleRemoveFromPlaylist() {
  const pid = activePlaylistId.value
  if (pid) {
    removeSongFromPlaylist(pid, songMenu.value.songId)
  }
  songMenu.value.show = false
}

function handleRenameSong() {
  const song = displayedSongs.value.find((s) => s.id === songMenu.value.songId)
  if (song) {
    renameSongData.value = song
    showRenameDialog.value = true
  }
  songMenu.value.show = false
}

// Sort menu
const sortMenu = ref<{ show: boolean; x: number; y: number }>({
  show: false, x: 0, y: 0,
})

function openSortMenu(e: MouseEvent) {
  e.preventDefault()
  sortMenu.value = { show: true, x: e.clientX, y: e.clientY }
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
  sortMenu.value.show = false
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
      @open-sort-menu="openSortMenu"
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

        <!-- List view (SongTable 内部按 songs.length > 100 自动切换虚拟滚动) -->
        <SongTable
          v-if="viewMode === 'list'"
          :songs="displayedSongs"
          :current-song-id="currentSong?.id"
          :is-playing="isPlaying"
          :liked-ids="likedIds"
          @song-click="onSongClick"
          @song-menu="openSongMenu"
          @toggle-like="handleToggleLike"
        />

        <!-- Grid view -->
        <SongGrid
          v-else
          :songs="displayedSongs"
          :current-song-id="currentSong?.id"
          :is-playing="isPlaying"
          @song-click="onSongClick"
          @song-menu="openSongMenu"
        />

        <!-- Song context menu (add to playlist / remove) -->
        <v-menu
          v-model="songMenu.show"
          :target="[songMenu.x, songMenu.y]"
          :close-on-content-click="true"
        >
          <v-list density="compact" min-width="160">
            <v-list-subheader>{{ t('library.addToPlaylist') }}</v-list-subheader>
            <v-list-item
              v-for="pl in playlists"
              :key="pl.id"
              :title="pl.name"
              @click="handleAddToPlaylist(pl.id)"
            />
            <v-divider v-if="activePlaylistId" />
            <v-list-item
              v-if="activePlaylistId"
              :title="t('library.removeFromPlaylist')"
              @click="handleRemoveFromPlaylist"
            />
            <v-divider />
            <v-list-item
              :title="t('library.rename')"
              @click="handleRenameSong"
            />
          </v-list>
        </v-menu>

        <!-- Sort menu -->
        <SortMenu
          :show="sortMenu.show"
          :x="sortMenu.x"
          :y="sortMenu.y"
          :sort-by="sortBy"
          :sort-order="sortOrder"
          @update:show="sortMenu.show = $event"
          @sort="handleSortBy"
        />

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
