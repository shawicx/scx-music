<script setup lang="ts">
import { useDesktopLyrics, type GlowStrength } from '../../composables/useDesktopLyrics'
import { useI18n } from '../../composables/useI18n'
import AppIcon from '../common/AppIcon.vue'
import { Button } from '../ui/button'
import { Card } from '../ui/card'
import { Checkbox } from '../ui/checkbox'
import { Label } from '../ui/label'
import { Slider } from '../ui/slider'

const { t } = useI18n()
const {
  config: desktopLyricsConfig,
  locked: desktopLyricsLocked,
  toggle: toggleDesktopLyrics,
  toggleLock: toggleDesktopLyricsLock,
  updateConfig: updateDesktopLyricsConfig,
} = useDesktopLyrics()

const glowOptions: { value: GlowStrength; labelKey: string }[] = [
  { value: 'off', labelKey: 'lyrics.desktopLyrics.glowOff' },
  { value: 'weak', labelKey: 'lyrics.desktopLyrics.glowWeak' },
  { value: 'medium', labelKey: 'lyrics.desktopLyrics.glowMedium' },
  { value: 'strong', labelKey: 'lyrics.desktopLyrics.glowStrong' },
]

async function onDesktopLyricsConfigChange(key: keyof typeof desktopLyricsConfig, value: any) {
  await updateDesktopLyricsConfig(key, value)
}

/** Slider 的值以数组形式收发（单滑块即一个元素） */
function onFontSizeChange(value: number[] | undefined) {
  const fontSize = value?.[0]
  if (fontSize !== undefined) {
    onDesktopLyricsConfigChange('fontSize', fontSize)
  }
}
</script>

<template>
  <Card class="settings-card gap-0">
    <div class="card-header">
      <AppIcon icon="mdi-monitor-eye" :size="18" class="card-icon" />
      <span class="card-title">{{ t('lyrics.desktopLyrics.title') }}</span>
    </div>

    <div class="action-row">
      <Button
        variant="secondary"
        class="bg-primary/12 text-primary hover:bg-primary/20 hover:text-primary"
        @click="toggleDesktopLyrics"
      >
        <AppIcon icon="mdi-monitor-eye" :size="16" />
        {{ t('lyrics.desktopLyrics.toggle') }}
      </Button>
      <div class="lock-option">
        <Checkbox
          id="desktop-lyrics-locked"
          :model-value="desktopLyricsLocked"
          @update:model-value="(v) => toggleDesktopLyricsLock(v === true)"
        />
        <Label for="desktop-lyrics-locked">{{ t('lyrics.desktopLyrics.locked') }}</Label>
      </div>
    </div>

    <div class="desktop-lyrics-row">
      <div class="desktop-lyrics-label">{{ t('lyrics.desktopLyrics.fontSize') }}</div>
      <div class="desktop-lyrics-control slider-row">
        <Slider
          :model-value="[desktopLyricsConfig.fontSize]"
          :min="16"
          :max="64"
          :step="1"
          :aria-label="t('lyrics.desktopLyrics.fontSize')"
          @update:model-value="onFontSizeChange"
        />
        <span class="slider-value num">{{ desktopLyricsConfig.fontSize }}</span>
      </div>
    </div>

    <div class="desktop-lyrics-row">
      <div class="desktop-lyrics-label">{{ t('lyrics.desktopLyrics.colorCurrent') }}</div>
      <div class="desktop-lyrics-control">
        <input
          type="color"
          class="color-input"
          :value="desktopLyricsConfig.colorCurrent.startsWith('#') ? desktopLyricsConfig.colorCurrent : '#FFFFFF'"
          @input="(e) => onDesktopLyricsConfigChange('colorCurrent', (e.target as HTMLInputElement).value)"
        />
      </div>
    </div>

    <div class="desktop-lyrics-row">
      <div class="desktop-lyrics-label">{{ t('lyrics.desktopLyrics.colorNext') }}</div>
      <div class="desktop-lyrics-control">
        <input
          type="color"
          class="color-input"
          :value="desktopLyricsConfig.colorNext.startsWith('#') ? desktopLyricsConfig.colorNext : '#FFFFFF'"
          @input="(e) => onDesktopLyricsConfigChange('colorNext', (e.target as HTMLInputElement).value)"
        />
      </div>
    </div>

    <div class="desktop-lyrics-row">
      <div class="desktop-lyrics-label">{{ t('lyrics.desktopLyrics.glow') }}</div>
      <div class="mode-toggle desktop-lyrics-control">
        <button
          v-for="opt in glowOptions"
          :key="opt.value"
          :class="['mode-button', { active: desktopLyricsConfig.glowStrength === opt.value }]"
          @click="onDesktopLyricsConfigChange('glowStrength', opt.value)"
        >
          <span class="mode-label">{{ t(opt.labelKey) }}</span>
        </button>
      </div>
    </div>

    <div class="desktop-lyrics-hint">{{ t('lyrics.desktopLyrics.lockHint') }}</div>
  </Card>
</template>

<style src="../../styles/settings-card.css"></style>
<style scoped>
.lock-option {
  display: flex;
  align-items: center;
  gap: 8px;
}

.desktop-lyrics-row {
  display: flex;
  align-items: center;
  gap: 16px;
  margin-top: 16px;
}

.desktop-lyrics-label {
  flex: 0 0 120px;
  font-size: var(--text-sm);
  color: var(--text-2);
}

.desktop-lyrics-control {
  flex: 1;
  min-width: 0;
}

.slider-row {
  display: flex;
  align-items: center;
  gap: 10px;
}

/* 取值显示：替代原滑杆拖动时才出现的数值气泡 */
.slider-value {
  flex: 0 0 2em;
  text-align: right;
  font-size: var(--text-sm);
  color: var(--text-2);
}

/* 发光强度分段控件不随 .desktop-lyrics-control 的 flex:1 拉伸整行 */
.mode-toggle.desktop-lyrics-control {
  flex: 0 0 auto;
}

.color-input {
  width: 48px;
  height: 32px;
  padding: 0;
  border: 1px solid var(--hairline);
  border-radius: 8px;
  background: transparent;
  cursor: pointer;
}

.color-input::-webkit-color-swatch-wrapper {
  padding: 2px;
}

.color-input::-webkit-color-swatch {
  border: none;
  border-radius: 6px;
}

.desktop-lyrics-hint {
  margin-top: 16px;
  font-size: var(--text-sm);
  color: var(--text-2);
  line-height: 1.5;
}
</style>
