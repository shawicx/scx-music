<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { useLibraryStore } from '../../stores/library'
import { useToast } from '../../composables/useToast'
import { useI18n } from '../../composables/useI18n'
import { useImportExport } from '../../composables/useImportExport'
import { useCache } from '../../composables/useCache'
import { formatFileSize } from '../../utils/format'
import AppIcon from '../common/AppIcon.vue'
import { Button } from '../ui/button'
import { Card } from '../ui/card'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../ui/dialog'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../ui/select'
import { Separator } from '../ui/separator'
import { Spinner } from '../ui/spinner'

const { t } = useI18n()
const toast = useToast()
const libraryStore = useLibraryStore()
const { exportBackup, importBackup, exportSettings, importSettings } = useImportExport()

const {
  lyricsStats,
  historyStats,
  coverStats,
  loading,
  loadStats,
  clearLyricsCache,
  clearOrphanLyrics,
  clearPlayHistory,
  clearCoverCache,
} = useCache()

type RetentionOption = '30d' | '90d' | '1y' | 'all'
const historyRetention = ref<RetentionOption>('30d')

// 统一确认对话框（复用于歌词缓存与播放历史清理）
const cacheConfirm = ref<{
  open: boolean
  bodyKey: string
  params: Record<string, unknown>
  action: (() => Promise<void>) | null
}>({
  open: false,
  bodyKey: '',
  params: {},
  action: null,
})

// 选项标签预解析（随语言切换更新）
const retentionOptions = computed(() => [
  { value: '30d' as RetentionOption, title: t('settings.cacheManagement.playHistory.retentionOptions.30d') },
  { value: '90d' as RetentionOption, title: t('settings.cacheManagement.playHistory.retentionOptions.90d') },
  { value: '1y' as RetentionOption, title: t('settings.cacheManagement.playHistory.retentionOptions.1y') },
  { value: 'all' as RetentionOption, title: t('settings.cacheManagement.playHistory.retentionOptions.all') },
])

onMounted(loadStats)

/** 将 retention 选项转为 beforeDays（all → undefined = 全部清空）。 */
function retentionToBeforeDays(opt: RetentionOption): number | undefined {
  if (opt === 'all') return undefined
  if (opt === '1y') return 365
  return Number(opt) // '30d'/'90d' → 30/90
}

function openLyricsConfirm() {
  const count = lyricsStats.value?.total ?? 0
  cacheConfirm.value = {
    open: true,
    bodyKey: 'settings.cacheManagement.confirm.lyricsBody',
    params: { count },
    action: clearLyricsCache,
  }
}

function openHistoryConfirm() {
  const beforeDays = retentionToBeforeDays(historyRetention.value)
  const scope =
    historyRetention.value === 'all'
      ? t('settings.cacheManagement.playHistory.retentionOptions.all')
      : historyRetention.value
  cacheConfirm.value = {
    open: true,
    bodyKey: 'settings.cacheManagement.confirm.historyBody',
    params: { scope },
    action: () => clearPlayHistory(beforeDays),
  }
}

function openCoverConfirm() {
  const count = coverStats.value?.total ?? 0
  cacheConfirm.value = {
    open: true,
    bodyKey: 'settings.cacheManagement.confirm.coverBody',
    params: { count },
    action: clearCoverCache,
  }
}

async function confirmCacheAction() {
  const action = cacheConfirm.value.action
  cacheConfirm.value.open = false
  cacheConfirm.value.action = null
  if (action) await action()
}

const showRestoreDialog = ref(false)
const restoreFilePath = ref('')
const restoreStrategy = ref<'replace' | 'merge'>('replace')
const isBackupLoading = ref(false)

async function handleExportBackup() {
  isBackupLoading.value = true
  try {
    await exportBackup()
  } finally {
    isBackupLoading.value = false
  }
}

async function handleRestoreBackup() {
  try {
    const { open } = await import('@tauri-apps/plugin-dialog')
    const selected = await open({
      multiple: false,
      filters: [{ name: 'JSON', extensions: ['json'] }],
    })
    if (!selected) return
    restoreFilePath.value = selected
    restoreStrategy.value = 'replace'
    showRestoreDialog.value = true
  } catch {
    toast.showToast(t('toast.backupImportFailed'))
  }
}

async function confirmRestore() {
  showRestoreDialog.value = false
  isBackupLoading.value = true
  try {
    const result = await importBackup(restoreFilePath.value, restoreStrategy.value)
    if (result) {
      await libraryStore.loadFromDb()
    }
  } finally {
    isBackupLoading.value = false
  }
}
</script>

<template>
  <Card class="settings-card gap-0">
    <div class="card-header">
      <AppIcon icon="mdi-database" :size="18" class="card-icon" />
      <span class="card-title">{{ t('settings.dataManagement') }}</span>
    </div>
    <div class="action-row">
      <Button variant="outline" :disabled="isBackupLoading" @click="handleExportBackup">
        <Spinner v-if="isBackupLoading" />
        <AppIcon v-else icon="mdi-upload" :size="16" />
        {{ t('settings.backupLibrary') }}
      </Button>
      <Button variant="outline" :disabled="isBackupLoading" @click="handleRestoreBackup">
        <Spinner v-if="isBackupLoading" />
        <AppIcon v-else icon="mdi-download" :size="16" />
        {{ t('settings.restoreLibrary') }}
      </Button>
    </div>
  </Card>

  <Card class="settings-card gap-0">
    <div class="card-header">
      <AppIcon icon="mdi-cog-transfer" :size="18" class="card-icon" />
      <span class="card-title">{{ t('settings.settingsTransfer') }}</span>
    </div>
    <div class="action-row">
      <Button variant="outline" @click="exportSettings">
        <AppIcon icon="mdi-upload" :size="16" />
        {{ t('settings.exportSettingsBtn') }}
      </Button>
      <Button variant="outline" @click="importSettings">
        <AppIcon icon="mdi-download" :size="16" />
        {{ t('settings.importSettingsBtn') }}
      </Button>
    </div>
  </Card>

  <Card class="settings-card gap-0">
    <div class="card-header">
      <AppIcon icon="mdi-broom" :size="18" class="card-icon" />
      <span class="card-title">{{ t('settings.cacheManagement.title') }}</span>
    </div>

    <div class="cache-item">
      <div class="cache-item-info">
        <span class="cache-item-title">{{ t('settings.cacheManagement.lyricsCache.title') }}</span>
        <span class="cache-item-desc">
          {{
            lyricsStats && lyricsStats.total > 0
              ? t('settings.cacheManagement.lyricsCache.desc', {
                  count: lyricsStats.total,
                  size: formatFileSize(lyricsStats.sizeBytes),
                })
              : t('settings.cacheManagement.lyricsCache.empty')
          }}
        </span>
      </div>
      <Button
        variant="outline"
        :disabled="!lyricsStats || lyricsStats.total === 0"
        @click="openLyricsConfirm"
      >
        <Spinner v-if="loading.lyrics" />
        <template v-else>{{ t('settings.cacheManagement.lyricsCache.clearBtn') }}</template>
      </Button>
    </div>

    <Separator />

    <div class="cache-item">
      <div class="cache-item-info">
        <span class="cache-item-title">{{ t('settings.cacheManagement.orphanLyrics.title') }}</span>
        <span class="cache-item-desc">
          {{
            lyricsStats && lyricsStats.orphanCount > 0
              ? t('settings.cacheManagement.orphanLyrics.desc', { count: lyricsStats.orphanCount })
              : t('settings.cacheManagement.orphanLyrics.empty')
          }}
        </span>
      </div>
      <Button
        variant="outline"
        :disabled="!lyricsStats || lyricsStats.orphanCount === 0"
        @click="clearOrphanLyrics"
      >
        <Spinner v-if="loading.orphan" />
        <template v-else>{{ t('settings.cacheManagement.orphanLyrics.clearBtn') }}</template>
      </Button>
    </div>

    <Separator />

    <div class="cache-item">
      <div class="cache-item-info">
        <span class="cache-item-title">{{ t('settings.cacheManagement.playHistory.title') }}</span>
        <span class="cache-item-desc">
          {{
            historyStats && historyStats.total > 0
              ? historyStats.oldestAt
                ? t('settings.cacheManagement.playHistory.desc', {
                    count: historyStats.total,
                    date: historyStats.oldestAt.slice(0, 10),
                  })
                : t('settings.cacheManagement.playHistory.descNoDate', { count: historyStats.total })
              : t('settings.cacheManagement.playHistory.empty')
          }}
        </span>
      </div>
      <div class="cache-item-actions">
        <Select v-model="historyRetention">
          <SelectTrigger class="retention-select" :aria-label="t('settings.cacheManagement.playHistory.retention')">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem v-for="opt in retentionOptions" :key="opt.value" :value="opt.value">
              {{ opt.title }}
            </SelectItem>
          </SelectContent>
        </Select>
        <Button variant="outline" :disabled="loading.history" @click="openHistoryConfirm">
          <Spinner v-if="loading.history" />
          <template v-else>{{ t('settings.cacheManagement.playHistory.clearBtn') }}</template>
        </Button>
      </div>
    </div>

    <Separator />

    <div class="cache-item">
      <div class="cache-item-info">
        <span class="cache-item-title">{{ t('settings.cacheManagement.coverCache.title') }}</span>
        <span class="cache-item-desc">
          {{
            coverStats && coverStats.total > 0
              ? t('settings.cacheManagement.coverCache.desc', {
                  count: coverStats.total,
                  size: formatFileSize(coverStats.sizeBytes),
                })
              : t('settings.cacheManagement.coverCache.empty')
          }}
        </span>
      </div>
      <Button
        variant="outline"
        :disabled="!coverStats || coverStats.total === 0"
        @click="openCoverConfirm"
      >
        <Spinner v-if="loading.cover" />
        <template v-else>{{ t('settings.cacheManagement.coverCache.clearBtn') }}</template>
      </Button>
    </div>
  </Card>

  <!-- 恢复曲库：选择覆盖 / 合并 -->
  <Dialog v-model:open="showRestoreDialog">
    <DialogContent class="sm:max-w-[25rem]" :show-close-button="false">
      <DialogHeader>
        <DialogTitle>{{ t('settings.restoreLibrary') }}</DialogTitle>
      </DialogHeader>
      <DialogDescription class="restore-warning">
        {{ t('importExport.replaceWarning') }}
      </DialogDescription>
      <div class="mode-toggle">
        <button
          :class="['mode-button', { active: restoreStrategy === 'replace' }]"
          @click="restoreStrategy = 'replace'"
        >
          <AppIcon icon="mdi-refresh" :size="16" />
          <span class="mode-label">{{ t('importExport.replaceLabel') }}</span>
        </button>
        <button
          :class="['mode-button', { active: restoreStrategy === 'merge' }]"
          @click="restoreStrategy = 'merge'"
        >
          <AppIcon icon="mdi-merge" :size="16" />
          <span class="mode-label">{{ t('importExport.mergeLabel') }}</span>
        </button>
      </div>
      <DialogFooter>
        <DialogClose as-child>
          <Button variant="ghost">{{ t('common.cancel') }}</Button>
        </DialogClose>
        <Button @click="confirmRestore">{{ t('common.confirm') }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>

  <!-- 清理确认（歌词缓存 / 播放历史 / 封面缓存共用） -->
  <Dialog v-model:open="cacheConfirm.open">
    <DialogContent class="sm:max-w-[26.25rem]" :show-close-button="false">
      <DialogHeader>
        <DialogTitle>{{ t('settings.cacheManagement.confirm.title') }}</DialogTitle>
      </DialogHeader>
      <DialogDescription class="restore-warning">
        {{ t(cacheConfirm.bodyKey, cacheConfirm.params) }}
      </DialogDescription>
      <DialogFooter>
        <DialogClose as-child>
          <Button variant="ghost">{{ t('common.cancel') }}</Button>
        </DialogClose>
        <Button @click="confirmCacheAction">
          {{ t('settings.cacheManagement.confirm.confirmBtn') }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>

<style src="../../styles/settings-card.css"></style>
<style scoped>
.restore-warning {
  font-size: var(--text-sm);
  color: var(--text-2);
  line-height: 1.5;
}
.cache-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 0;
}
.cache-item-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}
.cache-item-title {
  font-size: var(--text-sm);
  font-weight: 500;
}
.cache-item-desc {
  font-size: var(--text-xs);
  color: var(--text-2);
  line-height: 1.4;
}
.cache-item-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}
.retention-select {
  max-width: 140px;
}
</style>
