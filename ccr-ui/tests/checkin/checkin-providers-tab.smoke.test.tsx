import { fireEvent, render } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { PROVIDERS_CATALOG, type CatalogProviderEntry } from '@/configs/providersCatalog'
import { CheckinProvidersTab } from '@/features/checkin/tabs/CheckinProvidersTab'
import { setLocale } from '@/i18n'
import type { BuiltinProvider, CheckinProvider } from '@/types/checkin'

vi.mock('@/api', () => ({
  createCheckinProvider: vi.fn(),
  updateCheckinProvider: vi.fn(),
  deleteCheckinProvider: vi.fn(),
  openWafLogin: vi.fn(),
  getWafCookieStatus: vi.fn().mockResolvedValue({ provider_id: 'p-1', has_cookie: false }),
}))

vi.mock('@/configs/surfaceNotify', () => ({
  surfaceNotify: {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    info: vi.fn(),
    confirm: vi.fn().mockResolvedValue(true),
  },
}))

const projectCatalogEntry = (entry: CatalogProviderEntry): BuiltinProvider | null => {
  const checkin = entry.checkin
  if (!checkin) return null
  return {
    id: entry.id,
    name: entry.name,
    description: entry.description,
    domain: entry.domain,
    base_url: checkin.baseUrl,
    checkin_path: checkin.checkinPath ?? undefined,
    dialect: checkin.dialect,
    login_path: checkin.loginPath,
    status_path: checkin.statusPath,
    checkin_status_path: checkin.checkinStatusPath,
    website_url: entry.websiteUrl,
    aliases: entry.aliases,
    tags: entry.tags,
    source_repo: entry.sourceRepo,
    catalog_updated_at: entry.catalogUpdatedAt,
    maintenance_status: entry.maintenanceStatus,
    balance_path: checkin.balancePath,
    user_info_path: checkin.userInfoPath,
    auth_header: checkin.authHeader,
    auth_prefix: checkin.authPrefix,
    supports_checkin: checkin.supportsCheckin,
    requires_waf_bypass: checkin.requiresWafBypass,
    requires_cf_clearance: checkin.requiresCfClearance,
    checkin_bugged: checkin.checkinBugged,
    icon: entry.icon,
    category: entry.checkinCategory ?? 'standard',
  }
}

const catalogBuiltins: BuiltinProvider[] = PROVIDERS_CATALOG.providers
  .map(projectCatalogEntry)
  .filter((entry): entry is BuiltinProvider => entry !== null)

const makeBuiltin = (overrides: Partial<BuiltinProvider>): BuiltinProvider => ({
  id: 'builtin-fixture-default',
  name: 'Fixture Relay',
  description: 'Fixture description',
  domain: 'fixture.invalid',
  base_url: 'https://fixture.invalid',
  balance_path: '/api/user/self',
  user_info_path: '/api/user/self',
  auth_header: 'Authorization',
  auth_prefix: 'Bearer ',
  supports_checkin: true,
  requires_waf_bypass: false,
  requires_cf_clearance: false,
  checkin_bugged: false,
  icon: 'F',
  category: 'standard',
  ...overrides,
})

const makeProvider = (overrides: Partial<CheckinProvider>): CheckinProvider => ({
  id: 'p-1',
  name: 'Custom Relay',
  base_url: 'https://custom.invalid',
  checkin_path: '/api/user/checkin',
  balance_path: '/api/user/self',
  user_info_path: '/api/user/self',
  auth_header: 'Authorization',
  auth_prefix: 'Bearer ',
  enabled: true,
  created_at: '2026-12-18T00:00:00Z',
  ...overrides,
})

afterEach(() => {
  vi.clearAllMocks()
})

describe('CheckinProvidersTab catalog sync smoke', () => {
  it('renders all 96 catalog entries and exposes all 7 canonical dialect filters', async () => {
    await setLocale('zh-CN')
    const { container } = render(
      <CheckinProvidersTab providers={[]} builtinProviders={catalogBuiltins} />,
    )

    expect(catalogBuiltins).toHaveLength(96)
    expect(container.querySelectorAll('.checkin-providers__builtin-card')).toHaveLength(96)
    expect(container.textContent).toContain('(96)')

    for (const dialect of [
      'all',
      'newapi_v1',
      'newapi_legacy',
      'veloera',
      'wong',
      'sub2api',
      'self_auto',
      'cdk',
      'unspecified',
    ]) {
      expect(
        container.querySelector(`[data-dialect-filter="${dialect}"]`),
        `missing dialect filter ${dialect}`,
      ).not.toBeNull()
    }

    const sub2apiFilter = container.querySelector<HTMLButtonElement>(
      '[data-dialect-filter="sub2api"]',
    )
    fireEvent.click(sub2apiFilter!)
    expect(container.querySelectorAll('.checkin-providers__builtin-card')).toHaveLength(11)
    expect(container.textContent).toContain('Sub2API')

    const wongFilter = container.querySelector<HTMLButtonElement>('[data-dialect-filter="wong"]')
    fireEvent.click(wongFilter!)
    expect(container.querySelectorAll('.checkin-providers__builtin-card')).toHaveLength(1)
    expect(container.textContent).toContain('Wong')

    const veloeraFilter = container.querySelector<HTMLButtonElement>(
      '[data-dialect-filter="veloera"]',
    )
    fireEvent.click(veloeraFilter!)
    expect(container.querySelectorAll('.checkin-providers__builtin-card')).toHaveLength(0)
    expect(container.textContent).toContain('没有匹配的内置提供商')

    const clearButton = container.querySelector<HTMLButtonElement>(
      '.checkin-providers__clear-filters',
    )
    expect(clearButton).not.toBeNull()
    fireEvent.click(clearButton!)
    expect(container.querySelectorAll('.checkin-providers__builtin-card')).toHaveLength(96)
  })

  it('searches by aliases and tags and renders Veloera/Wong/Sub2API badges with safe fallbacks', async () => {
    await setLocale('en-US')
    const onAddBuiltin = vi.fn()
    const fixtures: BuiltinProvider[] = [
      makeBuiltin({
        id: 'builtin-vel',
        name: 'Alpha Site',
        domain: 'alpha.invalid',
        description: 'Veloera check-in endpoint',
        dialect: 'veloera',
        login_path: '/sign-in',
        status_path: '/api/status',
        checkin_status_path: '/api/user/check_in_status',
        aliases: ['VelAlias'],
        tags: ['vel-tag'],
        source_repo: 'example/veloera-sources',
        catalog_updated_at: '2026-12-18',
        maintenance_status: 'degraded',
        website_url: 'https://alpha.invalid/home',
      }),
      makeBuiltin({
        id: 'builtin-sub',
        name: 'Beta Site',
        domain: 'beta.invalid',
        description: 'Sub2API relay',
        dialect: 'sub2api',
        maintenance_status: 'migrated',
        website_url: 'javascript:alert(1)',
      }),
      makeBuiltin({
        id: 'builtin-maint',
        name: 'Gamma Site',
        domain: 'gamma.invalid',
        description: 'No metadata fallback fixture',
        maintenance_status: 'maintenance',
      }),
    ]

    const { container } = render(
      <CheckinProvidersTab
        providers={[]}
        builtinProviders={fixtures}
        onAddBuiltin={onAddBuiltin}
      />,
    )

    expect(container.textContent).toContain('Veloera')
    expect(container.textContent).toContain('Sub2API')
    expect(container.textContent).toContain('Degraded')
    expect(container.textContent).toContain('Migrated')
    expect(container.textContent).toContain('Maintenance')
    expect(container.textContent).toContain('Unspecified')
    expect(container.textContent).toContain('example/veloera-sources')
    expect(container.textContent).toContain('Built-in catalog')
    expect(container.textContent).toContain('/sign-in')
    expect(container.textContent).toContain('/api/status')
    expect(container.textContent).toContain('/api/user/check_in_status')

    const safeLink = container.querySelector<HTMLAnchorElement>('a[href="https://alpha.invalid/home"]')
    expect(safeLink).not.toBeNull()
    expect(safeLink?.getAttribute('rel')).toContain('noopener')
    expect(container.querySelector('a[href^="javascript:"]')).toBeNull()

    const searchInput = container.querySelector<HTMLInputElement>(
      '.checkin-providers__search-input',
    )
    expect(searchInput).not.toBeNull()
    fireEvent.change(searchInput!, { target: { value: 'velalias' } })
    expect(container.querySelectorAll('.checkin-providers__builtin-card')).toHaveLength(1)
    expect(container.textContent).toContain('Alpha Site')

    fireEvent.change(searchInput!, { target: { value: 'vel-tag' } })
    expect(container.querySelectorAll('.checkin-providers__builtin-card')).toHaveLength(1)
    expect(container.textContent).toContain('Alpha Site')

    const addButton = container.querySelector<HTMLButtonElement>(
      '.checkin-providers__builtin-card .checkin-providers__primary-button',
    )
    fireEvent.click(addButton!)
    expect(onAddBuiltin).toHaveBeenCalledWith('builtin-vel')
  })

  it('shows resolved dialect, maintenance status, and source repo on added builtin cards only', async () => {
    await setLocale('zh-CN')
    const linkedBuiltin = makeBuiltin({
      id: 'builtin-linked',
      name: 'Linked Hub',
      dialect: 'sub2api',
      source_repo: 'example/catalog',
      maintenance_status: 'active',
    })
    const { container } = render(
      <CheckinProvidersTab
        providers={[
          makeProvider({
            id: 'p-linked',
            name: 'My Renamed Hub',
            builtin_id: 'builtin-linked',
          }),
          makeProvider({
            id: 'p-custom',
            name: 'Private Custom Site',
          }),
        ]}
        builtinProviders={[linkedBuiltin]}
      />,
    )

    const cards = Array.from(container.querySelectorAll('.checkin-providers__provider-card'))
    expect(cards).toHaveLength(2)
    expect(cards[0].textContent).toContain('Sub2API')
    expect(cards[0].textContent).toContain('正常')
    expect(cards[0].textContent).toContain('example/catalog')
    expect(cards[1].textContent).not.toContain('Sub2API')
    expect(cards[1].textContent).not.toContain('example/catalog')
  })

  it('shows CF badge for requires_cf_clearance and deduplicates repeated tags', async () => {
    await setLocale('zh-CN')
    const cfBuiltin = makeBuiltin({
      id: 'builtin-cf-site',
      name: 'CF Protected',
      requires_cf_clearance: true,
      tags: ['relay', 'relay', 'cf'],
    })
    const { container } = render(
      <CheckinProvidersTab providers={[]} builtinProviders={[cfBuiltin]} />,
    )

    const card = container.querySelector('[data-provider-id="builtin-cf-site"]')
    expect(card).not.toBeNull()
    expect(card?.querySelector('[data-requires-cf-clearance="true"]')?.textContent).toBe('CF')
    expect(card?.querySelectorAll('.checkin-providers__chip')).toHaveLength(2)
  })
})
