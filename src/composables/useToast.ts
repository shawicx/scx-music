import { toast } from 'vue-sonner'

export interface ToastOptions {
  message: string
  type?: 'success' | 'error' | 'warning' | 'info'
  duration?: number
}

/** 默认展示时长（毫秒） */
const DEFAULT_DURATION = 3000

/**
 * Toast 通知封装。展示由主窗口根组件里的 <Toaster />（shadcn-vue sonner）承担，
 * 这里只提供调用入口；通知会堆叠显示，连续触发时不会互相覆盖。
 */
export function useToast() {
  function showToast(options: string | ToastOptions) {
    const config = typeof options === 'string' ? { message: options, type: 'info' as const } : options
    const opts = { duration: config.duration ?? DEFAULT_DURATION }

    switch (config.type || 'info') {
      case 'success':
        toast.success(config.message, opts)
        break
      case 'error':
        toast.error(config.message, opts)
        break
      case 'warning':
        toast.warning(config.message, opts)
        break
      default:
        toast.info(config.message, opts)
    }
  }

  function showSuccess(message: string, duration?: number) {
    showToast({ message, type: 'success', duration })
  }

  function showError(message: string, duration?: number) {
    showToast({ message, type: 'error', duration })
  }

  function showWarning(message: string, duration?: number) {
    showToast({ message, type: 'warning', duration })
  }

  function showInfo(message: string, duration?: number) {
    showToast({ message, type: 'info', duration })
  }

  function hideToast() {
    toast.dismiss()
  }

  return {
    showToast,
    showSuccess,
    showError,
    showWarning,
    showInfo,
    hideToast,
  }
}
