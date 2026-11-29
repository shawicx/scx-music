<script setup lang="ts">
import { ref, onUnmounted } from 'vue'
import { formatCombo, buildComboFromEvent, detectPlatform } from '../../utils/keycode'
import { useI18n } from '../../composables/useI18n'
import AppIcon from '../common/AppIcon.vue'
import { Button } from '../ui/button'
import { Switch } from '../ui/switch'
import { Tooltip, TooltipContent, TooltipTrigger } from '../ui/tooltip'

interface Props {
  actionId: string
  actionLabel: string
  combo: string
  enabled: boolean
}

const props = defineProps<Props>()
const emit = defineEmits<{
  rebind: [actionId: string, newCombo: string]
  toggleEnabled: [actionId: string, enabled: boolean]
}>()

const { t } = useI18n()
const platform = detectPlatform()

const isCapturing = ref(false)
const capturedCombo = ref('')

function startCapture() {
  isCapturing.value = true
  capturedCombo.value = ''
  window.addEventListener('keydown', handleKey, true)
}

function stopCapture() {
  isCapturing.value = false
  capturedCombo.value = ''
  window.removeEventListener('keydown', handleKey, true)
}

function handleKey(e: KeyboardEvent) {
  e.preventDefault()
  e.stopPropagation()

  if (e.key === 'Escape') {
    stopCapture()
    return
  }

  const combo = buildComboFromEvent(e)
  if (!combo) return  // modifier-only press, wait for full combo

  // Capture complete: keep capture mode to show preview + save button, but stop listening
  capturedCombo.value = combo
  window.removeEventListener('keydown', handleKey, true)
}

onUnmounted(stopCapture)

function onSave() {
  if (!capturedCombo.value) return
  emit('rebind', props.actionId, capturedCombo.value)
  stopCapture()
}

function onClearBinding() {
  emit('rebind', props.actionId, '')
  stopCapture()
}

function onToggleEnabled() {
  emit('toggleEnabled', props.actionId, !props.enabled)
}
</script>

<template>
  <div class="shortcut-row">
    <Tooltip>
      <TooltipTrigger as-child>
        <span class="shortcut-icon">
          <AppIcon icon="mdi-keyboard-outline" :size="18" />
        </span>
      </TooltipTrigger>
      <TooltipContent side="top" class="scx-tip">
        {{ actionId }}
      </TooltipContent>
    </Tooltip>

    <div class="shortcut-text">
      <div class="shortcut-name">{{ actionLabel }}</div>
      <div v-if="combo" class="shortcut-combo">
        {{ formatCombo(combo, platform) }}
      </div>
      <div v-else class="shortcut-unbound">
        {{ t('settings.shortcuts.notBound') }}
      </div>
    </div>

    <div class="shortcut-actions">
      <Switch
        size="sm"
        :model-value="enabled"
        :aria-label="actionLabel"
        @update:model-value="onToggleEnabled"
      />

      <!-- Default state: Rebind / Clear buttons -->
      <template v-if="!isCapturing">
        <Button variant="ghost" size="sm" @click="startCapture">
          {{ t('settings.shortcuts.rebind') }}
        </Button>
        <Button
          v-if="combo"
          variant="ghost"
          size="sm"
          class="text-destructive hover:bg-destructive/10 hover:text-destructive"
          @click="onClearBinding"
        >
          {{ t('settings.shortcuts.clear') }}
        </Button>
      </template>

      <!-- Capture state: prompt / preview + save + cancel -->
      <template v-else>
        <span v-if="!capturedCombo" class="capture-hint">
          {{ t('settings.shortcuts.capture.placeholder') }}
        </span>
        <template v-else>
          <span class="capture-preview">
            {{ formatCombo(capturedCombo, platform) }}
          </span>
          <Button variant="ghost" size="sm" class="text-primary hover:bg-primary/10 hover:text-primary" @click="onSave">
            {{ t('settings.shortcuts.capture.save') }}
          </Button>
        </template>
        <Button variant="ghost" size="sm" @click="stopCapture">
          {{ t('settings.shortcuts.capture.cancel') }}
        </Button>
      </template>
    </div>
  </div>
</template>

<style scoped>
.shortcut-row {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 6px 8px;
}

.shortcut-icon {
  display: inline-flex;
  flex-shrink: 0;
  color: var(--text-2);
}

.shortcut-text {
  flex: 1;
  min-width: 0;
}

.shortcut-name {
  font-size: 16px;
  line-height: 1.5;
  color: var(--text-1);
}

.shortcut-combo {
  font-family: ui-monospace, SFMono-Regular, monospace;
  font-size: 14px;
  line-height: 1.2;
  color: var(--text-2);
}

.shortcut-unbound {
  font-size: 14px;
  line-height: 1.2;
  color: var(--text-3);
}

.shortcut-actions {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  gap: 8px;
}

/* 捕获中：等待按键的提示 / 捕获到的组合键预览 */
.capture-hint,
.capture-preview {
  font-size: var(--text-lg);
  white-space: nowrap;
}

.capture-hint {
  color: #fb8c00;
}

.capture-preview {
  font-weight: 700;
  color: var(--text-1);
}
</style>
