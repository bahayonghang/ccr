// 在 ccr-ui 下执行。保留原始极值和失败；不为缺样本的场景计算提升率。
import { existsSync, readFileSync } from 'node:fs'
import assert from 'node:assert/strict'
import { rsd } from './_lib.mjs'

const versions = process.argv.slice(2)
assert(versions.length >= 2)
const write = line => process.stdout.write(`${line}\n`)
const collect = (name, source) => {
  assert.match(name, /^[a-z0-9-]+$/)
  const path = `tests/artifacts/feed-study/${name}/${source}.jsonl`
  if (source === 'merge' && !existsSync(path)) return []
  return readFileSync(path, 'utf8').trim().split(/\r?\n/).map(JSON.parse)
}
const results = versions.map(name => ({ name, web: collect(name, 'browser'), merge: collect(name, 'merge') }))
const fields = {
  withBrowserMs: '浏览器启动至首页入口', startMs: '导航至首页入口', firstMs: '首次操作：设置', loadMs: '监控加载',
  idleMiB: '空闲', peakMiB: '采样峰值', recoveredMiB: '清空回落', populateMs: '500 行挂载', filterMs: '六次筛选往返',
}
function stats(rows, key) {
  const samples = rows.map(s => s[key]).filter(Number.isFinite).sort((a, b) => a - b)
  const n = samples.length
  const min = samples[0]
  const max = samples[n - 1]
  const median = (samples[Math.floor(n / 2)] + samples[Math.ceil(n / 2) - 1]) / 2
  return { min, median, max, n, noisy: rsd(samples) > 0.15, text: n ? `${median.toFixed(2)} [${min.toFixed(2)}, ${max.toFixed(2)}]` : '未测' }
}
function compare(a, b, label, key, goal) {
  const left = stats(a, key)
  const right = stats(b, key)
  const prefix = `|${label} (${key.endsWith('MiB') ? 'MiB' : 'ms'})|${left.n}/${right.n}|${left.text}|${right.text}|`
  if (Math.min(left.n, right.n) < 5 || [...a, ...b].some(s => s.error)) return write(`${prefix}不可比|样本不足或失败|未判定|`)
  const ratio = left.median / right.median
  const diff = (1 - 1 / ratio) * 100
  const change = goal === 3 ? `${ratio.toFixed(2)}×` : `${diff.toFixed(2)}%`
  const overlap = left.max >= right.min && right.max >= left.min
  const verdict = overlap || left.noisy || right.noisy ? '无法判定' : ratio > 1 ? '下降' : '退化'
  const met = goal === 3 ? ratio >= 3 : diff >= goal
  const check = !goal ? '无目标' : !met ? '否' : verdict === '下降' ? '是' : '未判定'
  write(`${prefix}${change}|${verdict}${left.noisy || right.noisy ? ' (RSD>15%)' : ''}|${check}|`)
}
write('# CCR UI 发布 Web 与日志合并对照\n')
write('中位数 [最小, 最大]；n 为两侧样本数。降幅 = (原值 − 新值) / 原值；倍率 = 原耗时 / 新耗时。范围交叠或任一 RSD >15% 只给描述值。启动/加载 90%，内存 70%，核心 3×。JS 堆不等于进程总内存。\n')
for (const version of results) {
  const failures = version.web.filter(s => s.error || s.pageError)
  write(`- ${version.name}：${version.web.filter(s => s.cache).length} 条浏览器工作负载，${failures.length} 条错误，${version.merge.length} 条合并记录。`)
}
for (const [i, next] of results.entries()) {
  if (i === 0) continue
  for (const prev of new Set([results[0], results[i - 1]])) {
    write(`\n## ${prev.name} → ${next.name}\n`)
    write(`|场景|n|${prev.name}|${next.name}|降幅或倍数|判断|达标|`)
    write('|---|---:|---:|---:|---:|---|---|')
    for (const cache of ['cold', 'warm']) {
      for (const [key, label] of Object.entries(fields)) {
        if (cache === 'warm' && key === 'withBrowserMs') continue
        const select = row => row.cache === cache
        const goal = key.endsWith('MiB') ? 70 : ['filterMs', 'populateMs'].includes(key) ? 3 : key === 'firstMs' ? null : 90
        compare(prev.web.filter(select), next.web.filter(select), `${cache} ${label}`, key, goal)
      }
    }
    if (!prev.merge.length || !next.merge.length) continue
    for (const scenario of ['ordered', 'mixed']) {
      const select = row => row.scenario === scenario
      compare(prev.merge.filter(select), next.merge.filter(select), `50 批 ${scenario}`, 'ms', 3)
    }
  }
}
