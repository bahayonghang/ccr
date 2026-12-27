import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useRef, useState } from 'react'
import { logger } from '@/utils/logger'
import { isTauriRuntime } from '@/utils/tauriRuntime'
import { createEventBatcher } from './eventBatcher'
import { subscribeMonitoring } from './monitoring-listeners'
import { mergeBatch, normalizeLoggerEntry, normalizeMonitoringEntry } from './monitoring-normalize'
import {
  DEFAULT_INITIAL_COUNT,
  DEFAULT_MAX_ENTRIES,
  type MonitoringEntry,
  type MonitoringTokenStats,
} from './monitoring-types'
import { fetchMonitoringFeedSnapshot, monitoringKeys } from './queries'

interface MonitoringFeedOptions {
  initialCount?: number
  maxEntries?: number
}

const feedKey = monitoringKeys.feed()

export function useMonitoringFeed(options: MonitoringFeedOptions = {}) {
  const { initialCount = DEFAULT_INITIAL_COUNT, maxEntries = DEFAULT_MAX_ENTRIES } = options
  const queryClient = useQueryClient()
  const [listening, setListening] = useState(!isTauriRuntime())
  const [tokenStats, setTokenStats] = useState<MonitoringTokenStats | null>(null)
  const session = useRef<{ stop: () => void; discard: () => void; reconnect: () => void } | null>(null)
  const maxEntriesRef = useRef(maxEntries)
  useEffect(() => {
    maxEntriesRef.current = maxEntries
  }, [maxEntries])

  const { data, isError, isFetching, refetch } = useQuery({
    queryKey: feedKey,
    // 先接入实时事件再拉取一次快照，避免首次挂载同时自动请求和手动刷新。
    enabled: false,
    staleTime: Infinity,
    queryFn: async () => {
      const raw = await fetchMonitoringFeedSnapshot(initialCount)
      const incoming = raw.map(normalizeMonitoringEntry).filter((entry): entry is MonitoringEntry => entry !== null)
      // 读取要在 await 之后：请求期间批量提交的事件也属于这次合并的底表。
      return mergeBatch(queryClient.getQueryData<MonitoringEntry[]>(feedKey), incoming, maxEntriesRef.current)
    },
  })

  const stop = useCallback(() => {
    session.current?.stop()
    session.current = null
  }, [])

  const start = useCallback(() => {
    if (session.current) return
    const append = (batch: MonitoringEntry[]) => {
      if (!batch.length) return
      queryClient.setQueryData<MonitoringEntry[]>(feedKey, prev => mergeBatch(prev, batch, maxEntriesRef.current))
    }
    const entries = createEventBatcher(append)
    const stats = createEventBatcher<MonitoringTokenStats>(batch => setTokenStats(batch[batch.length - 1]))
    append(logger.getHistory().map(normalizeLoggerEntry))
    const unsubscribe = logger.subscribe(entry => entries.push(normalizeLoggerEntry(entry)))
    const connect = () => subscribeMonitoring({ entry: entries.push, stats: stats.push, connected: setListening })
    let native = isTauriRuntime() ? connect() : null
    session.current = {
      stop() {
        // 暂停只作废这次快照，不把已经收到的实时事件回滚到请求前。
        void queryClient.cancelQueries({ queryKey: feedKey, exact: true }, { revert: false })
        native?.dispose()
        unsubscribe()
        entries.dispose()
        stats.dispose()
      },
      discard: entries.discard,
      reconnect() {
        if (!native?.failed) return
        native.dispose()
        native = connect()
      },
    }
    void refetch()
  }, [queryClient, refetch])

  useEffect(() => {
    start()
    return stop
  }, [start, stop])

  const clearLogs = useCallback(() => {
    session.current?.discard()
    void queryClient.cancelQueries({ queryKey: feedKey, exact: true })
    queryClient.setQueryData<MonitoringEntry[]>(feedKey, [])
  }, [queryClient])

  const refresh = useCallback(() => {
    session.current?.reconnect()
    return refetch()
  }, [refetch])

  return {
    isConnected: listening && !isError,
    isFetching,
    logs: data ?? [],
    tokenStats,
    clearLogs,
    refresh,
    pause: stop,
    resume: start,
  }
}
