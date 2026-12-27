// 独立进程采样，直接导入产品函数。校验、数据准备和热身不计时。
import assert from 'node:assert/strict'
import { mergeBatch, buildEntryKey } from '../../src/features/monitoring/monitoring-normalize.ts'

const row = id => ({ id: String(id), timestamp: new Date(1700000000000 + Math.floor(id / 3)).toISOString(), level: 'info', source: 'fixture', channel: 'frontend', eventType: 'log', message: `event ${id}` })
const base = Array.from({ length: 500 }, (_, i) => row(i))
for (const scenario of ['ordered', 'mixed']) {
  const batch = Array.from({ length: 500 }, (_, i) => row(scenario === 'ordered' ? 500 + i : 400 + (i * 71) % 451))
  const unique = new Map()
  for (const entry of [...base, ...batch]) {
    const key = buildEntryKey(entry)
    if (!unique.has(key)) unique.set(key, entry)
  }
  const expected = [...unique.values()].sort((a, b) => Date.parse(a.timestamp) - Date.parse(b.timestamp)).slice(-500)
  for (let i = 0; i < 10; i++) assert.deepEqual(mergeBatch(base, batch, 500), expected)
  const start = performance.now()
  let result
  for (let i = 0; i < 50; i++) result = mergeBatch(base, batch, 500)
  const ms = performance.now() - start
  assert.deepEqual(result, expected)
  process.stdout.write(`${JSON.stringify({ scenario, ms, first: result[0].id, last: result.at(-1).id, count: result.length })}\n`)
}
