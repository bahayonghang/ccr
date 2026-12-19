// 共享站点目录（providers-catalog.json）的运行时校验辅助
//
// 与 Rust 侧 builtin_providers::parse_and_validate_providers_catalog 保持同一契约。

export const PROVIDERS_CATALOG_SCHEMA_VERSION = 1

export const KNOWN_CATALOG_DIALECTS = [
  'newapi_v1',
  'newapi_legacy',
  'veloera',
  'wong',
  'sub2api',
  'self_auto',
  'cdk',
] as const

export const KNOWN_MAINTENANCE_STATUSES = [
  'active',
  'degraded',
  'maintenance',
  'migrated',
] as const

const ALLOWED_CATALOG_KEY_NAMES = new Set([
  'apiKeyUrl',
  'wafCookieNames',
  'requiresCdkCookies',
  'requiresAccessToken',
])

const FORBIDDEN_CATALOG_KEY_SUBS = ['token', 'secret', 'password', 'cookie', 'credential']
const REQUIRED_ENTRY_FIELDS = ['id', 'name', 'description', 'domain', 'icon', 'bizCategory'] as const
const REQUIRED_CHECKIN_FIELDS = [
  'baseUrl',
  'balancePath',
  'userInfoPath',
  'authHeader',
  'authPrefix',
] as const
const OPTIONAL_CHECKIN_PATHS = [
  'checkinPath',
  'loginPath',
  'statusPath',
  'checkinStatusPath',
] as const
const REQUIRED_CHECKIN_FLAGS = [
  'supportsCheckin',
  'requiresWafBypass',
  'requiresCfClearance',
  'checkinBugged',
] as const

export const isCatalogRecord = (value: unknown): value is Record<string, unknown> =>
  Boolean(value) && typeof value === 'object' && !Array.isArray(value)

const hasControlChars = (raw: string): boolean => {
  for (let i = 0; i < raw.length; i += 1) {
    const code = raw.charCodeAt(i)
    if (code <= 0x1f || code === 0x7f) return true
  }
  return false
}

const isValidDateOnly = (raw: string): boolean => {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(raw)
  if (!match) return false
  const year = Number(match[1])
  const month = Number(match[2])
  const day = Number(match[3])
  const dt = new Date(Date.UTC(year, month - 1, day))
  return (
    dt.getUTCFullYear() === year &&
    dt.getUTCMonth() === month - 1 &&
    dt.getUTCDate() === day
  )
}

const isValidRfc3339 = (raw: string): boolean => {
  const match =
    /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/.exec(raw)
  if (!match) return false
  if (!isValidDateOnly(`${match[1]}-${match[2]}-${match[3]}`)) return false
  const hour = Number(match[4])
  const minute = Number(match[5])
  const second = Number(match[6])
  if (hour > 23 || minute > 59 || second > 60) return false
  return !Number.isNaN(Date.parse(raw))
}

const PLATFORM_URL_KEYS = ['baseUrl', 'baseURL', 'websiteUrl', 'apiKeyUrl'] as const

const assertString = (value: unknown, path: string) => {
  if (typeof value !== 'string' || value.trim().length === 0) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须是非空字符串`)
  }
}

const assertBoolean = (value: unknown, path: string) => {
  if (typeof value !== 'boolean') {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须是布尔值`)
  }
}

const assertOptionalStringList = (value: unknown, path: string) => {
  if (value === undefined) return
  if (!Array.isArray(value)) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须是字符串数组`)
  }
  const hasInvalid = value.some((item) => typeof item !== 'string' || item.trim().length === 0)
  if (hasInvalid) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须是非空字符串数组`)
  }
}

const assertOptionalSourceRepo = (value: unknown, path: string) => {
  if (value === undefined) return
  assertString(value, path)
  const segments = (value as string).split('/')
  if (segments.length !== 2 || !segments[0] || !segments[1] || /\s/.test(value as string)) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须为 owner/repo 格式`)
  }
}

const assertOptionalTimestamp = (value: unknown, path: string) => {
  if (value === undefined) return
  assertString(value, path)
  const raw = value as string
  if (hasControlChars(raw) || /\s/.test(raw) || !(isValidDateOnly(raw) || isValidRfc3339(raw))) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须为 YYYY-MM-DD 或 RFC3339 时间`)
  }
}

const assertCatalogUrl = (value: unknown, path: string) => {
  assertString(value, path)
  const raw = value as string
  if (raw.endsWith('/') || raw.includes('\\') || /\s/.test(raw) || hasControlChars(raw)) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 格式非法`)
  }
  let parsed: URL
  try {
    parsed = new URL(raw)
  } catch {
    throw new Error(`providers-catalog.json 解析失败: ${path} 不是有效 URL`)
  }
  if (
    parsed.protocol !== 'https:' ||
    parsed.username ||
    parsed.password ||
    parsed.search ||
    parsed.hash
  ) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须是无凭据/参数的 HTTPS 地址`)
  }
}

const assertCatalogPath = (value: unknown, path: string) => {
  assertString(value, path)
  const raw = value as string
  if (
    !raw.startsWith('/') ||
    raw.startsWith('//') ||
    /[\\?#%]/.test(raw) ||
    /\s/.test(raw) ||
    hasControlChars(raw) ||
    raw.split('/').some((seg) => seg === '.' || seg === '..')
  ) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 路径格式非法`)
  }
}

const assertKeyAllowed = (key: string, path: string) => {
  if (ALLOWED_CATALOG_KEY_NAMES.has(key)) return
  const lowered = key.toLowerCase()
  if (FORBIDDEN_CATALOG_KEY_SUBS.some((sub) => lowered.includes(sub))) {
    throw new Error(`providers-catalog.json 解析失败: ${path}.${key} 为禁止的敏感键名`)
  }
  if (lowered.includes('key')) {
    throw new Error(`providers-catalog.json 解析失败: ${path}.${key} 为未授权的 key 类字段`)
  }
}

export const assertNoSensitiveKeys = (value: unknown, path: string) => {
  if (Array.isArray(value)) {
    value.forEach((child, index) => assertNoSensitiveKeys(child, `${path}[${index}]`))
    return
  }
  if (!isCatalogRecord(value)) return
  for (const [key, child] of Object.entries(value)) {
    assertKeyAllowed(key, path)
    assertNoSensitiveKeys(child, `${path}.${key}`)
  }
}

const assertCatalogCheckin = (checkin: unknown, path: string) => {
  if (!isCatalogRecord(checkin)) {
    throw new Error(`providers-catalog.json 解析失败: ${path}.checkin 必须是对象`)
  }
  for (const key of REQUIRED_CHECKIN_FIELDS) {
    assertString(checkin[key], `${path}.checkin.${key}`)
  }
  assertCatalogUrl(checkin.baseUrl, `${path}.checkin.baseUrl`)
  assertCatalogPath(checkin.balancePath, `${path}.checkin.balancePath`)
  assertCatalogPath(checkin.userInfoPath, `${path}.checkin.userInfoPath`)
  for (const optPath of OPTIONAL_CHECKIN_PATHS) {
    const value = checkin[optPath]
    if (value === undefined || value === null) continue
    assertCatalogPath(value, `${path}.checkin.${optPath}`)
  }
  if (
    checkin.dialect !== undefined &&
    !(KNOWN_CATALOG_DIALECTS as readonly string[]).includes(String(checkin.dialect))
  ) {
    throw new Error(`providers-catalog.json 解析失败: ${path}.checkin.dialect 不受支持`)
  }
  for (const key of REQUIRED_CHECKIN_FLAGS) {
    assertBoolean(checkin[key], `${path}.checkin.${key}`)
  }
  if (checkin.cdk !== undefined) {
    if (!isCatalogRecord(checkin.cdk)) {
      throw new Error(`providers-catalog.json 解析失败: ${path}.checkin.cdk 必须是对象`)
    }
    assertCatalogUrl(checkin.cdk.cdkSourceUrl, `${path}.checkin.cdk.cdkSourceUrl`)
    if (checkin.cdk.topupPath !== undefined && checkin.cdk.topupPath !== null) {
      assertCatalogPath(checkin.cdk.topupPath, `${path}.checkin.cdk.topupPath`)
    }
  }
  if (checkin.oauth !== undefined) {
    if (!isCatalogRecord(checkin.oauth)) {
      throw new Error(`providers-catalog.json 解析失败: ${path}.checkin.oauth 必须是对象`)
    }
    assertCatalogPath(checkin.oauth.oauthStatePath, `${path}.checkin.oauth.oauthStatePath`)
  }
}

const assertOverrideUrls = (override: unknown, path: string) => {
  if (!isCatalogRecord(override)) return
  for (const urlKey of PLATFORM_URL_KEYS) {
    if (typeof override[urlKey] === 'string') {
      assertCatalogUrl(override[urlKey], `${path}.${urlKey}`)
    }
  }
}

const assertCatalogPlatforms = (platforms: unknown, path: string) => {
  if (platforms === undefined) return
  if (!isCatalogRecord(platforms)) {
    throw new Error(`providers-catalog.json 解析失败: ${path}.platforms 必须是对象`)
  }
  for (const [platformKey, override] of Object.entries(platforms)) {
    assertOverrideUrls(override, `${path}.platforms.${platformKey}`)
  }
}

/** 逐条目结构校验（与 Rust parse_and_validate_providers_catalog 对齐，抓住双端漂移） */
export const assertCatalogEntry = (entry: unknown, index: number, seenIds: Set<string>) => {
  const path = `providers[${index}]`
  if (!isCatalogRecord(entry)) {
    throw new Error(`providers-catalog.json 解析失败: ${path} 必须是对象`)
  }
  for (const key of REQUIRED_ENTRY_FIELDS) {
    assertString(entry[key], `${path}.${key}`)
  }
  const id = entry.id as string
  if (!id.startsWith('builtin-') || id.length > 128 || !/^[A-Za-z0-9_-]+$/.test(id)) {
    throw new Error(
      `providers-catalog.json 解析失败: ${path}.id 必须以 builtin- 开头、仅含安全 ASCII 字符且不超过 128 字节`
    )
  }
  if (seenIds.has(id)) {
    throw new Error(`providers-catalog.json 解析失败: 存在重复 ID ${id}`)
  }
  seenIds.add(id)

  if (entry.websiteUrl !== undefined) {
    assertCatalogUrl(entry.websiteUrl, `${path}.websiteUrl`)
  }
  assertOptionalStringList(entry.aliases, `${path}.aliases`)
  assertOptionalStringList(entry.tags, `${path}.tags`)
  assertOptionalSourceRepo(entry.sourceRepo, `${path}.sourceRepo`)
  assertOptionalTimestamp(entry.catalogUpdatedAt, `${path}.catalogUpdatedAt`)
  if (
    entry.maintenanceStatus !== undefined &&
    !(KNOWN_MAINTENANCE_STATUSES as readonly string[]).includes(String(entry.maintenanceStatus))
  ) {
    throw new Error(`providers-catalog.json 解析失败: ${path}.maintenanceStatus 不受支持`)
  }
  if (entry.checkin !== undefined) {
    assertCatalogCheckin(entry.checkin, path)
  }
  assertCatalogPlatforms(entry.platforms, path)
}
