import type { UnknownRecord } from '@/types/common'
import type { LoggerEntry } from '@/utils/logger'
import type { MonitoringEntry, MonitoringLevel } from './monitoring-types'

let fallbackSequence = 0

const isRecord = (value: unknown): value is UnknownRecord => {
  return typeof value === 'object' && value !== null
}

const readString = (record: UnknownRecord, ...keys: string[]): string | undefined => {
  for (const key of keys) {
    const value = record[key]
    if (typeof value === 'string' && value.trim().length > 0) return value
    if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  }
  return undefined
}

const createFallbackId = (prefix: string): string => {
  fallbackSequence += 1
  return `${prefix}-${Date.now()}-${fallbackSequence}`
}

const normalizeLevel = (value: unknown): MonitoringLevel => {
  if (typeof value !== 'string') return 'info'
  const lower = value.toLowerCase()
  if (lower === 'debug') return 'debug'
  if (lower === 'warn' || lower === 'warning') return 'warn'
  if (lower === 'error') return 'error'
  return 'info'
}

const toEventType = (value: string): string => {
  return value
    .replace(/([a-z0-9])([A-Z])/g, '$1.$2')
    .replace(/[_\s-]+/g, '.')
    .toLowerCase()
}

const normalizeSource = (record: UnknownRecord, fallback = 'tauri'): string => {
  return readString(record, 'source', 'channel') ?? fallback
}

const channelOfType = (type: string): string => {
  if (type.startsWith('Checkin')) return 'checkin'
  if (type.startsWith('Usage')) return 'usage'
  if (type.startsWith('Environment')) return 'environment'
  if (type.startsWith('Sync')) return 'sync'
  if (type.startsWith('Task')) return 'task'
  return 'app'
}

const checkinMessage = (type: string, data: UnknownRecord): string => {
  return readString(data, 'message') ?? `Checkin ${type === 'CheckinCompleted' ? 'completed' : 'failed'}`
}

const notificationMessage = (data: UnknownRecord): string => {
  const title = readString(data, 'title')
  const message = readString(data, 'message') ?? 'Notification received'
  return title ? `${title}: ${message}` : message
}

const environmentMessage = (data: UnknownRecord): string => {
  if (!readString(data, 'status')) return 'Environment changed'
  return `Environment ${readString(data, 'env_id', 'envId') ?? 'unknown'} ${readString(data, 'status')}`
}

const usageImportMessage = (data: UnknownRecord): string => {
  const importedCount = readString(data, 'imported_count', 'importedCount') ?? '0'
  const platform = readString(data, 'platform') ?? 'unknown'
  return `Imported ${importedCount} usage records for ${platform}`
}

const buildLegacyMessage = (type: string, data: UnknownRecord): string => {
  if (type === 'CheckinCompleted' || type === 'CheckinFailed') return checkinMessage(type, data)
  if (type === 'SyncStatusChanged') return readString(data, 'message') ?? 'Sync status changed'
  if (type === 'TaskProgress') return readString(data, 'message') ?? 'Task progress updated'
  if (type === 'Notification') return notificationMessage(data)
  if (type === 'EnvironmentChanged') return environmentMessage(data)
  if (type === 'UsageImportCompleted') return usageImportMessage(data)
  return readString(data, 'message') ?? type
}

const normalizeLegacyEvent = (record: UnknownRecord): MonitoringEntry | null => {
  const event = isRecord(record.event) ? record.event : null
  const type = event ? readString(event, 'type') : undefined
  if (!type) return null
  const data = event && isRecord(event.data) ? event.data : {}
  const level =
    type === 'CheckinFailed' ? 'error' : type === 'Notification' ? normalizeLevel(readString(data, 'level')) : 'info'
  return {
    id: readString(record, 'id') ?? createFallbackId('legacy-monitoring'),
    timestamp: readString(record, 'timestamp') ?? new Date().toISOString(),
    level,
    channel: channelOfType(type),
    eventType: toEventType(type),
    source: normalizeSource(data),
    message: buildLegacyMessage(type, data),
    fields: Object.keys(data).length > 0 ? data : undefined,
  }
}

export const normalizeMonitoringEntry = (raw: unknown): MonitoringEntry | null => {
  if (!isRecord(raw)) return null
  const legacyEntry = normalizeLegacyEvent(raw)
  if (legacyEntry) return legacyEntry
  const message = readString(raw, 'message')
  if (!message) return null
  return {
    id: readString(raw, 'id') ?? createFallbackId('monitoring'),
    timestamp: readString(raw, 'timestamp') ?? new Date().toISOString(),
    level: normalizeLevel(raw.level),
    channel: readString(raw, 'channel') ?? 'system',
    eventType: readString(raw, 'eventType', 'event_type') ?? 'log',
    source: normalizeSource(raw),
    message,
    correlationId: readString(raw, 'correlationId', 'correlation_id') ?? null,
    fields: raw.fields ?? raw.metadata,
  }
}

export const normalizeLoggerEntry = (entry: LoggerEntry): MonitoringEntry => {
  return {
    id: entry.id,
    timestamp: entry.timestamp,
    level: entry.level,
    channel: 'frontend',
    eventType: `frontend.${entry.level}`,
    source: entry.source,
    message: entry.message,
    correlationId: entry.correlationId,
    fields: entry.data,
  }
}

export const buildEntryKey = (entry: MonitoringEntry): string => {
  return [entry.timestamp, entry.level, entry.channel, entry.eventType, entry.source, entry.message].join('|')
}

// 同时间的事件保持到达顺序；异常时间戳沿用旧插入逻辑，不重排已有记录。
function insertionIndex(times: number[], time: number): number {
  let low = 0
  let high = times.length
  while (low < high) {
    const mid = (low + high) >>> 1
    if (times[mid] <= time) low = mid + 1
    else high = mid
  }
  return low
}

export function mergeBatch(
  prev: MonitoringEntry[] | undefined,
  batch: MonitoringEntry[],
  maxEntries: number,
): MonitoringEntry[] {
  const base = prev ?? []
  let merged = base
  if (!batch.length) return base.length > maxEntries ? base.slice(-maxEntries) : base
  const existingKeys = new Set<string>()
  for (const entry of base) existingKeys.add(buildEntryKey(entry))
  let times: number[] | undefined
  let last = base.length ? Date.parse(base[base.length - 1].timestamp) : -Infinity
  for (const entry of batch) {
    const key = buildEntryKey(entry)
    if (existingKeys.has(key)) continue
    existingKeys.add(key)
    // 首次写入才复制；顺序流只追加，首次乱序才构建时间索引。
    if (merged === base) merged = base.slice()
    const time = Date.parse(entry.timestamp)
    if (!merged.length || last <= time) {
      merged.push(entry)
      times?.push(time)
      last = time
    } else {
      times ??= merged.map(row => Date.parse(row.timestamp))
      const index = insertionIndex(times, time)
      merged.splice(index, 0, entry)
      times.splice(index, 0, time)
    }
  }
  return merged.length > maxEntries ? merged.slice(-maxEntries) : merged
}
