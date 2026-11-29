<script setup lang="ts">
import { ref, watch } from 'vue'
import type { Song } from '../../types'
import { useLibraryStore } from '../../stores/library'
import { useI18n } from '../../composables/useI18n'
import { Button } from '../ui/button'
import { Dialog, DialogClose, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '../ui/dialog'
import { Input } from '../ui/input'
import { Label } from '../ui/label'
import { Spinner } from '../ui/spinner'

const props = defineProps<{
  modelValue: boolean
  song: Song | null
}>()

const emit = defineEmits<{
  'update:modelValue': [value: boolean]
  'renamed': []
}>()

const { t } = useI18n()
const libraryStore = useLibraryStore()

const title = ref('')
const artist = ref('')
const album = ref('')
const loading = ref(false)
const error = ref('')

watch(() => props.modelValue, (open) => {
  if (open && props.song) {
    title.value = props.song.title
    artist.value = props.song.artist
    album.value = props.song.album
    error.value = ''
    loading.value = false
  }
})

async function handleRename() {
  const trimmed = title.value.trim()
  if (!trimmed) return
  if (!props.song) return

  loading.value = true
  error.value = ''

  try {
    await libraryStore.renameSong(
      props.song.id,
      trimmed,
      artist.value.trim() || undefined,
      album.value.trim() || undefined,
    )
    emit('update:modelValue', false)
    emit('renamed')
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    loading.value = false
  }
}
</script>

<template>
  <Dialog :open="modelValue" @update:open="emit('update:modelValue', $event)">
    <DialogContent class="sm:max-w-[25rem]" :show-close-button="false" :aria-describedby="undefined">
      <DialogHeader>
        <DialogTitle>{{ t('library.rename') }}</DialogTitle>
      </DialogHeader>
      <div class="grid gap-4">
        <div class="grid gap-2">
          <Label for="rename-title">{{ t('library.title') }}</Label>
          <Input id="rename-title" v-model="title" :disabled="loading" @keyup.enter="handleRename" />
        </div>
        <div class="grid gap-2">
          <Label for="rename-artist">{{ t('library.artist') }}</Label>
          <Input id="rename-artist" v-model="artist" :disabled="loading" />
        </div>
        <div class="grid gap-2">
          <Label for="rename-album">{{ t('library.album') }}</Label>
          <Input id="rename-album" v-model="album" :disabled="loading" />
        </div>
        <p v-if="error" class="text-destructive">{{ error }}</p>
      </div>
      <DialogFooter>
        <DialogClose as-child>
          <Button variant="ghost" :disabled="loading">{{ t('common.cancel') }}</Button>
        </DialogClose>
        <Button :disabled="loading || !title.trim()" @click="handleRename">
          <Spinner v-if="loading" />
          {{ t('common.confirm') }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
