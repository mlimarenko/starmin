import { randomUUID } from 'node:crypto'
import { test, expect, login, nativeContext, sdk } from './native-context'
import { nativeForeignPool, nativeJmap } from './native-tls'
import type { DeliveryRules, Preferences } from '../src/api/user-generated/types.gen'

test('a failed presentation read cannot hide local sign-out or cause a remount request loop', async ({
  page,
  session,
}) => {
  // Finish the OAuth landing document before measuring a fresh presentation read.
  await page.goto('about:blank')
  let reads = 0
  // This UI-boundary regression injects only the preferences response. Authentication,
  // mailbox reads and logout still use the real native fixture and local session store.
  await page.route('**/api/v1/preferences', async (route) => {
    reads += 1
    await route.fulfill({
      status: 502,
      json: {
        code: 'stalwart.unavailable',
        message: 'Stalwart is unavailable or returned an error',
      },
    })
  })
  await page.goto('/mail')
  const signOut = page.getByRole('button', { name: 'Sign out', exact: true })
  await expect(signOut).toBeVisible()
  await expect(page.getByText('Fixture inbound message', { exact: true }).first()).toBeVisible()
  expect(reads).toBe(1)
  await page.screenshot({
    path: test.info().outputPath('presentation-failure.png'),
    fullPage: true,
  })
  const loggedOut = page.waitForResponse(
    (response) =>
      new URL(response.url()).pathname === '/api/v1/auth/logout' &&
      response.request().method() === 'POST',
  )
  await signOut.click()
  expect((await loggedOut).status()).toBe(204)
  await expect(page).toHaveURL(/\/sign-in$/)
  expect((await sdk.me({ client: session.client })).response?.status).toBe(401)
  expect(
    (await page.context().cookies(nativeContext().origins.user)).some(
      (cookie) => cookie.name === '__Host-starmin_mail_session',
    ),
  ).toBe(false)
})

test('personal presentation saves, updates the shared cache and survives reload', async ({
  page,
  session,
}) => {
  const original = await sdk.userPreferencesGet({ client: session.client })
  expect(original.response?.status).toBe(200)
  expect(Boolean(original.data)).toBe(true)
  const restored: Preferences = { ...original.data!, locale: 'en' }
  try {
    // Start and finish in English; no later test inherits this test's locale or list options.
    expect(
      (await sdk.userPreferencesPut({ client: session.client, body: restored })).response?.status,
    ).toBe(200)
    await page.goto('/preferences')
    await expect(page.locator('#preferences-title')).toHaveText('Preferences')
    let preferenceReads = 0
    page.on('request', (request) => {
      if (new URL(request.url()).pathname === '/api/v1/preferences' && request.method() === 'GET')
        preferenceReads++
    })
    await page.locator('#preferences-theme').click()
    await page.getByRole('option', { name: 'Dark', exact: true }).click()
    await page.locator('#preferences-density').click()
    await page.getByRole('option', { name: 'Compact', exact: true }).click()
    await page.locator('#preferences-page-size').click()
    await page.getByRole('option', { name: '10', exact: true }).click()
    await page.locator('#preferences-default-folder').selectOption(session.user.mailboxIds.inbox)
    await page.locator('#preferences-locale').click()
    await page.getByRole('option', { name: 'Russian', exact: true }).click()
    const savedResponse = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/preferences' &&
        response.request().method() === 'PUT',
    )
    await page.getByRole('button', { name: 'Save preferences', exact: true }).click()
    expect((await savedResponse).status()).toBe(200)
    const expected: Preferences = {
      locale: 'ru',
      theme: 'dark',
      density: 'compact',
      messages_per_page: 10,
      default_folder: session.user.mailboxIds.inbox,
    }
    const persisted = await sdk.userPreferencesGet({ client: session.client })
    expect(persisted.response?.status).toBe(200)
    expect(persisted.data).toEqual(expected)
    await expect(page.locator('html')).toHaveAttribute('lang', 'ru')
    await expect(page.locator('html')).toHaveAttribute('data-density', 'compact')
    await expect(page.locator('html')).toHaveClass(/\bdark\b/)
    expect(preferenceReads, 'saved DTO must update shared presentation without another read').toBe(
      0,
    )
    // Tabbing from the last Save button may legitimately leave the document.
    // Check a concrete keyboard path instead of assuming the current tab stop.
    await page.locator('#preferences-theme').focus()
    await page.keyboard.press('Tab')
    await expect(page.locator('#preferences-density')).toBeFocused()
    await page.screenshot({
      path: test.info().outputPath('authenticated-preferences.png'),
      fullPage: true,
    })

    const mailResponse = page.waitForResponse((response) => {
      const url = new URL(response.url())
      return (
        url.pathname === '/api/v1/mail/messages' &&
        url.searchParams.get('per_page') === '10' &&
        url.searchParams.get('folder') === session.user.mailboxIds.inbox
      )
    })
    // The actual shell uses document-navigation anchors, not client-router Link components.
    await page.locator('a[href="/mail"]').first().click()
    expect((await mailResponse).status()).toBe(200)
    await expect(page.locator('html')).toHaveAttribute('data-density', 'compact')
    await expect(page.locator('html')).toHaveAttribute('lang', 'ru')
    expect(preferenceReads).toBeGreaterThan(0)
    const readsAfterNavigation = preferenceReads
    const reloadedMail = page.waitForResponse((response) => {
      const url = new URL(response.url())
      return (
        url.pathname === '/api/v1/mail/messages' &&
        url.searchParams.get('per_page') === '10' &&
        url.searchParams.get('folder') === session.user.mailboxIds.inbox
      )
    })
    await page.reload()
    expect((await reloadedMail).status()).toBe(200)
    await expect(page.locator('html')).toHaveAttribute('lang', 'ru')
    await expect(page.locator('html')).toHaveAttribute('data-density', 'compact')
    await expect(page.locator('html')).toHaveClass(/\bdark\b/)
    expect(preferenceReads).toBeGreaterThan(readsAfterNavigation)
    expect((await sdk.userPreferencesGet({ client: session.client })).data).toEqual(expected)
  } finally {
    expect(
      (await sdk.userPreferencesPut({ client: session.client, body: restored })).response?.status,
    ).toBe(200)
    await page.goto('/preferences')
    await expect(page.locator('#preferences-title')).toHaveText('Preferences')
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await expect(page.locator('html')).toHaveAttribute('data-density', restored.density)
    expect((await sdk.userPreferencesGet({ client: session.client })).data).toEqual(restored)
  }
})

type NativeScript = { id: string; name: string; blobId: string; isActive: boolean }

test('own delivery rules compile and activate native Sieve, reject foreign script mutations and delete cleanly', async ({
  page,
  browser,
  session,
}) => {
  const context = await browser.newContext({ baseURL: nativeContext().origins.user })
  let second: Awaited<ReturnType<typeof login>> | undefined
  let foreignPool: Awaited<ReturnType<typeof nativeForeignPool>> | undefined
  let prepared = false
  const subject = `Isolated rule ${randomUUID()}`
  try {
    second = await login(await context.newPage(), 1)
    for (const client of [session.client, second.client]) {
      const before = await sdk.userRulesGet({ client })
      expect(before.response?.status).toBe(200)
      expect(before.data?.managed).toBe(true)
      expect(before.data?.rules, 'each project requires fresh personal rules').toBeNull()
      expect(before.data?.other_active_script).toBeNull()
    }
    prepared = true
    const loaded = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/rules' &&
        response.request().method() === 'GET',
    )
    await page.goto('/rules')
    expect((await loaded).status()).toBe(200)
    await (await loaded).finished()
    await expect(page.locator('#rules-title')).toHaveText('Delivery rules')
    await page.locator('#rules-extensions').fill('exe, EXE, bat')
    await page.locator('#rules-condition').click()
    await page.getByRole('textbox', { name: 'Subject contains', exact: true }).fill(subject)
    const saved = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/rules' &&
        response.request().method() === 'PUT',
    )
    await page.getByRole('button', { name: 'Save rules', exact: true }).click()
    expect((await saved).status()).toBe(200)
    const view = await sdk.userRulesGet({ client: session.client })
    expect(view.response?.status).toBe(200)
    expect(view.data?.managed).toBe(true)
    expect(view.data?.other_active_script).toBeNull()
    expect(view.data?.rules?.blocked_attachment_extensions).toEqual(['bat', 'exe'])
    expect(view.data?.rules?.condition?.subject_contains).toBe(subject.toLowerCase())
    expect(view.data?.rules?.forward_to).toEqual([])
    expect(view.data?.rules).not.toHaveProperty('auto_reply')
    const native = await nativeJmap(session.user, 'SieveScript/get', {})
    const active = (native.list as NativeScript[]).filter((script) => script.isActive)
    expect(active.length).toBe(1)
    expect(active[0].name).toBe('starmin')
    const ownId = active[0].id
    expect(typeof active[0].blobId).toBe('string')
    const validated = await nativeJmap(session.user, 'SieveScript/validate', {
      blobId: active[0].blobId,
    })
    expect(validated.error, 'real native compiler must accept the saved Sieve blob').toBeNull()

    const secondRules: DeliveryRules = {
      keep_copy: true,
      forward_to: [],
      blocked_attachment_extensions: [],
      quarantine_spam: false,
      condition: null,
      forward_window: null,
      auto_reply: null,
    }
    expect(
      (await sdk.userRulesPut({ client: second.client, body: secondRules })).response?.status,
    ).toBe(200)
    const secondNative = await nativeJmap(second.user, 'SieveScript/get', {})
    const secondActive = (secondNative.list as NativeScript[]).find((script) => script.isActive)
    expect(Boolean(secondActive)).toBe(true)
    // Native script IDs are account-scoped. Select from one fixed genuine batch,
    // checking absence in the owner account rather than asserting global uniqueness.
    const foreignLabel = `Second actor script ${randomUUID()}`
    foreignPool = await nativeForeignPool(
      session.user,
      second.user,
      'SieveScript',
      Object.fromEntries(
        Array.from({ length: 4 }, (_, index) => [
          `foreign-${index}`,
          { name: `${foreignLabel} ${index}`, blobId: secondActive!.blobId },
        ]),
      ),
    )
    const foreignId = foreignPool.id
    const foreignName = foreignPool.foreignRecords.find((script) => script.id === foreignId)!.name
    for (const own of foreignPool.ownRecords) {
      expect(own).toEqual((native.list as NativeScript[]).find((script) => script.id === own.id))
      expect(own.name).not.toBe(
        foreignPool.foreignRecords.find((script) => script.id === own.id)!.name,
      )
    }
    const deniedUpdate = await nativeJmap(session.user, 'SieveScript/set', {
      update: { [foreignId!]: { name: 'Unowned edit' } },
    })
    const updateError = (deniedUpdate.notUpdated as Record<string, { type: string }> | undefined)?.[
      foreignId!
    ]
    expect(['notFound', 'forbidden']).toContain(updateError?.type)
    const deniedDelete = await nativeJmap(session.user, 'SieveScript/set', { destroy: [foreignId] })
    const deleteError = (
      deniedDelete.notDestroyed as Record<string, { type: string }> | undefined
    )?.[foreignId!]
    expect(['notFound', 'forbidden']).toContain(deleteError?.type)
    const foreignRead = await nativeJmap(second.user, 'SieveScript/get', { ids: [foreignId] })
    expect((foreignRead.list as NativeScript[])[0]?.name).toBe(foreignName)
    expect((foreignRead.list as NativeScript[])[0]?.isActive).toBe(false)
    const stillOwn = await nativeJmap(session.user, 'SieveScript/get', { ids: [ownId] })
    expect((stillOwn.list as NativeScript[])[0]?.isActive).toBe(true)

    await page.reload()
    await expect(page.locator('#rules-extensions')).toHaveValue('bat, exe')
    await expect(page.getByRole('textbox', { name: 'Subject contains', exact: true })).toHaveValue(
      subject.toLowerCase(),
    )
    await page.locator('#rules-extensions').focus()
    await page.keyboard.press('Tab')
    await expect(page.locator('#rules-condition')).toBeFocused()
    await page.screenshot({
      path: test.info().outputPath('authenticated-rules.png'),
      fullPage: true,
    })
    await page.getByRole('button', { name: 'Remove rules', exact: true }).click()
    await expect(page.getByRole('alertdialog')).toBeVisible()
    await page.getByRole('alertdialog').getByRole('button', { name: 'Cancel', exact: true }).click()
    await expect(page.getByRole('alertdialog')).toBeHidden()
    const preserved = await nativeJmap(session.user, 'SieveScript/get', { ids: [ownId] })
    expect((preserved.list as NativeScript[])[0]?.isActive).toBe(true)
    const removed = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/rules' &&
        response.request().method() === 'DELETE',
      { timeout: 15_000 },
    )
    await page.getByRole('button', { name: 'Remove rules', exact: true }).click()
    await page.getByRole('alertdialog').getByRole('button', { name: 'Delete', exact: true }).click()
    expect((await removed).status()).toBe(204)
    const nativeRemoved = await nativeJmap(session.user, 'SieveScript/get', { ids: [ownId] })
    expect(nativeRemoved.list).toEqual([])
    expect(nativeRemoved.notFound).toContain(ownId)
    const cleared = await sdk.userRulesGet({ client: session.client })
    expect(cleared.data?.managed).toBe(true)
    expect(cleared.data?.rules).toBeNull()
  } finally {
    try {
      if (foreignPool) await foreignPool.destroy()
      if (prepared) {
        expect((await sdk.userRulesDelete({ client: session.client })).response?.status).toBe(204)
        if (second)
          expect((await sdk.userRulesDelete({ client: second.client })).response?.status).toBe(204)
        await page.goto('/rules')
        await expect(page.locator('#rules-title')).toHaveText('Delivery rules')
        await expect(page.locator('#rules-extensions')).toHaveValue('')
      }
    } finally {
      await context.close()
    }
  }
})
