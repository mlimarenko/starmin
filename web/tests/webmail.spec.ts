import { randomUUID } from 'node:crypto'
import { test, expect, login, nativeContext, sdk } from './native-context'
import { translate } from '../src/i18n'

test('anonymous mail requires the personal sign-in route', async ({ page }) => {
  await page.goto('/mail')
  await expect.poll(() => new URL(page.url()).pathname).toBe('/sign-in')
})

test('the header stays usable on a constrained viewport', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await login(page)
  await page.goto('/mail')
  // The navigation must not overlap the action buttons: an interceptable click fails here.
  const themeButton = page.locator('header button:has(.lucide-sun-moon)')
  await expect(themeButton).toBeVisible()
  await themeButton.click()
  await expect(page.getByRole('menu').first()).toBeVisible()
  await page.keyboard.press('Escape')
  // Every destination stays reachable in the wrapped row, and the page never scrolls sideways.
  await expect(page.locator('header nav a').first()).toBeVisible()
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  )
  expect(overflow).toBeLessThanOrEqual(1)
})

test('mail pane widths support keyboard resize, persisted reset and the mobile reader', async ({
  page,
  session,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/mail')
  const panels = page.locator('[data-slot="resizable-panel"]')
  const folders = page.getByRole('separator', {
    name: translate('en', 'personalMail.resizeFolders'),
    exact: true,
  })
  const messages = page.getByRole('separator', {
    name: translate('en', 'personalMail.resizeMessages'),
    exact: true,
  })
  await expect(panels).toHaveCount(3)
  await expect(messages).toBeVisible()
  const folderWidth = () =>
    panels.first().evaluate((element) => element.getBoundingClientRect().width)
  await folders.focus()
  await page.keyboard.press('End')
  await expect.poll(folderWidth).toBeCloseTo(320, 0)
  await page.reload()
  await expect.poll(folderWidth).toBeCloseTo(320, 0)
  await folders.dblclick()
  await expect.poll(folderWidth).toBeCloseTo(208, 0)
  await page.reload()
  await expect.poll(folderWidth).toBeCloseTo(208, 0)
  await folders.focus()
  await page.keyboard.press('Home')
  await expect.poll(folderWidth).toBeCloseTo(160, 0)
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(page.getByRole('separator')).toHaveCount(0)
  const message = await sdk.userMailMessage({
    client: session.client,
    path: { id: session.user.messageId },
  })
  expect(message.response?.status).toBe(200)
  await page.getByText(message.data!.subject!, { exact: true }).first().click()
  const list = page.getByRole('region', {
    name: translate('en', 'personalMail.messageList'),
    exact: true,
    includeHidden: true,
  })
  await expect(
    page.getByRole('region', { name: translate('en', 'personalMail.reader'), exact: true }),
  ).toBeVisible()
  await expect(list).toHaveCount(1)
  await expect(list).toBeHidden()
  await page.getByRole('button', { name: translate('en', 'common.back'), exact: true }).click()
  await expect(list).toBeVisible()
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    ),
  ).toBeLessThanOrEqual(1)
})

test('failed cold reads recover through Retry without false empty states', async ({ page }) => {
  await login(page)
  await page.goto('about:blank')
  const paths = new Set([
    '/api/v1/mail/folders',
    '/api/v1/contacts',
    '/api/v1/contacts/address-books',
    '/api/v1/calendar/calendars',
  ])
  const origin = nativeContext().origins.user
  let unavailable = true
  const reads = new Map<string, number>()
  // Authentication stays native; only these data-read responses are unavailable.
  await page.route(
    (url) => url.origin === origin && paths.has(url.pathname),
    (route) => {
      const path = new URL(route.request().url()).pathname
      reads.set(path, (reads.get(path) ?? 0) + 1)
      if (!unavailable) return route.continue()
      return route.fulfill({
        status: 502,
        json: {
          code: 'stalwart.unavailable',
          message: 'Stalwart is unavailable or returned an error',
        },
      })
    },
  )
  for (const surface of ['mail', 'contacts', 'calendar']) {
    unavailable = true
    await page.goto(`/${surface}`)
    await expect(page.getByText('The mail server is unavailable.', { exact: true })).toBeVisible()
    for (const text of [
      'No messages in this folder.',
      'No contacts yet',
      '0 contacts',
      'Create a calendar to get started.',
      'No events in this period.',
    ])
      await expect(page.getByText(text, { exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Sign out', exact: true })).toBeVisible()
    if (surface === 'contacts') {
      await page.getByRole('button', { name: 'New contact', exact: true }).click()
      const dialog = page.getByRole('dialog')
      await expect(dialog.getByRole('alert')).toBeVisible()
      await expect(dialog.getByText('Create an address book first', { exact: true })).toHaveCount(0)
      await expect(dialog.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
    }
    await page.screenshot({
      path: test.info().outputPath(`${surface}-unavailable.png`),
      fullPage: true,
    })
    if (surface === 'contacts')
      await page.getByRole('dialog').getByRole('button', { name: 'Cancel', exact: true }).click()
    const recoveredPaths =
      surface === 'mail'
        ? ['/api/v1/mail/folders']
        : surface === 'contacts'
          ? ['/api/v1/contacts', '/api/v1/contacts/address-books']
          : ['/api/v1/calendar/calendars']
    const before = new Map(reads)
    unavailable = false
    await Promise.all([
      ...recoveredPaths.map((path) =>
        page.waitForResponse((response) => {
          const url = new URL(response.url())
          return url.origin === origin && url.pathname === path && response.status() === 200
        }),
      ),
      page.getByRole('button', { name: 'Retry', exact: true }).click(),
    ])
    await expect(page.getByText('The mail server is unavailable.', { exact: true })).toHaveCount(0)
    for (const path of recoveredPaths) expect(reads.get(path)).toBe((before.get(path) ?? 0) + 1)
    await page.screenshot({
      path: test.info().outputPath(`${surface}-recovered.png`),
      fullPage: true,
    })
  }
})

test('own seeded mail, folders and keyboard navigation render through native OAuth', async ({
  page,
  session,
}) => {
  const folders = await sdk.userMailFolders({ client: session.client })
  expect(folders.response?.status).toBe(200)
  expect(folders.data?.some((folder) => folder.id === session.user.mailboxIds.inbox)).toBe(true)
  const message = await sdk.userMailMessage({
    client: session.client,
    path: { id: session.user.messageId },
  })
  expect(message.response?.status).toBe(200)
  expect(message.data?.text_body).toContain('Public isolated inbound fixture message.')
  await page.goto('/mail')
  await expect(page.getByText(message.data!.subject!, { exact: true }).first()).toBeVisible()
  await page.getByText(message.data!.subject!, { exact: true }).first().click()
  await expect(
    page
      .getByRole('region', { name: 'Message reader' })
      .getByText('Public isolated inbound fixture message.', { exact: true }),
  ).toBeVisible()
  await page.keyboard.press('Tab')
  expect(await page.evaluate(() => document.activeElement !== document.body)).toBe(true)
  await page.screenshot({ path: test.info().outputPath('authenticated-mail.png'), fullPage: true })

  const name = `Acceptance ${randomUUID()}`
  const created = await sdk.userMailCreateFolder({ client: session.client, body: { name } })
  expect(created.response?.status).toBe(200)
  expect(created.data?.id).toBeTruthy()
  const id = created.data!.id
  try {
    const renamed = await sdk.userMailRenameFolder({
      client: session.client,
      path: { id },
      body: { name: `${name} renamed` },
    })
    expect(renamed.response?.status).toBe(200)
    const listed = await sdk.userMailFolders({ client: session.client })
    expect(listed.data?.find((folder) => folder.id === id)?.name).toBe(`${name} renamed`)
  } finally {
    const removed = await sdk.userMailDeleteFolder({ client: session.client, path: { id } })
    expect(removed.response?.ok).toBe(true)
  }
})
