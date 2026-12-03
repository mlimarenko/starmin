import { randomUUID } from 'node:crypto'
import type { BulkResponse, PageAccountSummary } from '../src/api/generated/types.gen'
import { adminLogin, adminRead, adminText, test, expect } from './admin-context'
import { nativeContext } from './native-context'

test('native destructive bulk refuses incorrect counts and deletes only the confirmed selection', async ({
  page,
}) => {
  await adminLogin(page, 'en')
  const origin = nativeContext().origins.admin
  const profile = await (await page.request.get('/api/v1/auth/me')).json()
  const headers = { 'X-CSRF-Token': profile.csrf_token as string, Origin: origin }
  const prefix = `bulk-delete-${randomUUID().slice(0, 8)}`
  const domain = nativeContext().users[0].email.split('@')[1]
  const targets: { id: string; email: string }[] = []
  try {
    for (let index = 0; index < 2; index++) {
      const email = `${prefix}-${index}@${domain}`
      const response = await page.request.post('/api/v1/lists', {
        headers,
        data: { email, members: [] },
      })
      expect(response.status()).toBe(201)
      const list = await response.json()
      targets.push({ id: list.id, email })
    }
    await page.goto(`/lists?q=${prefix}`)
    await expect(page.getByRole('link', { name: targets[0].email, exact: true })).toBeVisible()
    await page
      .getByRole('checkbox', { name: adminText('en', 'common.selectAllRows'), exact: true })
      .click()
    const actions = page.getByRole('group', {
      name: adminText('en', 'common.actions'),
      exact: true,
    })
    const remove = actions.getByRole('button', {
      name: adminText('en', 'common.delete'),
      exact: true,
    })
    await actions.getByRole('button', { name: adminText('en', 'mailboxes.bulk.clear') }).focus()
    await page.keyboard.press('Tab')
    await expect(remove).toBeFocused()
    await remove.press('Enter')
    const dialog = page.getByRole('alertdialog')
    const confirm = dialog.getByRole('button', {
      name: adminText('en', 'common.confirm'),
      exact: true,
    })
    const input = dialog.getByLabel(adminText('en', 'common.confirmCount', { count: 2 }), {
      exact: true,
    })
    await expect(confirm).toBeDisabled()
    await input.fill('1')
    await expect(confirm).toBeDisabled()
    for (const target of targets)
      expect((await page.request.get(`/api/v1/lists/${target.id}`)).status()).toBe(200)
    await input.fill('2')
    await expect(confirm).toBeEnabled()
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
      ),
    ).toBe(true)
    await page.screenshot({ path: test.info().outputPath('bulk-delete-typed-confirmation.png') })
    await confirm.click()
    await expect(
      page
        .getByRole('status')
        .filter({ hasText: adminText('en', 'common.bulkSucceeded', { count: 2 }) }),
    ).toBeVisible()
    for (const target of targets)
      expect((await page.request.get(`/api/v1/lists/${target.id}`)).status()).toBe(404)
  } finally {
    for (const target of targets) {
      if ((await page.request.get(`/api/v1/lists/${target.id}`)).status() === 404) continue
      expect(
        (
          await page.request.delete(
            `/api/v1/lists/${target.id}?confirm=${encodeURIComponent(target.email)}`,
            { headers },
          )
        ).status(),
      ).toBe(204)
    }
  }
})

test('native bulk mailboxes retain every selected row beyond 100 across pages and request batches', async ({
  page,
}) => {
  test.setTimeout(180_000)
  await adminLogin(page, 'en')
  const origin = nativeContext().origins.admin
  const profile = await (await page.request.get('/api/v1/auth/me')).json()
  const headers = { 'X-CSRF-Token': profile.csrf_token as string, Origin: origin }
  const prefix = `bulk-${randomUUID().slice(0, 8)}`
  const domain = nativeContext().users[0].email.split('@')[1]
  const targets: { id: string; email: string }[] = []
  try {
    for (let index = 0; index < 101; index++) {
      const email = `${prefix}-${String(index).padStart(3, '0')}@${domain}`
      const response = await page.request.post('/api/v1/accounts', {
        headers,
        data: { email, quota_bytes: 1024 ** 2 },
      })
      expect(response.status()).toBe(201)
      const account = await response.json()
      targets.push({ id: account.id, email })
    }

    // The machine API accepts the whole selection, not just the first packet.
    const direct = await page.request.post('/api/v1/accounts/bulk', {
      headers,
      data: {
        ids: targets.map((target) => target.id),
        action: { type: 'quota', quota_bytes: 5 * 1024 ** 2 },
      },
    })
    expect(direct.status()).toBe(200)
    const directResult = (await direct.json()) as BulkResponse
    expect(directResult.succeeded).toBe(101)
    expect(directResult.failed).toBe(0)
    expect(directResult.results.map((result) => result.id)).toEqual(
      targets.map((target) => target.id),
    )

    await page.goto(`/mailboxes?q=${prefix}&per_page=50`)
    const selectPage = page.getByRole('checkbox', {
      name: adminText('en', 'common.selectAllRows'),
      exact: true,
    })
    const next = page.getByRole('button', { name: adminText('en', 'common.next'), exact: true })
    for (const index of [0, 50, 100]) {
      await expect(
        page.getByRole('link', { name: targets[index].email, exact: true }),
      ).toBeVisible()
      await selectPage.click()
      if (index < 100) await next.click()
    }
    await expect(
      page.getByText(adminText('en', 'common.selectedCount', { count: 101 }), { exact: true }),
    ).toBeVisible()

    const actions = page.getByRole('group', {
      name: adminText('en', 'mailboxes.bulk.actions'),
      exact: true,
    })
    await actions.getByRole('button', { name: adminText('en', 'mailboxes.bulk.clear') }).focus()
    await page.keyboard.press('Tab')
    await expect(
      actions.getByRole('button', { name: adminText('en', 'mailboxes.bulk.lock'), exact: true }),
    ).toBeFocused()
    const downloadEvent = page.waitForEvent('download')
    await actions
      .getByRole('button', { name: adminText('en', 'common.exportCsv'), exact: true })
      .click()
    const stream = await (await downloadEvent).createReadStream()
    expect(stream).not.toBeNull()
    const chunks: Buffer[] = []
    for await (const chunk of stream!) chunks.push(Buffer.from(chunk))
    const csv = Buffer.concat(chunks).toString('utf8')
    for (const target of targets) expect(csv).toContain(target.email)

    const packetSizes: number[] = []
    page.on('request', (request) => {
      if (
        request.method() === 'POST' &&
        new URL(request.url()).pathname === '/api/v1/accounts/bulk'
      ) {
        packetSizes.push((request.postDataJSON() as { ids: string[] }).ids.length)
      }
    })
    await page
      .getByRole('button', { name: adminText('en', 'mailboxes.bulk.quota'), exact: true })
      .click()
    const dialog = page.getByRole('alertdialog')
    await dialog.locator('input').fill('4')
    await dialog.getByRole('combobox').click()
    await page.getByRole('option', { name: 'MiB', exact: true }).click()
    await dialog
      .getByRole('button', { name: adminText('en', 'common.confirm'), exact: true })
      .click()
    await expect(
      page
        .getByRole('status')
        .filter({ hasText: adminText('en', 'common.bulkSucceeded', { count: 101 }) }),
    ).toBeVisible({ timeout: 30_000 })
    expect(packetSizes).toEqual([100, 1])
    const current = await adminRead<PageAccountSummary>(
      page,
      `/api/v1/accounts?q=${prefix}&per_page=500`,
    )
    expect(current.items).toHaveLength(101)
    expect(current.items.every((account) => account.quota_bytes === 4 * 1024 ** 2)).toBe(true)
    const tableRegion = page.getByRole('region', {
      name: adminText('en', 'mailboxes.tableRegion'),
      exact: true,
    })
    expect(await tableRegion.evaluate((node) => node.clientHeight)).toBeGreaterThanOrEqual(128)
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
      ),
    ).toBe(true)
    await page.screenshot({ path: test.info().outputPath('bulk-selection-beyond-100.png') })
  } finally {
    for (const target of targets) {
      const response = await page.request.delete(
        `/api/v1/accounts/${target.id}?confirm=${encodeURIComponent(target.email)}`,
        { headers },
      )
      expect(response.status()).toBe(200)
    }
  }
})
