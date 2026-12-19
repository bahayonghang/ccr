import { memo, useCallback } from 'react'
import type { UseFormRegisterReturn } from 'react-hook-form'
import { KNOWN_CATALOG_DIALECTS } from '@/configs/providersCatalog'
import { Badge, SIcon } from '@/ui'
import type {
  CatalogDialectFilter,
  CatalogDialectKey,
} from '../lib/builtinProviderLookup'

export const DIALECT_LABEL_KEYS: Record<CatalogDialectKey, string> = {
  newapi_v1: 'checkin.providers.dialect.newapi_v1',
  newapi_legacy: 'checkin.providers.dialect.newapi_legacy',
  veloera: 'checkin.providers.dialect.veloera',
  wong: 'checkin.providers.dialect.wong',
  sub2api: 'checkin.providers.dialect.sub2api',
  self_auto: 'checkin.providers.dialect.self_auto',
  cdk: 'checkin.providers.dialect.cdk',
  unspecified: 'checkin.providers.dialect.unspecified',
}

interface BuiltinCatalogToolbarProps {
  hasQuery: boolean
  dialect: CatalogDialectFilter
  totalCount: number
  dialectCounts: Record<CatalogDialectKey, number>
  searchInputProps: UseFormRegisterReturn<'query'>
  tLabel: (key: string) => string
  onDialectChange: (value: CatalogDialectFilter) => void
  onClearFilters: () => void
}

const DialectFilterChip = memo(function DialectFilterChip({
  value,
  label,
  count,
  active,
  onSelect,
}: {
  value: CatalogDialectFilter
  label: string
  count: number
  active: boolean
  onSelect: (value: CatalogDialectFilter) => void
}) {
  const handleClick = useCallback(() => onSelect(value), [onSelect, value])
  return (
    <Badge
      mode="interactive"
      tone={active ? 'accent' : 'neutral'}
      aria-pressed={active}
      data-dialect-filter={value}
      onClick={handleClick}
    >
      {`${label} (${count})`}
    </Badge>
  )
})

export const BuiltinCatalogToolbar = memo(function BuiltinCatalogToolbar({
  hasQuery,
  dialect,
  totalCount,
  dialectCounts,
  searchInputProps,
  tLabel,
  onDialectChange,
  onClearFilters,
}: BuiltinCatalogToolbarProps) {
  const hasActiveFilters = hasQuery || dialect !== 'all'
  const showUnspecified = dialectCounts.unspecified > 0 || dialect === 'unspecified'

  return (
    <div className="checkin-providers__toolbar" role="search">
      <div className="checkin-providers__search-row">
        <div className="checkin-providers__search-box">
          <SIcon name="Search" size="w-4 h-4" className="text-text-muted" />
          <input
            type="search"
            className="checkin-providers__search-input"
            placeholder={tLabel('checkin.providers.searchPlaceholder')}
            aria-label={tLabel('checkin.providers.searchPlaceholder')}
            {...searchInputProps}
          />
        </div>
        {hasActiveFilters ? (
          <button
            type="button"
            className="checkin-providers__clear-filters"
            onClick={onClearFilters}
          >
            {tLabel('checkin.providers.clearFilters')}
          </button>
        ) : null}
      </div>
      <div
        className="checkin-providers__dialect-filters"
        role="group"
        aria-label={tLabel('checkin.providers.dialectFilterLabel')}
      >
        <DialectFilterChip
          value="all"
          label={tLabel('checkin.providers.dialectAll')}
          count={totalCount}
          active={dialect === 'all'}
          onSelect={onDialectChange}
        />
        {KNOWN_CATALOG_DIALECTS.map((key) => (
          <DialectFilterChip
            key={key}
            value={key}
            label={tLabel(DIALECT_LABEL_KEYS[key])}
            count={dialectCounts[key]}
            active={dialect === key}
            onSelect={onDialectChange}
          />
        ))}
        {showUnspecified ? (
          <DialectFilterChip
            value="unspecified"
            label={tLabel(DIALECT_LABEL_KEYS.unspecified)}
            count={dialectCounts.unspecified}
            active={dialect === 'unspecified'}
            onSelect={onDialectChange}
          />
        ) : null}
      </div>
    </div>
  )
})
