// 内置站反查辅助：消除按 name join 的断链（provider 改名后仍能正确关联内置站）
//
// 后端等价实现见 crates/ccr-checkin/src/managers/checkin/builtin_providers.rs
// 的 resolve_builtin_for_provider：builtin_id 优先，旧数据（无 builtin_id）回退 name 匹配。

import {
  KNOWN_CATALOG_DIALECTS,
  KNOWN_MAINTENANCE_STATUSES,
} from '@/configs/providersCatalog'
import type { BuiltinProvider, CheckinProvider } from '@/types/checkin'

export type CatalogDialectKey = (typeof KNOWN_CATALOG_DIALECTS)[number] | 'unspecified'
export type CatalogDialectFilter = 'all' | CatalogDialectKey
export type CatalogMaintenanceStatusKey =
  | (typeof KNOWN_MAINTENANCE_STATUSES)[number]
  | 'unspecified'

export interface BuiltinProviderFilterOptions {
  query?: string
  dialect?: CatalogDialectFilter
}

const KNOWN_DIALECT_SET = new Set<string>(KNOWN_CATALOG_DIALECTS)
const KNOWN_MAINTENANCE_SET = new Set<string>(KNOWN_MAINTENANCE_STATUSES)

/** 将目录方言归一化为已知常量值，缺失或未知值回退为 unspecified */
export function resolveProviderDialect(dialect?: string | null): CatalogDialectKey {
  const normalized = dialect?.trim()
  if (normalized && KNOWN_DIALECT_SET.has(normalized)) {
    return normalized as (typeof KNOWN_CATALOG_DIALECTS)[number]
  }
  return 'unspecified'
}

/** 将维护状态归一化为已知常量值，缺失或未知值回退为 unspecified */
export function resolveMaintenanceStatus(status?: string | null): CatalogMaintenanceStatusKey {
  const normalized = status?.trim()
  if (normalized && KNOWN_MAINTENANCE_SET.has(normalized)) {
    return normalized as (typeof KNOWN_MAINTENANCE_STATUSES)[number]
  }
  return 'unspecified'
}

const includesIgnoreCase = (value: string | undefined, needle: string): boolean =>
  Boolean(value && value.toLowerCase().includes(needle))

const listIncludesIgnoreCase = (items: string[] | undefined, needle: string): boolean =>
  Boolean(items?.some((item) => item.toLowerCase().includes(needle)))

/** 大小写不敏感匹配名称、域名、描述、别名与标签 */
export function matchesBuiltinProviderSearch(
  provider: BuiltinProvider,
  rawQuery: string,
): boolean {
  const needle = rawQuery.trim().toLowerCase()
  if (!needle) return true
  return (
    includesIgnoreCase(provider.name, needle) ||
    includesIgnoreCase(provider.domain, needle) ||
    includesIgnoreCase(provider.description, needle) ||
    listIncludesIgnoreCase(provider.aliases, needle) ||
    listIncludesIgnoreCase(provider.tags, needle)
  )
}

/** 按关键词与协议方言筛选内置提供商 */
export function filterBuiltinProviders(
  builtinProviders: BuiltinProvider[],
  options: BuiltinProviderFilterOptions,
): BuiltinProvider[] {
  const query = options.query ?? ''
  const dialect = options.dialect ?? 'all'
  return builtinProviders.filter((provider) => {
    const matchesDialect =
      dialect === 'all' || resolveProviderDialect(provider.dialect) === dialect
    return matchesDialect && matchesBuiltinProviderSearch(provider, query)
  })
}

/** 统计每个规范方言及 unspecified 的数量 */
export function countBuiltinProviderDialects(
  builtinProviders: BuiltinProvider[],
): Record<CatalogDialectKey, number> {
  const counts = Object.fromEntries(
    [...KNOWN_CATALOG_DIALECTS, 'unspecified'].map((key) => [key, 0]),
  ) as Record<CatalogDialectKey, number>
  for (const provider of builtinProviders) {
    const key = resolveProviderDialect(provider.dialect)
    counts[key] += 1
  }
  return counts
}

/** 仅放行无凭据的 https:// 站点链接，防止非法协议注入 */
export function getSafeCatalogHttpsUrl(raw?: string | null): string | undefined {
  const trimmed = raw?.trim()
  if (!trimmed) return undefined
  let parsed: URL
  try {
    parsed = new URL(trimmed)
  } catch {
    return undefined
  }
  if (parsed.protocol !== 'https:' || parsed.username || parsed.password) {
    return undefined
  }
  return trimmed
}

/** 解析 provider 关联的内置站：builtin_id 优先（改名安全），无/查不到时回退 name 匹配 */
export function resolveBuiltinProvider(
  builtinProviders: BuiltinProvider[],
  provider: Pick<CheckinProvider, 'name' | 'builtin_id'>,
): BuiltinProvider | undefined {
  if (provider.builtin_id) {
    const byId = builtinProviders.find((bp) => bp.id === provider.builtin_id)
    if (byId) return byId
  }
  return builtinProviders.find((bp) => bp.name === provider.name)
}

/** 过滤出尚未添加的内置站：已添加判定按 builtin_id 优先，无 builtin_id 的旧行回退 name 匹配 */
export function filterAvailableBuiltinProviders(
  builtinProviders: BuiltinProvider[],
  providers: Array<Pick<CheckinProvider, 'name' | 'builtin_id'>>,
): BuiltinProvider[] {
  const addedBuiltinIds = new Set<string>()
  const legacyNames = new Set<string>()
  for (const provider of providers) {
    if (provider.builtin_id) {
      addedBuiltinIds.add(provider.builtin_id)
    } else {
      legacyNames.add(provider.name)
    }
  }
  return builtinProviders.filter((bp) => !addedBuiltinIds.has(bp.id) && !legacyNames.has(bp.name))
}
