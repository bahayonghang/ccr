import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import type { ReactNode } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mergeBatch, normalizeMonitoringEntry } from '@/features/monitoring/monitoring-normalize'
import type { MonitoringEntry } from '@/features/monitoring/monitoring-types'
import { monitoringKeys } from '@/features/monitoring/queries'
import { useMonitoringFeed } from '@/features/monitoring/useMonitoringFeed'
import { useMonitoringUsage } from '@/features/monitoring/useMonitoringUsage'

const bridge = vi.hoisted(() => ({
  snapshot: vi.fn<() => Promise<unknown[]>>(),
  legacy: vi.fn<() => Promise<unknown[]>>(),
  capabilities: vi.fn<() => Promise<unknown>>(),
  summary: vi.fn<() => Promise<unknown>>(),
  listen: vi.fn<(name: string, send: (event: { payload: unknown }) => void) => Promise<() => void>>(),
}))
vi.mock('@/api', () => ({
  getMonitoringFeed: bridge.snapshot,
  getRecentEvents: bridge.legacy,
  getUsageCapabilitiesV2: bridge.capabilities,
  getUsageSummaryV2: bridge.summary,
}))
vi.mock('@/utils/tauriRuntime', () => ({ isTauriRuntime: () => true }))
vi.mock('@tauri-apps/api/event', () => ({ listen: bridge.listen }))
vi.mock('@/utils/logger', () => ({ logger: { getHistory: () => [], subscribe: () => vi.fn() } }))

function entry(id: string, ms = 0): MonitoringEntry {
  return normalizeMonitoringEntry({ id, message: id, timestamp: new Date(ms).toISOString() })!
}

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } })
  const hook = renderHook(() => useMonitoringFeed(), {
    wrapper: ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
  })
  const cached = () => client.getQueryData<MonitoringEntry[]>(monitoringKeys.feed())?.map(row => row.message)
  const send = bridge.listen.mock.calls[0][1]
  return { ...hook, cached, send, client }
}

beforeEach(() => {
  bridge.snapshot.mockReset().mockResolvedValue([])
  bridge.legacy.mockReset().mockResolvedValue([])
  bridge.listen.mockReset().mockImplementation(async () => vi.fn<() => void>())
})
afterEach(() => {
  cleanup()
  vi.useRealTimers()
})

describe('monitoring feed', () => {
  it('keeps the first duplicate, stable ties, timestamp offsets and the most recent rows without changing input', () => {
    const base = [entry('old'), entry('existing', 2)]
    const late = { ...entry('late'), timestamp: '1970-01-01T01:00:00.003+01:00' }
    const batch = [late, entry('first', 2), { ...late, id: 'duplicate' }, entry('second', 2), entry('early', 1)]
    expect(mergeBatch(base, batch, 4).map(row => row.id)).toEqual(['existing', 'first', 'second', 'late'])
    expect(base.map(row => row.id)).toEqual(['old', 'existing'])
    expect(mergeBatch(base, [entry('existing', 2)], 500)).toBe(base)
    expect(mergeBatch(undefined, [entry('valid'), { ...entry('bad'), timestamp: '?' }], 500).map(row => row.id)).toEqual(['bad', 'valid'])
  })

  it('retains events committed while a snapshot is outstanding', async () => {
    let finish!: (data: unknown[]) => void
    const pending = new Promise<unknown[]>(resolve => { finish = resolve })
    bridge.snapshot.mockReturnValue(pending)
    const { cached, send, client } = mount()
    send({ payload: entry('live', 2) })
    await waitFor(() => expect(cached()).toEqual(['live']))
    await act(async () => finish([entry('history')]))
    await waitFor(() => expect(client.isFetching()).toBe(0))
    expect(cached()).toEqual(['history', 'live'])
  })

  it('clears pending rows and rejects a late snapshot but still accepts subsequent events', async () => {
    vi.useFakeTimers()
    let finish!: (data: unknown[]) => void
    const pending = new Promise<unknown[]>(resolve => { finish = resolve })
    bridge.snapshot.mockReturnValue(pending)
    const { result, cached, send } = mount()
    send({ payload: entry('queued') })
    act(() => result.current.clearLogs())
    await act(async () => finish([entry('history')]))
    send({ payload: entry('fresh', 1) })
    await act(async () => vi.advanceTimersByTimeAsync(300))
    expect(cached()).toEqual(['fresh'])
  })

  it('detaches a registration that resolves after pause and resume, ignoring its stale callbacks', async () => {
    const detach = vi.fn()
    let finish!: (fn: () => void) => void
    bridge.listen.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const { result, send, cached, unmount } = mount()
    act(() => { result.current.pause(); result.current.resume() })
    await act(async () => finish(detach))
    expect(detach).toHaveBeenCalledTimes(1)
    send({ payload: entry('obsolete') })
    unmount()
    expect(cached()).not.toContain('obsolete')
    expect(detach).toHaveBeenCalledTimes(1)
  })

  it('shows an asynchronous subscription failure and retries on refresh', async () => {
    bridge.listen.mockRejectedValueOnce(new Error('listener timeout'))
    const { result } = mount()
    await waitFor(() => expect(result.current.isConnected).toBe(false))
    await act(async () => { await result.current.refresh() })
    await waitFor(() => expect(result.current.isConnected).toBe(true))
    expect(bridge.listen.mock.calls.filter(([name]) => name === 'app:monitoring')).toHaveLength(2)
  })

  it('does not roll back live events or apply a late snapshot after pause', async () => {
    let finish!: (data: unknown[]) => void
    bridge.snapshot.mockReturnValue(new Promise(resolve => { finish = resolve }))
    const { result, send, cached } = mount()
    send({ payload: entry('received') })
    act(() => result.current.pause())
    await act(async () => finish([entry('late')]))
    expect(cached()).toEqual(['received'])
  })

  it('keeps the latest usage result when a previous request finishes last', async () => {
    let finish!: (value: unknown) => void
    bridge.capabilities.mockResolvedValue({ features: {} })
    bridge.summary.mockReturnValueOnce(new Promise(resolve => { finish = resolve }))
      .mockResolvedValueOnce({ total_requests: 42 })
    const translate = (key: string) => key
    const { result } = renderHook(() => useMonitoringUsage(translate))
    await waitFor(() => expect(bridge.summary).toHaveBeenCalledTimes(1))
    await act(async () => { await result.current.loadUsageSummary() })
    await act(async () => finish({ total_requests: 1 }))
    expect(result.current.usageSummary?.total_requests).toBe(42)
    expect(result.current.usageLoading).toBe(false)
  })

  it('releases every listener across 50 pause/resume cycles and ignores callbacks after unmount', async () => {
    const release = vi.fn<() => void>()
    bridge.listen.mockResolvedValue(release)
    const { result, unmount, cached } = mount()
    await act(async () => {
      for (let i = 0; i < 50; ++i) {
        result.current.pause()
        result.current.resume()
      }
    })
    unmount()
    expect(release).toHaveBeenCalledTimes(102)
    for (const [name, send] of bridge.listen.mock.calls) {
      if (name === 'app:monitoring') send({ payload: entry('obsolete') })
    }
    expect(cached() ?? []).not.toContain('obsolete')
  })

  it('recovers after both snapshot paths time out', async () => {
    bridge.snapshot.mockRejectedValue(new Error('timeout'))
    bridge.legacy.mockRejectedValue(new Error('timeout'))
    const { result } = mount()
    await waitFor(() => expect(result.current.isConnected).toBe(false))
    bridge.snapshot.mockResolvedValue([entry('recovered')])
    await act(async () => { await result.current.refresh() })
    await waitFor(() => expect(result.current.logs.map(row => row.message)).toEqual(['recovered']))
    expect(result.current.isConnected).toBe(true)
  })
})
