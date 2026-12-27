// 与 feed-browser 共用发布预览，另测交互，不影响性能样本。
import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { DEFAULT_VIEWPORT } from './_lib.mjs'

const label = process.argv[2]
assert.match(label, /^[a-z0-9-]+$/)
const browser = await chromium.launch({ args: ['--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'] })
try {
  for (const colorScheme of ['light', 'dark']) {
    const page = await browser.newPage({ viewport: DEFAULT_VIEWPORT, locale: 'zh-CN', timezoneId: 'UTC', colorScheme, reducedMotion: 'reduce' })
    page.setDefaultTimeout(6000)
    await page.goto('http://127.0.0.1:4180/monitoring')
    const settings = page.getByTestId('settings-dock-link')
    const refresh = page.getByRole('button', { name: '刷新' })
    await refresh.waitFor()
    await settings.click()
    const choice = page.getByTestId(`settings-theme-${colorScheme}`)
    await choice.click()
    assert.equal(await choice.getAttribute('aria-checked'), 'true')
    await page.goBack()
    await refresh.click()
    await page.mouse.move(0, 0)
    await page.getByTestId('monitoring-usage-unavailable').waitFor()
    await page.getByRole('button', { name: '清空当前视图' }).press('Enter')
    await page.getByText('暂无日志', { exact: true }).waitFor()
    await page.keyboard.press('Tab')
    const radios = page.getByRole('radio')
    assert(await radios.first().evaluate(node => node === document.activeElement))
    await page.keyboard.press('ArrowRight')
    assert(await radios.nth(1).isChecked())
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))))
    const evidence = await radios.nth(1).evaluate(node => {
      const chip = getComputedStyle(node.nextElementSibling)
      const primary = getComputedStyle(document.querySelector('.monitoring-refresh'))
      const luminance = color => color.match(/\d+/g).slice(0, 3).reduce((sum, c, i) => {
        const x = Number(c) / 255
        return sum + [0.2126, 0.7152, 0.0722][i] * (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4)
      }, 0)
      const values = [primary.color, primary.backgroundColor].map(luminance)
      return { focus: node === document.activeElement, outline: chip.outline, ink: primary.color, background: primary.backgroundColor,
        contrast: (Math.max(...values) + 0.05) / (Math.min(...values) + 0.05), reduced: matchMedia('(prefers-reduced-motion: reduce)').matches, transition: chip.transitionDuration }
    })
    const cdp = await page.context().newCDPSession(page)
    await cdp.send('Emulation.setPageScaleFactor', { pageScaleFactor: 1.5 })
    const scale = await page.evaluate(() => visualViewport.scale)
    await page.keyboard.press('ArrowLeft')
    assert(await radios.first().isChecked())
    await page.keyboard.press('Tab')
    assert(await page.getByRole('region', { name: '实时事件流' }).evaluate(node => node === document.activeElement))
    process.stdout.write(`${JSON.stringify({ colorScheme, scale, ...evidence })}\n`)
    assert(evidence.focus && evidence.reduced && evidence.outline.includes('2px') && evidence.contrast >= 4.5)
    assert.equal(scale, 1.5)
    await cdp.send('Emulation.setPageScaleFactor', { pageScaleFactor: 1 })
    const retained = []
    const start = performance.now()
    for (let i = 0; i <= 20; i++) {
      if (i > 0) {
        await settings.click()
        await choice.waitFor()
        await page.goBack()
        await refresh.waitFor()
      }
      if (i % 5 === 0) {
        await page.evaluate(() => document.fonts.ready.then(() => true))
        await cdp.send('HeapProfiler.collectGarbage')
        retained.push({ i, MiB: (await cdp.send('Runtime.getHeapUsage')).usedSize / 1048576 })
      }
    }
    process.stdout.write(`${JSON.stringify({ colorScheme, retained, elapsedMs: performance.now() - start })}\\n`)
    await page.close()
  }
} finally {
  await browser.close()
}
