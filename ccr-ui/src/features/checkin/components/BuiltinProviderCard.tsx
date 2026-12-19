import { memo, useCallback } from 'react'
import type { BuiltinProvider } from '@/types/checkin'
import { Badge, buttonClass, type BadgeTone } from '@/ui'
import {
  getSafeCatalogHttpsUrl,
  resolveMaintenanceStatus,
  resolveProviderDialect,
  type CatalogMaintenanceStatusKey,
} from '../lib/builtinProviderLookup'
import { DIALECT_LABEL_KEYS } from './BuiltinCatalogToolbar'

export const MAINTENANCE_META: Record<
  CatalogMaintenanceStatusKey,
  { labelKey: string; tone: BadgeTone }
> = {
  active: { labelKey: 'checkin.providers.maintenance.active', tone: 'success' },
  degraded: { labelKey: 'checkin.providers.maintenance.degraded', tone: 'warning' },
  maintenance: { labelKey: 'checkin.providers.maintenance.maintenance', tone: 'warning' },
  migrated: { labelKey: 'checkin.providers.maintenance.migrated', tone: 'accent' },
  unspecified: { labelKey: 'checkin.providers.maintenance.unspecified', tone: 'neutral' },
}

interface BuiltinProviderCardProps {
  provider: BuiltinProvider
  onAdd: (id: string) => void
  tLabel: (key: string) => string
}

export const BuiltinCatalogBadges = memo(function BuiltinCatalogBadges({
  builtin,
  tLabel,
  includeBuiltIn = false,
}: {
  builtin: BuiltinProvider
  tLabel: (key: string) => string
  includeBuiltIn?: boolean
}) {
  const dialectKey = resolveProviderDialect(builtin.dialect)
  const maintenanceKey = resolveMaintenanceStatus(builtin.maintenance_status)
  const maintenance = MAINTENANCE_META[maintenanceKey]

  return (
    <div className="checkin-providers__badge-row">
      {includeBuiltIn ? (
        <span className="checkin-providers__builtin-badge checkin-badge-pill">
          {tLabel('checkin.providers.builtInBadge')}
        </span>
      ) : null}
      <Badge tone="accent" data-dialect={dialectKey}>
        {tLabel(DIALECT_LABEL_KEYS[dialectKey])}
      </Badge>
      <Badge tone={maintenance.tone} data-maintenance-status={maintenanceKey}>
        {tLabel(maintenance.labelKey)}
      </Badge>
      {builtin.requires_waf_bypass ? (
        <Badge tone="warning">{tLabel('checkin.providers.requiresWafBypass')}</Badge>
      ) : null}
      {builtin.requires_cf_clearance ? (
        <Badge tone="warning" data-requires-cf-clearance="true">
          CF
        </Badge>
      ) : null}
    </div>
  )
})

const ProviderPathsDetails = memo(function ProviderPathsDetails({
  provider,
  tLabel,
}: {
  provider: BuiltinProvider
  tLabel: (key: string) => string
}) {
  const rows = [
    { labelKey: 'checkin.providers.loginPathLabel', value: provider.login_path },
    { labelKey: 'checkin.providers.statusPathLabel', value: provider.status_path },
    { labelKey: 'checkin.providers.checkinStatusPathLabel', value: provider.checkin_status_path },
  ].filter((item): item is { labelKey: string; value: string } => Boolean(item.value))

  if (rows.length === 0) return null

  return (
    <details className="checkin-providers__paths-details">
      <summary className="checkin-providers__paths-summary">
        {tLabel('checkin.providers.pathsSummary')}
      </summary>
      <dl className="checkin-providers__paths-list">
        {rows.map((row) => (
          <div key={row.labelKey} className="checkin-providers__paths-item">
            <dt>{tLabel(row.labelKey)}</dt>
            <dd>{row.value}</dd>
          </div>
        ))}
      </dl>
    </details>
  )
})

export const BuiltinProviderCard = memo(function BuiltinProviderCard({
  provider,
  onAdd,
  tLabel,
}: BuiltinProviderCardProps) {
  const handleAdd = useCallback(() => {
    onAdd(provider.id)
  }, [onAdd, provider.id])
  const safeWebsiteUrl = getSafeCatalogHttpsUrl(provider.website_url)
  const sourceText = provider.source_repo || tLabel('checkin.providers.sourceBuiltin')
  const aliases = provider.aliases ?? []
  const tags = Array.from(new Set(provider.tags ?? []))

  return (
    <div className="checkin-providers__builtin-card" data-provider-id={provider.id}>
      <div className="checkin-providers__builtin-card-header">
        <div className="checkin-providers__builtin-card-main">
          <span>{provider.icon}</span>
          <div className="checkin-providers__builtin-identity">
            <h3>{provider.name}</h3>
            {safeWebsiteUrl ? (
              <a
                className="checkin-providers__domain-link"
                href={safeWebsiteUrl}
                target="_blank"
                rel="noopener noreferrer"
              >
                {provider.domain}
              </a>
            ) : (
              <p className="checkin-providers__domain-text">{provider.domain}</p>
            )}
          </div>
        </div>
        <button
          type="button"
          className={buttonClass({
            variant: 'primary',
            className: 'checkin-providers__primary-button',
          })}
          onClick={handleAdd}
        >
          {tLabel('common.add')}
        </button>
      </div>
      <BuiltinCatalogBadges builtin={provider} tLabel={tLabel} includeBuiltIn />
      <p className="checkin-providers__description">{provider.description}</p>
      {aliases.length > 0 ? (
        <p className="checkin-providers__meta-line">
          <span>{`${tLabel('checkin.providers.aliasesLabel')}: `}</span>
          <span>{aliases.join(', ')}</span>
        </p>
      ) : null}
      {tags.length > 0 ? (
        <div className="checkin-providers__tag-list">
          {tags.map((tag) => (
            <span key={tag} className="checkin-providers__chip">
              {tag}
            </span>
          ))}
        </div>
      ) : null}
      <div className="checkin-providers__source-meta">
        <span>{`${tLabel('checkin.providers.sourceLabel')}: ${sourceText}`}</span>
        {provider.catalog_updated_at ? (
          <span>{`${tLabel('checkin.providers.updatedLabel')}: ${provider.catalog_updated_at}`}</span>
        ) : null}
      </div>
      <ProviderPathsDetails provider={provider} tLabel={tLabel} />
    </div>
  )
})
