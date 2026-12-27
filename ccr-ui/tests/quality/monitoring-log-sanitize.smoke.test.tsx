import { render } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { MonitoringLogRow } from '@/features/monitoring/MonitoringLogRow'
import type { MonitoringEntry } from '@/features/monitoring/monitoring-types'
import { redactLogText } from '@/utils/logRedact'

describe('monitoring log sanitize', () => {
  it('does not execute injected script markup', () => {
    const log: MonitoringEntry = {
      id: 'row-1',
      timestamp: new Date().toISOString(),
      level: 'info',
      channel: 'runtime',
      eventType: 'log',
      source: 'test',
      message: '\u001b[31mred\u001b[0m <img src=x onerror="window.__xss=1"> <script>window.__xss=1</script>',
    }
    render(<MonitoringLogRow log={log} locale="zh-CN" />)
    expect((window as Window & { __xss?: number }).__xss).toBeUndefined()
    expect(document.querySelector('script')).toBeNull()
  })

  it('keeps synthetic secrets out of both the message and hover text', () => {
    const secret = 'sk-ant-1234567890abcdef'
    const { container } = render(<MonitoringLogRow locale="zh-CN" log={{
      id: 'private', timestamp: '2026-01-01T00:00:00Z', level: 'warn', channel: 'runtime',
      eventType: 'log', source: 'test', message: `apiKey=${secret}`,
    }} />)
    expect(container.textContent).toContain('apiKey')
    expect(container.innerHTML).not.toContain(secret)
  })

  it('renders markup-like plain text literally and keeps ANSI colour spans on styled lines', () => {
    const row: MonitoringEntry = {
      id: 'sample', timestamp: 'invalid', level: 'info', channel: 'runtime', eventType: 'log',
      source: 'test', message: '<img src=x> & sample',
    }
    const { container, rerender } = render(<MonitoringLogRow locale="zh-CN" log={row} />)
    expect(container.textContent).toContain(row.message)
    expect(container.textContent).toContain('--:--:--')
    expect(container.querySelector('img')).toBeNull()
    rerender(<MonitoringLogRow locale="en-US" log={{ ...row, message: '\u001b[31mred\u001b[0m' }} />)
    expect(container.querySelector('.ansi-red-fg')?.textContent).toBe('red')
  })

  it('redacts plaintext credentials before display helpers run', () => {
    expect(redactLogText('apiKey=sk-ant-1234567890abcdef')).not.toContain('sk-ant-1234567890abcdef')
  })
})
