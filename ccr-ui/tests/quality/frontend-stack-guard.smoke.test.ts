import { readdir, readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

const RETIRED_FRONTEND_PACKAGES = [
  'vue',
  'pinia',
  'vue-router',
  'axios',
  'vue-tsc',
  '@vitejs/plugin-vue',
  '@iconify/vue',
] as const

const RETIRED_UI_TOKEN_OR_CLASS_RE = /#[0-9a-fA-F]{3,8}\b|\b(?:liquid-glass|neko-[\w-]+|guofeng-[\w-]+)\b/
const UI_API_COUPLING_RE = /from\s+['"](?:@\/api(?:\/|['"])|\.\.\/api(?:\/|['"])|@tauri-apps\/api)/

const stripComments = (source: string): string =>
  source.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[^:])\/\/.*$/gm, '$1')

async function walkFiles(dir: string, exts: RegExp): Promise<string[]> {
  const entries = await readdir(dir, { withFileTypes: true })
  const found: string[] = []

  for (const entry of entries) {
    const fullPath = join(dir, entry.name)
    if (entry.isDirectory()) {
      found.push(...(await walkFiles(fullPath, exts)))
    } else if (exts.test(entry.name)) {
      found.push(fullPath.replace(/\\/g, '/'))
    }
  }

  return found
}

async function findVueFiles(dir: string): Promise<string[]> {
  return walkFiles(dir, /\.vue$/)
}

describe('ccr-ui frontend stack guard', () => {
  it('contains zero Vue SFC files under src/', async () => {
    const vueFiles = await findVueFiles('src')
    expect(
      vueFiles,
      'ccr-ui migrated to React 19; do not add .vue files under src/',
    ).toEqual([])
  })

  it('keeps retired Vue, Pinia, and Axios packages out of package.json', async () => {
    const manifest = JSON.parse(await readFile('package.json', 'utf8')) as {
      dependencies?: Record<string, string>
      devDependencies?: Record<string, string>
    }
    const declared = new Set([
      ...Object.keys(manifest.dependencies ?? {}),
      ...Object.keys(manifest.devDependencies ?? {}),
    ])
    const forbiddenFound = RETIRED_FRONTEND_PACKAGES.filter((pkg) => declared.has(pkg))

    expect(
      forbiddenFound,
      'ccr-ui uses React 19 + TanStack Query + Zustand + Tauri invoke; retired Vue/Pinia/Axios deps are forbidden',
    ).toEqual([])
  })

  it('keeps src/ui/ primitives free of hardcoded hex colors and retired theme classes', async () => {
    const uiFiles = await walkFiles('src/ui', /\.(ts|tsx|css)$/)
    const violations: string[] = []

    for (const file of uiFiles) {
      const code = stripComments(await readFile(file, 'utf8'))
      const match = code.match(RETIRED_UI_TOKEN_OR_CLASS_RE)
      if (match) {
        violations.push(`${file}:${match[0]}`)
      }
    }

    expect(
      violations,
      'src/ui/ primitives must use semantic design tokens only (no hardcoded hex or retired liquid-glass/neko-/guofeng- classes)',
    ).toEqual([])
  })

  it('keeps src/ui/ primitives decoupled from src/api/ and Tauri IPC', async () => {
    const uiFiles = await walkFiles('src/ui', /\.(ts|tsx)$/)
    const violations: string[] = []

    for (const file of uiFiles) {
      const code = stripComments(await readFile(file, 'utf8'))
      if (UI_API_COUPLING_RE.test(code)) {
        violations.push(file)
      }
    }

    expect(
      violations,
      'src/ui/ primitives must remain pure presentational components without direct src/api/ or @tauri-apps/api imports',
    ).toEqual([])
  })
})
