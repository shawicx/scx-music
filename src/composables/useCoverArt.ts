import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invokeCommand } from '../utils/errorHandler'

/**
 * 专辑封面加载（方案 A：IPC raw bytes → Blob URL）。
 *
 * 模块级单例缓存：songId → objectURL，LRU 上限 50 张（淘汰时 revoke）。
 * 失败/无封面静默返回 null（封面缺失是正常态，不是错误，不弹 toast）。
 *
 * 后端在无内嵌封面时会在线匹配（iTunes）再返回，所以首次可能要等几秒；
 * 结果写入后端文件缓存，之后都是即时命中。
 */

const MAX_CACHE = 50
const urlCache = new Map<string, string>() // Map 迭代序 = 插入序，首位即最旧
const inflight = new Map<string, Promise<string | null>>()

/** 魔数嗅探图片 MIME（后端 raw bytes 不带 mime）。 */
export function sniffImageMime(bytes: Uint8Array): string {
  if (bytes.length >= 4 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47) {
    return 'image/png'
  }
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return 'image/jpeg'
  }
  if (bytes.length >= 4 && bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46) {
    return 'image/gif'
  }
  if (
    bytes.length >= 12 &&
    bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46 &&
    bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50
  ) {
    return 'image/webp'
  }
  return 'image/jpeg'
}

/**
 * 后端写入新封面（在线匹配成功 / 手动重新匹配）后广播的事件（payload: songId）。
 * useLyrics 的 `lyrics:refreshed` 同款：各窗口实例收到后各自重读（命中后端文件缓存，无网络）。
 */
export const COVER_UPDATED_EVENT = 'cover:updated'

/** 每次封面更新自增；已挂载的 CoverArt 据此对同一 songId 重取。 */
export const coverTick = ref(0)

/** 作废某歌曲的 blob URL：下次 getCoverUrl 重新向后端取。 */
function invalidateCover(songId: string) {
  const old = urlCache.get(songId)
  if (old) URL.revokeObjectURL(old)
  urlCache.delete(songId)
  coverTick.value++
}

let listenerSetup: Promise<void> | null = null

/** 幂等注册 cover:updated 监听（首次取封面时触发）。 */
function setupCoverListener() {
  if (listenerSetup) return
  listenerSetup = listen<string>(COVER_UPDATED_EVENT, (e) => invalidateCover(e.payload)).then(
    () => {},
    (err) => console.error('[useCoverArt] listen cover:updated failed:', err),
  )
}

/**
 * 获取封面 blob URL。无封面/失败返回 null。
 * `priority`：当前播放歌曲传 true，后端让其在线查询走前台通道，不排在曲库网格的批量请求后面。
 */
export function getCoverUrl(songId: string, priority = false): Promise<string | null> {
  setupCoverListener()
  const cached = urlCache.get(songId)
  if (cached) {
    // LRU touch：删掉重插，移到最新端
    urlCache.delete(songId)
    urlCache.set(songId, cached)
    return Promise.resolve(cached)
  }

  const existing = inflight.get(songId)
  if (existing) return existing

  const task = (async () => {
    try {
      // raw 响应的形态取决于 IPC 通道：自定义协议通道给 ArrayBuffer；postMessage 回退通道
      // （CSP 未放行 ipc: 时会走它）给数字数组——空 body 是 `[]`，没有 byteLength，不能直接比。
      // 先统一成 Uint8Array 再判空
      const buf = await invokeCommand<ArrayBuffer | number[]>('get_song_cover', { songId, priority })
      if (!buf) return null
      const bytes = new Uint8Array(buf)
      if (bytes.byteLength === 0) return null
      const blob = new Blob([bytes], { type: sniffImageMime(bytes) })
      const url = URL.createObjectURL(blob)
      urlCache.set(songId, url)
      if (urlCache.size > MAX_CACHE) {
        const oldest = urlCache.keys().next().value
        if (oldest !== undefined && oldest !== songId) {
          const oldUrl = urlCache.get(oldest)
          urlCache.delete(oldest)
          if (oldUrl) URL.revokeObjectURL(oldUrl)
        }
      }
      return url
    } catch {
      return null
    } finally {
      inflight.delete(songId)
    }
  })()
  inflight.set(songId, task)
  return task
}

/** `refresh_song_cover` 的返回值。 */
export interface CoverRefreshResult {
  found: boolean
  /** 本次回写进库的专辑名（歌曲原本就有专辑时为 null）。 */
  album: string | null
}

/**
 * 手动重新匹配封面/专辑：跳过缓存，在线优先、内嵌兜底。
 * 后端完成后会广播 cover:updated；事件可能早于本次 invoke 返回，这里再作废一次兜底
 * （多出的重取命中 inflight 去重，不会多发 IPC）。
 */
export async function refreshSongCover(songId: string): Promise<CoverRefreshResult> {
  const result = await invokeCommand<CoverRefreshResult>('refresh_song_cover', { songId })
  invalidateCover(songId)
  return result
}

/** 清空前端 URL 缓存并 revoke（清理后端封面缓存后调用，强制重新提取）。 */
export function evictCoverUrlCache(): void {
  for (const url of urlCache.values()) URL.revokeObjectURL(url)
  urlCache.clear()
}

export function useCoverArt() {
  return { getCoverUrl, evictCoverUrlCache }
}
