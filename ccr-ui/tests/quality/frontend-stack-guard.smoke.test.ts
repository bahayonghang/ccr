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

async function findVueFiles(dir: string): Promise<string[]> {
  const entries = await readdir(dir, { withFileTypes: true })
  const found: string[] = []

  for (const entry of entries) {
    const fullPath = join(dir, entry.name)
    if (entry.isDirectory()) {
      found.push(...(await findVueFiles(fullPath)))
    } else if (entry.name.endsWith('.vue')) {
      found.push(fullPath.replace(/\\/g, '/'))
    }
  }

  return found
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
})
