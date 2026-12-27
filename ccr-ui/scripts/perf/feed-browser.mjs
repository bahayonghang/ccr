// 从 ccr-ui 运行：node scripts/perf/feed-browser.mjs base [screens]
import assert from 'node:assert/strict'
import { appendFileSync, mkdirSync } from 'node:fs'
import os from 'node:os'
import { chromium } from 'playwright'
import { DEFAULT_VIEWPORT } from './_lib.mjs'

const label = process.argv[2]
assert.match(label, /^[a-z0-9-]+$/)
const screens = process.argv[3] === 'screens'
const root = `tests/artifacts/feed-study/${label}`
const pairedRun = Number(process.argv[4] ?? 0)
assert(Number.isInteger(pairedRun) && pairedRun >= 0 && pairedRun <= 5)
const origin = process.argv[3] === 'control' ? 'http://127.0.0.1:4181' : 'http://127.0.0.1:4180'
const selector = '[data-testid="monitoring-log-row"]'
mkdirSync(root, { recursive: true })
const record = data => appendFileSync(`${root}/${screens ? 'pages' : 'browser'}.jsonl`, `${JSON.stringify(data)}\n`)
const routes = ['/', '/settings', '/claude-code', '/claude-code/settings', '/claude-code/profiles', '/codex', '/codex/settings', '/codex/mcp', '/grok', '/grok/settings', '/antigravity', '/antigravity/mcp', '/opencode', '/opencode/settings', '/opencode/providers', '/commands', '/converter', '/sync', '/configs', '/mcp-manager', '/slash-commands', '/budget', '/pricing', '/usage', '/checkin', '/wsl', '/ssh', '/skills', '/agent-sessions', '/agents', '/plugins', '/hooks', '/output-styles', '/statusline', '/ccr-control', '/monitoring']
const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
const frame = page => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))))

// 仅使用页面已加载的发行块公开的 logger 单例，不修改应用或伪造 IPC。
async function emit(page, size) {
  return page.evaluate(async count => {
    const urls = [...document.querySelectorAll('script[src],link[rel="modulepreload"]')].map(s => s.src || s.href)
    for (const url of urls) {
      const logger = Object.values(await import(url)).find(v => typeof v?.getBridgeQueueLength === 'function')
      if (!logger) continue
      const start = performance.now()
      for (let i = 0; i < count; i++) logger[i % 5 ? 'info' : 'warn'](`feed-sample-${i}`, { i, pad: 'x'.repeat(40) })
      return performance.now() - start
    }
    throw Error('No release logger export')
  }, size)
}

async function verify(page, warnings) {
  const actual = await page.locator(selector).evaluateAll(rows => rows.map(row => row.lastElementChild.textContent))
  const expected = Array.from({ length: warnings ? 100 : 500 }, (_, i) => `feed-sample-${warnings ? i * 5 : i}`)
  assert.deepEqual(actual, expected)
}

async function load(page) {
  await page.goto(`${origin}/monitoring`, { waitUntil: 'commit' })
  await page.getByRole('radio').first().click({ trial: true })
}

async function timing(page, sample) {
  const start = performance.now()
  await page.goto(origin, { waitUntil: 'commit' })
  const settings = page.getByTestId('settings-dock-link')
  await settings.click({ trial: true })
  sample.startMs = performance.now() - start
  const first = performance.now()
  await settings.click()
  await page.getByText('主题与视觉基调', { exact: true }).click({ trial: true })
  sample.firstMs = performance.now() - first
  const loadStart = performance.now()
  await load(page)
  sample.loadMs = performance.now() - loadStart
}

async function workload(page, sample) {
  const cdp = await page.context().newCDPSession(page)
  const heap = async () => (await cdp.send('Runtime.getHeapUsage')).usedSize / 1048576
  const idle = async () => {
    await delay(500)
    await cdp.send('HeapProfiler.collectGarbage')
    return heap()
  }
  const clear = page.getByRole('button', { name: '清空当前视图' })
  await clear.click()
  sample.idleMiB = await idle()
  const trace = []
  const start = performance.now()
  const timer = setInterval(async () => trace.push([performance.now() - start, await heap()]), 50)
  try {
    sample.emitMs = await emit(page, 500)
    await page.locator(selector).nth(499).waitFor({ state: 'attached' })
    await frame(page)
    sample.populateMs = performance.now() - start
    await verify(page, false)
    const radio = page.getByRole('radio')
    sample.cycles = []
    for (let cycle = 0; cycle < 6; cycle++) {
      const then = performance.now()
      await radio.nth(2).click()
      await frame(page)
      await verify(page, true)
      await radio.first().click()
      await frame(page)
      await verify(page, false)
      sample.cycles.push(performance.now() - then)
    }
    sample.filterMs = sample.cycles.reduce((a, b) => a + b, 0)
    sample.fullMiB = await heap()
    await clear.click()
    await page.locator(selector).first().waitFor({ state: 'detached' })
  } finally {
    clearInterval(timer)
    sample.trace = trace
  }
  sample.recoveredMiB = await idle()
  sample.peakMiB = Math.max(sample.fullMiB, ...trace.map(pair => pair[1]))
  sample.durationMs = performance.now() - start
  await cdp.detach()
}

async function walkthrough(page) {
  const shot = async name => {
    await page.evaluate(() => document.fonts.ready.then(() => true))
    await page.screenshot({ path: `${root}/${name}.png`, animations: 'disabled' })
    record({ name, url: page.url(), ...await page.evaluate(() => ({ width: innerWidth, height: innerHeight, overflow: document.documentElement.scrollWidth - innerWidth, headings: [...document.querySelectorAll('h1,h2')].map(e => e.innerText).slice(0, 6) })) })
  }
  for (const route of routes) {
    await page.goto(origin + route)
    await delay(600)
    await shot(route.slice(1).replaceAll('/', '-') || 'home')
  }
  const radio = page.getByRole('radio')
  const clear = page.getByRole('button', { name: '清空当前视图' })
  await clear.click()
  await frame(page)
  await shot('empty')
  await emit(page, 500)
  await page.locator(selector).nth(499).waitFor({ state: 'attached' })
  await frame(page)
  await verify(page, false)
  await shot('filled')
  await radio.first().focus()
  await page.keyboard.press('ArrowRight')
  await frame(page)
  record({ arrow: await page.evaluate(() => [document.activeElement.value || document.activeElement.innerText, document.activeElement.getAttribute('aria-checked') ?? document.activeElement.checked]), reduced: await page.evaluate(() => matchMedia('(prefers-reduced-motion: reduce)').matches) })
  await radio.nth(1).press('Space')
  await frame(page)
  assert.equal(await page.locator(selector).count(), 0)
  await shot('filtered-empty')
  await radio.nth(2).press('Space')
  await frame(page)
  await verify(page, true)
  await shot('warnings')
  for (const width of [1024, 900, 640, 390]) {
    await page.setViewportSize({ width, height: 800 })
    await page.locator(selector).first().scrollIntoViewIfNeeded()
    await frame(page)
    await shot(`width-${width}`)
  }
  await page.setViewportSize(DEFAULT_VIEWPORT)
  const start = performance.now()
  for (let i = 0; i < 10; i++) {
    await page.getByTestId('settings-dock-link').click()
    await page.getByText('主题与视觉基调', { exact: true }).waitFor()
    await page.goBack()
    await radio.first().waitFor()
  }
  record({ remounts: 10, ms: performance.now() - start, rows: await page.locator(selector).count() })
}

for (let run = pairedRun || 1; run <= (pairedRun || (screens ? 1 : 5)); run++) {
  const start = performance.now()
  const browser = await chromium.launch({ headless: true, args: ['--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'] })
  try {
    const page = await browser.newPage({ viewport: DEFAULT_VIEWPORT, deviceScaleFactor: 1, locale: 'zh-CN', colorScheme: 'light', timezoneId: 'UTC', reducedMotion: 'reduce' })
    page.setDefaultTimeout(6000)
    page.on('pageerror', error => record({ run, pageError: error.message, path: page.url() }))
    record({ run, browser: browser.version(), node: process.version, cpu: os.cpus()[0].model, ram: os.totalmem(), system: os.release(), launchMs: performance.now() - start })
    if (screens) await walkthrough(page)
    else for (const cache of ['cold', 'warm']) {
      const sample = { run, cache }
      try {
        await timing(page, sample)
        if (cache === 'cold') sample.withBrowserMs = performance.now() - start - sample.firstMs - sample.loadMs
        await workload(page, sample)
      } catch (error) {
        sample.error = error.message
        process.exitCode = 1
      }
      record(sample)
    }
  } catch (error) {
    record({ run, error: error.message })
    throw error
  } finally {
    await browser.close()
  }
}
