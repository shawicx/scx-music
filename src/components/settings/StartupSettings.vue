<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { useStartupOptions } from '../../composables/useStartupOptions'
import { useToast } from '../../composables/useToast'
import { useI18n } from '../../composables/useI18n'
import AppIcon from '../common/AppIcon.vue'
import { Card } from '../ui/card'
import { Separator } from '../ui/separator'
import { Spinner } from '../ui/spinner'
import { Switch } from '../ui/switch'

const { t } = useI18n()
const { getAutostart, setAutostart, isRestoreEnabled, setRestoreEnabled } = useStartupOptions()
const { showSuccess, showError } = useToast()

const autostart = ref(false)
const restorePlayback = ref(false)
const loading = ref(true)

onMounted(async () => {
  try {
    // 自启读系统真实状态；恢复播放读 settings
    const [autoVal, restoreVal] = await Promise.all([getAutostart(), isRestoreEnabled()])
    autostart.value = autoVal
    restorePlayback.value = restoreVal
  } catch (e) {
    console.warn('[startup settings] load failed:', e)
  } finally {
    loading.value = false
  }
})

async function onAutostartChange(enabled: boolean) {
  const prev = autostart.value
  autostart.value = enabled
  try {
    await setAutostart(enabled)
    showSuccess(t('settings.autostartUpdated'))
  } catch (e) {
    autostart.value = prev // 回滚
    showError(t('settings.autostartEnableFailed'))
    console.error('[startup settings] set autostart failed:', e)
  }
}

async function onRestoreChange(enabled: boolean) {
  const prev = restorePlayback.value
  restorePlayback.value = enabled
  try {
    await setRestoreEnabled(enabled)
  } catch (e) {
    restorePlayback.value = prev // 回滚
    console.error('[startup settings] set restore failed:', e)
  }
}
</script>

<template>
  <Card class="settings-card gap-0">
    <div class="card-header">
      <AppIcon icon="mdi-power" :size="18" class="card-icon" />
      <span class="card-title">{{ t('settings.startupTitle') }}</span>
    </div>

    <div class="switch-row">
      <div class="switch-text">
        <div class="switch-label">{{ t('settings.autostart') }}</div>
        <div class="switch-desc">{{ t('settings.autostartDesc') }}</div>
      </div>
      <Spinner v-if="loading" class="switch-spinner" />
      <Switch
        v-else
        :model-value="autostart"
        :aria-label="t('settings.autostart')"
        @update:model-value="onAutostartChange"
      />
    </div>

    <Separator />

    <div class="switch-row">
      <div class="switch-text">
        <div class="switch-label">{{ t('settings.restorePlayback') }}</div>
        <div class="switch-desc">{{ t('settings.restorePlaybackDesc') }}</div>
      </div>
      <Spinner v-if="loading" class="switch-spinner" />
      <Switch
        v-else
        :model-value="restorePlayback"
        :aria-label="t('settings.restorePlayback')"
        @update:model-value="onRestoreChange"
      />
    </div>
  </Card>
</template>

<style src="../../styles/settings-card.css"></style>
<style scoped>
.switch-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 10px 0;
}

.switch-text {
  flex: 1;
  min-width: 0;
}

.switch-label {
  font-size: var(--text-md);
  font-weight: 500;
  color: var(--text-1);
}

.switch-desc {
  font-size: var(--text-xs);
  color: var(--text-2);
  margin-top: 2px;
}

/* 读取设置期间用指示器占位，开关位置保持稳定 */
.switch-spinner {
  color: var(--text-3);
}
</style>
