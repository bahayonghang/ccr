import { readFile } from 'node:fs/promises'
import { render } from '@testing-library/react'
import { describe, expect, it } from 'vitest'

// 批次 1 验证用例（08-22-design-system design.md §1 两层结构 + implement.md 批次 1）：
// 「切换 data-theme 后工具类生效的颜色随之变化」。
//
// 同时检查根变量和元素的实际计算色，防止工具类绕开运行时主题。

const TOKENS_PATH = 'src/styles/tokens.css'
const CORE_PATH = 'src/styles/core.css'

const trim = (value: string): string => value.trim()

/** 从 tokens.css 文本抽取指定选择器块内的变量值。 */
const extractVarValue = (css: string, selectorBlock: RegExp, varName: string): string | null => {
  const match = css.match(selectorBlock)
  if (!match) return null
  const varMatch = match[0].match(new RegExp(`${varName}:\\s*([^;]+);`))
  return varMatch ? trim(varMatch[1]) : null
}

// 顶层 :root 块（颜色系统）——匹配第一个 `:root {` 到下一个 `}`。
const ROOT_BLOCK = /:root\s*\{[\s\S]*?\n\}/
// [data-theme='dark'] 块。
const DARK_BLOCK = /\[data-theme='dark'\]\s*\{[\s\S]*?\n\}/
// [data-flavor='clay'] 块。
const CLAY_BLOCK = /\[data-flavor='clay'\]\s*\{[\s\S]*?\n\}/

const injectStyle = (css: string): HTMLStyleElement => {
  const style = document.createElement('style')
  style.textContent = css
  document.head.appendChild(style)
  return style
}

describe('theme-switch（批次 1 两层结构）', () => {
  it('工具类读取运行时变量，切换 data-theme 后计算色随之变化', async () => {
    const tokensCss = await readFile(TOKENS_PATH, 'utf8')
    const coreCss = await readFile(CORE_PATH, 'utf8')

    // --- 第 2 层：@theme inline 映射存在且指向第 1 层变量 ---
    expect(coreCss).toMatch(/--color-bg-surface:\s*rgb\(var\(--color-bg-surface-rgb\)\)/)

    // --- 第 1 层锚点值（防漂移）：tokens.css 内 light/dark/clay 字面量 ---
    const lightRgb = extractVarValue(tokensCss, ROOT_BLOCK, '--color-bg-surface-rgb')
    const darkRgb = extractVarValue(tokensCss, DARK_BLOCK, '--color-bg-surface-rgb')
    const clayRgb = extractVarValue(tokensCss, CLAY_BLOCK, '--color-bg-surface-rgb')

    expect(lightRgb).toBe('255 255 255')
    expect(darkRgb).toBe('29 41 44')
    expect(clayRgb).toBe('254 252 255')
    expect(darkRgb).not.toBe(lightRgb)
    expect(clayRgb).not.toBe(lightRgb)

    // --- 注入 tokens.css + 由 @theme inline 映射产出的工具类规则 ---
    // Tailwind v4 对 --color-bg-surface: rgb(var(--color-bg-surface-rgb)) 的 bg-* 工具类
    // 内联结果为 background-color: rgb(var(--color-bg-surface-rgb))（不产生新 :root 变量）。
    const style = injectStyle(`${tokensCss}
.bg-bg-surface { background-color: rgb(var(--color-bg-surface-rgb)); }
`)

    render(
      <div data-testid="surface-el" className="bg-bg-surface">
        surface
      </div>,
    )

    const element = document.querySelector('[data-testid="surface-el"]')
    expect(element).not.toBeNull()
    const readSurfaceRgb = (): string =>
      trim(window.getComputedStyle(document.documentElement).getPropertyValue('--color-bg-surface-rgb'))
    const color = () => window.getComputedStyle(element as HTMLElement).backgroundColor

    try {
      expect(readSurfaceRgb()).toBe(lightRgb)
      expect(color()).toBe('rgb(255, 255, 255)')

      document.documentElement.setAttribute('data-theme', 'dark')
      expect(readSurfaceRgb()).toBe(darkRgb)
      expect(color()).toBe('rgb(29, 41, 44)')

      document.documentElement.setAttribute('data-theme', 'light')
      document.documentElement.setAttribute('data-flavor', 'clay')
      expect(readSurfaceRgb()).toBe(clayRgb)
      expect(color()).toBe('rgb(254, 252, 255)')
    } finally {
      document.documentElement.removeAttribute('data-theme')
      document.documentElement.removeAttribute('data-flavor')
      style.remove()
    }
  })
})
