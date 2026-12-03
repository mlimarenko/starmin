import { randomUUID } from 'node:crypto'
import type { Page } from '@playwright/test'
import type {
  AccountDetail,
  BlockedIps,
  ListDetail,
  PageAuditEntry,
} from '../src/api/generated/types.gen'
import type { Language } from '../src/i18n'
import {
  adminCredentialStep,
  adminLogin,
  adminRead,
  adminMutation as mutation,
  adminSieveSource,
  adminErrorText,
  adminText as translate,
  test,
  expect,
} from './admin-context'
import { nativeContext } from './native-context'
import { nativeJmap } from './native-tls'

function button(page: Page, language: Language, key: string) {
  return page.getByRole('button', { name: translate(language, key), exact: true })
}

async function selectDomain(page: Page, language: Language) {
  const domain = nativeContext().users[0].email.split('@')[1]
  await page
    .getByRole('combobox', { name: translate(language, 'mailboxes.domain'), exact: true })
    .click()
  await page.getByRole('option', { name: domain, exact: true }).click()
  return domain
}

async function confirmDelete(
  page: Page,
  language: Language,
  email: string,
  input: string,
  path: string,
  status: number,
) {
  const dialog = page.getByRole('alertdialog')
  const remove = dialog.getByRole('button', {
    name: translate(language, 'common.delete'),
    exact: true,
  })
  await expect(remove).toBeDisabled()
  await page.locator(input).fill('not-the-confirmation@example.org')
  await expect(remove).toBeDisabled()
  await page.locator(input).fill(email)
  await mutation(page, path, 'DELETE', () => remove.click(), status)
  await expect(dialog).toBeHidden()
}

test('a long IP block table uses the viewport without scrolling its pagination away', async ({
  page,
}) => {
  const language = 'ru'
  await adminLogin(page, language)
  const blocks: BlockedIps = {
    items: Array.from({ length: 60 }, (_, index) => ({
      id: String(index),
      address: `192.0.2.${index + 1}`,
      reason: 'scan',
      created_at: '2026-01-01T00:00:00Z',
      expires_at: null,
    })),
  }
  await page.route('**/api/v1/server/blocked-ips', (route) => route.fulfill({ json: blocks }))
  await page.goto('/server?tab=blocked-ips')

  const table = page.getByRole('region', { name: translate(language, 'common.tableRegion') })
  const rows = table.locator('tbody tr')
  const size = page.getByRole('combobox', { name: translate(language, 'pagination.perPage') })
  await expect(rows).toHaveCount(25)
  await size.click()
  await page.getByRole('option', { name: '500', exact: true }).click()
  await expect(rows).toHaveCount(blocks.items.length)

  const viewport = await table.evaluate((region) => {
    const main = region.closest('main')!
    const footer = region.parentElement!.querySelector('nav')!
    const header = region.querySelector('thead')!
    const initialTop = header.getBoundingClientRect().top
    region.scrollTop = region.scrollHeight
    return {
      remainingBelowFooter:
        main.getBoundingClientRect().bottom - footer.getBoundingClientRect().bottom,
      bottomPadding: parseFloat(getComputedStyle(main).paddingBottom),
      horizontalOverflow: main.scrollWidth - main.clientWidth,
      rowsScrolled: region.scrollTop > 0,
      headerShift: Math.abs(header.getBoundingClientRect().top - initialTop),
    }
  })
  expect(viewport.remainingBelowFooter).toBeGreaterThanOrEqual(0)
  expect(viewport.remainingBelowFooter).toBeLessThanOrEqual(viewport.bottomPadding + 2)
  expect(viewport.horizontalOverflow).toBeLessThanOrEqual(1)
  expect(viewport.rowsScrolled).toBe(true)
  expect(viewport.headerShift).toBeLessThanOrEqual(2)
})

for (const language of ['en', 'ru'] as const) {
  test.describe(`native administration ${language}`, () => {
    test.beforeEach(async ({ page }) => adminLogin(page, language))

    test('localized navigation, drawer keyboard dismissal, page size and persistent selection', async ({
      page,
      isMobile,
    }) => {
      await expect(page.locator('html')).toHaveAttribute('lang', language)
      if (isMobile) {
        const menu = button(page, language, 'nav.menu')
        await menu.focus()
        await page.keyboard.press('Enter')
        const drawer = page.getByRole('dialog')
        await expect(drawer).toBeVisible()
        await expect(
          drawer.getByRole('link', { name: translate(language, 'nav.audit'), exact: true }),
        ).toBeVisible()
        await page.keyboard.press('Escape')
        await expect(drawer).toBeHidden()
        await expect(menu).toBeFocused()
        await menu.click()
        await drawer
          .getByRole('link', { name: translate(language, 'nav.lists'), exact: true })
          .click()
        await expect(drawer).toBeHidden()
        await expect(
          page.getByRole('heading', { name: translate(language, 'lists.title'), exact: true }),
        ).toBeVisible()
        await page.goto('/mailboxes')
      } else {
        await page
          .getByRole('navigation')
          .getByRole('link', { name: translate(language, 'nav.lists'), exact: true })
          .click()
        await expect(
          page.getByRole('heading', { name: translate(language, 'lists.title'), exact: true }),
        ).toBeVisible()
        await page
          .getByRole('navigation')
          .getByRole('link', { name: translate(language, 'nav.mailboxes'), exact: true })
          .click()
      }
      const user = nativeContext().users[0]
      const checkbox = page.getByRole('checkbox', {
        name: translate(language, 'common.selectRow', { label: user.email }),
        exact: true,
      })
      await expect(checkbox).toBeVisible()

      const filters = button(page, language, 'common.filters')
      await filters.press('Enter')
      const toolbarDialog = page.getByRole('dialog', {
        name: translate(language, 'common.filters'),
        exact: true,
      })
      await expect(toolbarDialog).toBeVisible()
      const closeToolbar = async () => {
        await page.keyboard.press('Escape')
        await expect(toolbarDialog).toBeHidden()
        await expect(filters).toBeFocused()
      }

      const columnName = `${translate(language, 'common.filter')}: ${translate(language, 'mailboxes.address')}`
      if (!isMobile) await closeToolbar()
      const filterScope = isMobile ? toolbarDialog : page.getByRole('columnheader')
      const columnFilter = filterScope.getByRole('button', { name: columnName, exact: true })
      await columnFilter.press('Enter')
      const columnDialog = page.getByRole('dialog', { name: columnName, exact: true })
      await expect(columnDialog).toBeVisible()
      await page.keyboard.press('Escape')
      await expect(columnDialog).toBeHidden()
      await expect(columnFilter).toBeFocused()
      if (isMobile) await closeToolbar()

      await checkbox.click()
      await expect(checkbox).toBeChecked()
      const perPage = page.getByRole('combobox', {
        name: translate(language, 'pagination.perPage'),
        exact: true,
      })
      await perPage.click()
      await page.getByRole('option', { name: '50', exact: true }).click()
      await expect(page).toHaveURL(/per_page=50/)
      await expect(checkbox).toBeChecked()
      await expect(
        page.getByRole('button', {
          name: translate(language, 'pagination.pageNumber', { page: 1 }),
          exact: true,
        }),
      ).toHaveAttribute('aria-current', 'page')
      const region = page.getByRole('region', {
        name: translate(language, 'mailboxes.tableRegion'),
        exact: true,
      })
      await region.focus()
      await expect(region).toBeFocused()
      await page.keyboard.press('ArrowRight')
      if (isMobile)
        await expect.poll(() => region.evaluate((node) => node.scrollLeft)).toBeGreaterThan(0)
      // Pagination is outside the keyboard-scrollable table, and remains actionable.
      expect(await region.getByRole('combobox').count()).toBe(0)
      await expect(perPage).toBeVisible()
      await page.getByRole('searchbox').fill('no-such-public-fixture-mailbox')
      await expect(
        page.getByText(translate(language, 'common.selectedCount', { count: 1 }), { exact: true }),
      ).toBeHidden()
    })

    test('mailbox create, search, detail, description, quota, aliases, password, lock and confirmed delete', async ({
      page,
    }) => {
      const name = `acceptance-${randomUUID()}`
      await button(page, language, 'mailboxes.new').click()
      const domain = await selectDomain(page, language)
      const email = `${name}@${domain}`
      await page.locator('#new-mailbox-address').fill(name)
      await page.locator('#new-mailbox-description').fill('Public browser acceptance')
      await page.locator('#new-mailbox-quota').fill('1')
      await mutation(
        page,
        '/api/v1/accounts',
        'POST',
        () => button(page, language, 'common.create').click(),
        201,
      )
      await expect(page.getByRole('dialog')).toBeHidden()
      await page.getByRole('searchbox').fill(name)
      await page.getByRole('link', { name: email, exact: true }).click()
      await expect(page.getByRole('heading', { name: email, exact: true })).toBeVisible()
      const id = new URL(page.url()).pathname.split('/').pop()!
      const path = `/api/v1/accounts/${id}`
      const detail = () => adminRead<AccountDetail>(page, path)
      expect((await detail()).description).toBe('Public browser acceptance')
      expect((await detail()).quota_bytes).toBe(1024 ** 3)

      await page
        .getByRole('textbox', {
          name: translate(language, 'mailbox.descriptionLabel'),
          exact: true,
        })
        .fill('Edited browser description')
      await mutation(page, path, 'PATCH', () =>
        page
          .locator('section')
          .filter({ has: page.locator('#mailbox-description-label') })
          .getByRole('button', { name: translate(language, 'common.save'), exact: true })
          .click(),
      )
      expect((await detail()).description).toBe('Edited browser description')
      await page
        .getByRole('textbox', { name: translate(language, 'mailbox.quotaLabel'), exact: true })
        .fill('2')
      await mutation(page, path, 'PATCH', () =>
        page
          .locator('section')
          .filter({
            has: page.getByRole('textbox', {
              name: translate(language, 'mailbox.quotaLabel'),
              exact: true,
            }),
          })
          .getByRole('button', { name: translate(language, 'common.save'), exact: true })
          .click(),
      )
      expect((await detail()).quota_bytes).toBe(2 * 1024 ** 3)

      const alias = `alias-${name}@${domain}`
      await page
        .getByRole('textbox', { name: translate(language, 'mailbox.addAlias'), exact: true })
        .fill(alias)
      await mutation(page, path, 'PATCH', () => button(page, language, 'mailbox.addAlias').click())
      expect((await detail()).aliases).toContain(alias)
      await mutation(page, path, 'PATCH', () =>
        page
          .getByRole('button', {
            name: `${translate(language, 'common.delete')} ${alias}`,
            exact: true,
          })
          .click(),
      )
      expect((await detail()).aliases).not.toContain(alias)

      const taken = nativeContext().users[0].email
      await page
        .getByRole('textbox', { name: translate(language, 'mailbox.addAlias'), exact: true })
        .fill(taken)
      const rejection = await mutation(
        page,
        path,
        'PATCH',
        () => button(page, language, 'mailbox.addAlias').click(),
        409,
      )
      expect((await rejection.json()).code).toBe('address.taken')
      await expect(page.getByRole('alert')).toHaveText(adminErrorText(language, 'address.taken'))
      expect((await detail()).aliases).not.toContain(taken)

      // Generated passwords are visible in the dialog. Withhold errors from this whole interval.
      await adminCredentialStep(page, async () => {
        const supplied = `Isolated-fixture-only-${randomUUID()}`
        let resets = 0
        page.on('request', (request) => {
          if (new URL(request.url()).pathname === `${path}/password` && request.method() === 'PUT')
            resets++
        })
        await button(page, language, 'mailbox.setPassword').click()
        const dialog = page.getByRole('dialog')
        const password = dialog.locator('#new-password')
        await expect(password).toBeEditable()
        await password.fill(supplied)
        await dialog
          .getByRole('button', { name: translate(language, 'common.cancel'), exact: true })
          .click()
        expect(resets).toBe(0)
        await button(page, language, 'mailbox.setPassword').click()
        expect((await password.inputValue()) === supplied).toBe(false)
        await dialog
          .getByRole('button', { name: translate(language, 'mailboxes.generate'), exact: true })
          .click()
        await password.fill(supplied)
        const response = await mutation(
          page,
          `${path}/password`,
          'PUT',
          () =>
            page
              .getByRole('dialog')
              .getByRole('button', { name: translate(language, 'common.save'), exact: true })
              .click(),
          204,
        )
        expect(response.request().postDataJSON().password === supplied).toBe(true)
        expect(resets).toBe(1)
        await expect(page.getByRole('dialog')).toBeHidden()
      })
      expect((await detail()).has_password).toBe(true)
      await mutation(page, `${path}/lock`, 'PUT', () =>
        button(page, language, 'mailbox.lock').click(),
      )
      expect((await detail()).locked).toBe(true)
      await expect(button(page, language, 'mailbox.unlock')).toBeEnabled()
      await mutation(page, `${path}/lock`, 'PUT', () =>
        button(page, language, 'mailbox.unlock').click(),
      )
      expect((await detail()).locked).toBe(false)
      await expect(button(page, language, 'mailbox.lock')).toBeEnabled()
      await page.reload()
      await expect(
        page.getByRole('textbox', {
          name: translate(language, 'mailbox.descriptionLabel'),
          exact: true,
        }),
      ).toHaveValue('Edited browser description')
      await button(page, language, 'mailbox.delete').click()
      await confirmDelete(page, language, email, '#delete-confirm', path, 200)
      expect((await page.request.get(path)).status()).toBe(404)
      const audit = await adminRead<PageAuditEntry>(
        page,
        `/api/v1/audit?q=${encodeURIComponent(email)}`,
      )
      expect(audit.items.length).toBeGreaterThan(0)
      expect(audit.items.some((entry) => entry.action === 'account.delete')).toBe(true)
      await page.goto('/audit')
      await page.getByRole('searchbox').fill(email)
      await expect(
        page
          .getByRole('row')
          .filter({ has: page.getByRole('cell', { name: email, exact: true }) })
          .getByRole('cell', { name: 'account.delete', exact: true }),
      ).toBeVisible()
    })

    test('mailing list create, native-backed member and alias edits, removal and confirmed delete', async ({
      page,
    }) => {
      const name = `list-${randomUUID()}`
      await page.goto('/lists')
      await button(page, language, 'lists.new').click()
      const domain = await selectDomain(page, language)
      const email = `${name}@${domain}`
      const member = nativeContext().users[0].email
      await page.locator('#list-address').fill(name)
      await page.locator('#list-description').fill('Public acceptance list')
      await page.locator('#list-members').fill(member)
      await mutation(
        page,
        '/api/v1/lists',
        'POST',
        () => button(page, language, 'common.create').click(),
        201,
      )
      await expect(page.getByRole('dialog')).toBeHidden()
      await page.getByRole('searchbox').fill(name)
      await page.getByRole('link', { name: email, exact: true }).click()
      await expect(page.getByRole('heading', { name: email, exact: true })).toBeVisible()
      const id = new URL(page.url()).pathname.split('/').pop()!
      const path = `/api/v1/lists/${id}`
      const detail = () => adminRead<ListDetail>(page, path)
      expect((await detail()).members.map((item) => item.address)).toEqual([member])
      const external = 'external-member@example.org'
      await button(page, language, 'lists.addMembersToggle').click()
      await page.locator('#add-members').fill(external)
      await mutation(page, path, 'PATCH', () => button(page, language, 'lists.addMembers').click())
      expect((await detail()).members.map((item) => item.address)).toContain(external)
      await page.locator('#member-search').fill(external)
      await expect(page.getByText(external, { exact: true })).toBeVisible()
      await mutation(page, path, 'PATCH', () =>
        page
          .getByRole('button', {
            name: `${translate(language, 'lists.removeMember')} ${external}`,
            exact: true,
          })
          .click(),
      )
      expect((await detail()).members.map((item) => item.address)).not.toContain(external)
      const alias = `alias-${name}@${domain}`
      await page
        .getByRole('textbox', { name: translate(language, 'lists.aliasesLabel'), exact: true })
        .fill(alias)
      await mutation(page, path, 'PATCH', () => button(page, language, 'lists.addAlias').click())
      expect((await detail()).aliases).toContain(alias)
      await page.reload()
      await expect(page.getByText(alias, { exact: true })).toBeVisible()
      await mutation(page, path, 'PATCH', () =>
        page
          .getByRole('button', {
            name: `${translate(language, 'common.delete')} ${alias}`,
            exact: true,
          })
          .click(),
      )
      expect((await detail()).aliases).not.toContain(alias)
      await button(page, language, 'lists.delete').click()
      await confirmDelete(page, language, email, '#list-delete-confirm', path, 204)
      expect((await page.request.get(path)).status()).toBe(404)
    })

    test('forwarding, local copy and autoreply edits change the native active Sieve script', async ({
      page,
    }, testInfo) => {
      const user = nativeContext().users[0]
      const nativeScripts = async () => {
        const result = await nativeJmap(user, 'SieveScript/get', { ids: null })
        return result.list as { id: string; name: string; isActive: boolean; blobId: string }[]
      }
      // Fail closed: this test owns only a clean fixture user's managed script.
      expect((await nativeScripts()).filter((script) => script.isActive)).toEqual([])
      await page.goto(`/mailboxes/${user.accountId}`)
      await page
        .getByRole('tab', { name: translate(language, 'mailbox.forwarding'), exact: true })
        .click()
      const path = `/api/v1/accounts/${user.accountId}/rules`
      try {
        await page
          .getByRole('textbox', { name: translate(language, 'rules.addForward'), exact: true })
          .fill('forward@example.org')
        await button(page, language, 'rules.addForward').click()
        await page.locator('#keep-copy').click()
        await page.locator('#auto-reply').click()
        await page.locator('#auto-subject').fill('Public acceptance reply')
        await page.locator('#auto-body').fill('Public acceptance away message')
        await page.locator('#auto-interval').fill('2')
        await page.locator('#schedule-forward').click()
        await page.locator('#forward-start').fill('2026-10-05')
        await page.locator('#forward-end').fill('2026-10-06')
        await page.locator('#auto-start').fill('2026-10-05')
        await page.locator('#auto-end').fill('2026-10-06')
        await expect(page.locator('#forward-offset, #auto-offset')).toHaveCount(0)
        await expect(
          page.getByText(translate(language, 'rules.timeZoneHint', { zone: 'GMT+03:00' }), {
            exact: true,
          }),
        ).toHaveCount(2)
        expect(
          await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
        ).toBe(true)
        await page.screenshot({ path: testInfo.outputPath('rules-timezone.png'), fullPage: true })
        await mutation(page, path, 'PUT', () => button(page, language, 'common.save').click())
        const saved = await adminRead<import('../src/api/generated/types.gen').RulesView>(
          page,
          path,
        )
        expect(saved.default_utc_offset).toBe('+0300')
        expect(saved.rules?.forward_window?.utc_offset).toBe('+0300')
        expect(saved.rules?.auto_reply?.utc_offset).toBe('+0300')
        const active = (await nativeScripts()).filter((script) => script.isActive)
        expect(active).toHaveLength(1)
        expect(active[0].blobId).toBeTruthy()
        // Managed RulesView exposes the decoded model; raw source comes from native blob readback.
        const first = await adminSieveSource(user, active[0].blobId)
        expect(first).toContain('forward@example.org')
        expect(first).toContain('redirect "forward@example.org";')
        expect(first).not.toContain('redirect :copy')
        expect(first).toContain('Public acceptance away message')
        expect(first).toContain('vacation :days 2')
        expect(first).toContain('currentdate :zone "+0300"')
        await page.reload()
        await page
          .getByRole('tab', { name: translate(language, 'mailbox.forwarding'), exact: true })
          .click()
        await expect(page.locator('#keep-copy')).toHaveAttribute('aria-checked', 'false')
        await expect(page.locator('#auto-body')).toHaveValue('Public acceptance away message')
        await page.locator('#keep-copy').click()
        await page.locator('#auto-body').fill('Edited public away message')
        await mutation(page, path, 'PUT', () => button(page, language, 'common.save').click())
        const updated = (await nativeScripts()).filter((script) => script.isActive)
        expect(updated).toHaveLength(1)
        const second = await adminSieveSource(user, updated[0].blobId)
        expect(second).toContain('Edited public away message')
        expect(second).toContain('redirect :copy "forward@example.org";')
        expect(second).not.toContain('Public acceptance away message')
        expect(second).not.toBe(first)
        expect(second).toContain('currentdate :zone "+0300"')
      } finally {
        await mutation(
          page,
          path,
          'DELETE',
          () => button(page, language, 'rules.remove').click(),
          204,
        )
        expect((await nativeScripts()).filter((script) => script.isActive)).toEqual([])
      }
    })
  })
}
