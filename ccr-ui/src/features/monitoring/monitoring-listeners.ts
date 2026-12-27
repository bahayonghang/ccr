import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { MONITORING_EVENT_NAME, type MonitoringEntry, type MonitoringTokenStats } from './monitoring-types'
import { normalizeMonitoringEntry } from './monitoring-normalize'

interface FeedHandlers {
  entry: (entry: MonitoringEntry) => void
  stats: (stats: MonitoringTokenStats) => void
  connected: (ready: boolean) => void
}

/** Own one generation of native listeners, including registrations still in flight. */
export function subscribeMonitoring(handlers: FeedHandlers) {
  const registered: UnlistenFn[] = []
  let active = true
  let failed = false

  const release = async (detach: UnlistenFn) => {
    try {
      await Promise.resolve(detach())
    } catch {
      // 宿主退出时解绑可能失败，旧回调仍由本轮 active 隔离。
    }
  }

  const attach = async <T>(name: string, consume: (payload: T) => void) => {
    try {
      const detach = await listen<T>(name, event => {
        if (active) consume(event.payload)
      })
      if (!active) {
        await release(detach)
        return
      }
      registered.push(detach)
      if (registered.length === 2) handlers.connected(true)
    } catch {
      if (!active) return
      failed = true
      handlers.connected(false)
    }
  }

  void attach<unknown>(MONITORING_EVENT_NAME, payload => {
    const entry = normalizeMonitoringEntry(payload)
    if (entry) handlers.entry(entry)
  })
  void attach<MonitoringTokenStats>('token-stats', handlers.stats)

  return {
    get failed() { return failed },
    dispose() {
      active = false
      for (const detach of registered) void release(detach)
    },
  }
}
