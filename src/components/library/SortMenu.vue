<script setup lang="ts">
import type { SortBy } from '../../types'
import { useI18n } from '../../composables/useI18n'
import AppIcon from '../common/AppIcon.vue'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '../ui/dropdown-menu'

defineProps<{
  open: boolean
  sortBy: SortBy
  sortOrder: 'asc' | 'desc'
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  sort: [value: SortBy]
}>()

const { t } = useI18n()

const sortOptions = [
  { value: 'default' as const, labelKey: 'library.sortDefault', icon: 'mdi-sort-variant' },
  { value: 'title' as const, labelKey: 'library.sortByTitle', icon: 'mdi-format-title' },
  { value: 'artist' as const, labelKey: 'library.sortByArtist', icon: 'mdi-account-music' },
  { value: 'album' as const, labelKey: 'library.sortByAlbum', icon: 'mdi-album' },
  { value: 'duration' as const, labelKey: 'library.sortByDuration', icon: 'mdi-clock-outline' },
]

function handleSortBy(value: SortBy) {
  emit('sort', value)
}
</script>

<template>
  <DropdownMenu :open="open" @update:open="emit('update:open', $event)">
    <!-- 默认插槽放触发按钮，由调用方提供 -->
    <DropdownMenuTrigger as-child>
      <slot />
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end" class="w-auto min-w-40">
      <DropdownMenuLabel>{{ t('library.sortBy') }}</DropdownMenuLabel>
      <DropdownMenuRadioGroup :model-value="sortBy" @update:model-value="(v) => handleSortBy(v as SortBy)">
        <DropdownMenuRadioItem v-for="option in sortOptions" :key="option.value" :value="option.value">
          <AppIcon :icon="option.icon" :size="16" />
          <span class="flex-1">{{ t(option.labelKey) }}</span>
          <AppIcon
            v-if="sortBy === option.value && option.value !== 'default'"
            :icon="sortOrder === 'asc' ? 'mdi-arrow-up' : 'mdi-arrow-down'"
            :size="14"
          />
        </DropdownMenuRadioItem>
      </DropdownMenuRadioGroup>
    </DropdownMenuContent>
  </DropdownMenu>
</template>
