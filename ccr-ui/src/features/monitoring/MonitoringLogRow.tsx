import { memo, useMemo } from 'react'
import DOMPurify from 'dompurify'
import { createAnsiRenderer } from '@/utils/ansiRenderer'
import { redactLogText } from '@/utils/logRedact'
import { formatTime, getLevelClass } from './monitoring-format'
import type { MonitoringEntry } from './monitoring-types'

const renderer = createAnsiRenderer()

interface MonitoringLogRowProps {
  log: MonitoringEntry
  locale: string
}

export const MonitoringLogRow = memo(function MonitoringLogRow({ log, locale }: MonitoringLogRowProps) {
  const message = useMemo(() => redactLogText(log.message), [log.message])
  // 普通文本交给 React 转义，只有含终端控制符的行才需要生成并净化 HTML。
  const html = useMemo(() => message.includes('\u001b') || message.includes('\u009b')
    ? renderer.renderLine(message)
    : null, [message])
  const messageClass = 'monitoring-message min-w-0 break-words leading-5 text-text-primary line-clamp-2'

  return (
    <div
      data-testid="monitoring-log-row"
      className="monitoring-columns border-b border-border-default/25 last:border-b-0 hover:bg-bg-surface"
    >
      <span className="tabular-nums text-text-secondary">{formatTime(locale, log.timestamp)}</span>
      <span>
        <span className={`rounded-full px-2 py-0.5 text-[0.625rem] font-bold uppercase ${getLevelClass(log.level)}`}>
          {log.level}
        </span>
      </span>
      <span className="truncate text-text-secondary" title={log.channel}>
        {log.channel}
      </span>
      <span className="truncate text-text-secondary" title={log.source}>
        {log.source}
      </span>
      {html === null ? (
        <span className={messageClass} title={message}>{message}</span>
      ) : (
        <span className={messageClass} title={message} dangerouslySetInnerHTML={{ __html: DOMPurify.sanitize(html) }} />
      )}
    </div>
  )
})
