<script setup lang="ts">
import { useAudioDevice } from '../../composables/useAudioDevice'
import { useI18n } from '../../composables/useI18n'
import AppIcon from '../common/AppIcon.vue'
import { Card } from '../ui/card'

const { t } = useI18n()
const { devices, defaultDeviceName, selectedDevice, selectDevice } = useAudioDevice()
</script>

<template>
  <Card class="settings-card gap-0">
    <div class="card-header">
      <AppIcon icon="mdi-speaker" :size="18" class="card-icon" />
      <span class="card-title">{{ t('settings.outputDevice') }}</span>
    </div>

    <div v-if="devices.length === 0" class="device-empty">{{ t('settings.noDevices') }}</div>
    <div v-else class="device-list">
      <button
        :class="['device-option', { active: selectedDevice === null }]"
        @click="selectDevice(null)"
      >
        <AppIcon icon="mdi-speaker" :size="16" />
        <span class="device-name">{{ t('settings.defaultDevice') }}<span v-if="defaultDeviceName" class="device-sub">（{{ defaultDeviceName }}）</span></span>
      </button>
      <button
        v-for="device in devices"
        :key="device.name"
        :class="['device-option', { active: selectedDevice === device.name }]"
        @click="selectDevice(device.name)"
      >
        <AppIcon :icon="device.isDefault ? 'mdi-star' : 'mdi-speaker'" :size="16" />
        <span class="device-name">{{ device.name }}</span>
      </button>
    </div>
  </Card>
</template>

<style src="../../styles/settings-card.css"></style>
<style scoped>
.device-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.device-option {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 14px;
  border-radius: 8px;
  border: 2px solid transparent;
  background: transparent;
  cursor: pointer;
  transition: border-color 0.2s, background 0.2s;
  color: var(--text-1);
  font-size: var(--text-md);
  text-align: left;
  width: 100%;
}

.device-option:hover {
  background: rgb(var(--accent-rgb) / 0.14);
}

.device-option.active {
  border-color: var(--accent);
  background: rgb(var(--accent-rgb) / 0.14);
}

.device-name {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.device-sub {
  color: var(--text-2);
  font-size: var(--text-xs);
}

.device-empty {
  font-size: var(--text-sm);
  color: var(--text-2);
  text-align: center;
  padding: 16px;
}
</style>
