import { fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter, Route, Routes } from 'react-router'
import { beforeAll, expect, it, vi } from 'vitest'
import { setLocale } from '@/i18n'
import { CheckinView } from '@/features/checkin/CheckinView'
import { CheckinAccountDashboardView } from '@/features/checkin/CheckinAccountDashboardView'
import { checkinNotify } from '@/features/checkin/lib/checkinNotify'
import * as api from '@/api'

vi.mock('@/api', () => ({
  listCheckinProviders: vi.fn().mockResolvedValue({ providers: [] }),
  listCheckinAccounts: vi.fn(),
  listCheckinRecords: vi.fn().mockResolvedValue({ records: [] }),
  getTodayCheckinStats: vi.fn().mockResolvedValue({}),
  listBuiltinProviders: vi.fn().mockResolvedValue({ providers: [] }),
  getCheckinAccountDashboard: vi.fn(),
  queryCheckinBalance: vi.fn(),
}))

vi.mock('@/features/checkin/lib/checkinNotify', () => ({
  checkinNotify: { success: vi.fn(), error: vi.fn() },
}))

const unit = 'quota · https://fixture.invalid'
const site = {
  id: 'local', provider_id: 'fixture', name: 'Local', enabled: true,
  latest_balance: 100, total_quota: 120, total_consumed: 20, balance_currency: unit,
}

beforeAll(async () => {
  await setLocale('en-US')
})

it.each([false, true])('keeps the three summary tiles dollar-only, with USD present = %s', async (usd) => {
  const accounts = [site]
  if (usd) accounts.push({
    ...site, id: 'other', balance_currency: 'USD', latest_balance: 2, total_quota: 5, total_consumed: 3,
  })
  vi.mocked(api.listCheckinAccounts).mockResolvedValue({ accounts })
  const { container } = render(<MemoryRouter><CheckinView /></MemoryRouter>)
  await waitFor(() => expect(container.querySelector('.checkin-view__stats')).not.toBeNull())
  const tiles = container.querySelector('.checkin-view__stats')!.textContent
  if (usd) {
    expect(tiles).toContain('$2.00')
    expect(tiles).toContain('$5.00')
    expect(tiles).toContain('$3.00')
  } else {
    expect(tiles).not.toContain('$')
  }
})

it('labels quota consistently in the account dashboard and the refresh receipt', async () => {
  vi.mocked(api.getCheckinAccountDashboard).mockResolvedValue({
    account: { ...site, used_quota: 20 },
    streak: { current_streak: 0, longest_streak: 0, total_check_in_days: 0 },
    calendar: { days: [], month_stats: { check_in_rate: 0 } },
    trend: { data_points: [] },
  })
  vi.mocked(api.queryCheckinBalance).mockResolvedValue({
    account_id: site.id, remaining_quota: 100, total_quota: 120, used_quota: 20, currency: unit,
  })
  const view = render(
    <MemoryRouter initialEntries={['/local']}>
      <Routes><Route path="/:accountId" element={<CheckinAccountDashboardView />} /></Routes>
    </MemoryRouter>,
  )
  await view.findByText(`${unit} 100.00`)
  fireEvent.click(view.getByText('Refresh balance'))
  await waitFor(() => expect(checkinNotify.success).toHaveBeenCalledWith(`Balance: ${unit} 100.00 (16.7% used)`))
  expect(checkinNotify.error).not.toHaveBeenCalled()
})
