<script setup lang="ts">
import { useAutoUpdate } from '../composables/useAutoUpdate'
import { useI18n } from '../composables/useI18n'
import AppIcon from './common/AppIcon.vue'
import { Button } from './ui/button'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from './ui/dialog'
import { Progress } from './ui/progress'

const { t } = useI18n()
const {
  showDialog,
  updateState,
  newVersion,
  downloadProgress,
  errorMessage,
  dismiss,
  downloadAndInstall,
  restart,
} = useAutoUpdate()

/** 更新提示为强制对话：Esc、点击遮罩、焦点移出都不关闭，只能通过按钮操作 */
function keepOpen(event: Event) {
  event.preventDefault()
}
</script>

<template>
  <Dialog :open="showDialog">
    <DialogContent
      class="sm:max-w-[25rem]"
      :show-close-button="false"
      :aria-describedby="undefined"
      @escape-key-down="keepOpen"
      @pointer-down-outside="keepOpen"
      @focus-outside="keepOpen"
    >
      <DialogHeader>
        <DialogTitle class="flex items-center gap-2">
          <AppIcon icon="mdi-update" :size="18" />
          {{ t('update.available') }}
        </DialogTitle>
      </DialogHeader>

      <template v-if="updateState === 'available'">
        <p>{{ t('update.newVersion', { version: newVersion }) }}</p>
      </template>

      <template v-else-if="updateState === 'downloading'">
        <p class="mb-3">{{ t('update.downloading') }}</p>
        <Progress :model-value="downloadProgress" />
        <p class="text-muted-foreground mt-1 text-center text-xs">{{ downloadProgress }}%</p>
      </template>

      <template v-else-if="updateState === 'ready'">
        <p>{{ t('update.readyDescription') }}</p>
      </template>

      <template v-else-if="updateState === 'error'">
        <p class="text-destructive">{{ errorMessage }}</p>
      </template>

      <DialogFooter>
        <Button v-if="updateState === 'available'" variant="ghost" @click="dismiss">
          {{ t('update.later') }}
        </Button>
        <Button v-if="updateState === 'available'" @click="downloadAndInstall">
          {{ t('update.updateNow') }}
        </Button>

        <Button v-if="updateState === 'downloading'" variant="ghost" @click="dismiss">
          {{ t('update.close') }}
        </Button>

        <Button v-if="updateState === 'ready'" @click="restart">
          {{ t('update.restart') }}
        </Button>

        <template v-if="updateState === 'error'">
          <Button variant="ghost" @click="dismiss">
            {{ t('update.close') }}
          </Button>
          <Button @click="downloadAndInstall">
            {{ t('update.retry') }}
          </Button>
        </template>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
