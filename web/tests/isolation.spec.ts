import { readFileSync } from 'node:fs'
import { randomUUID } from 'node:crypto'
import { test, expect, login, nativeContext, personalClient, sdk } from './native-context'
import { nativeForeignPool, nativeJmap } from './native-tls'

test('user listener excludes admin inventory and admin SPA assets', async ({ page, session }) => {
  const yaml = readFileSync(new URL('../../backend/openapi.yaml', import.meta.url), 'utf8')
  const paths = [...yaml.matchAll(/^ {2}(\/api\/v1\/[^:]+):/gm)].map((match) => match[1])
  expect(paths.length).toBeGreaterThan(10)
  const personal = readFileSync(new URL('../../backend/openapi-user.yaml', import.meta.url), 'utf8')
  const personalPaths = new Set(
    [...personal.matchAll(/^ {2}(\/api\/v1\/[^:]+):/gm)].map((match) => match[1]),
  )
  for (const path of paths.filter((path) => !personalPaths.has(path))) {
    const status = await page.evaluate(
      async (path) => (await fetch(path.replace(/\{[^}]+\}/g, 'fixture-id'))).status,
      path,
    )
    expect([404, 405], `${path} must not expose an administrative handler`).toContain(status)
  }
  // Authentication paths are intentionally shared vocabulary, but not shared sessions/state.
  expect((await sdk.me({ client: session.client })).response?.status).toBe(200)
  const admin = await page.context().newPage()
  await admin.goto(`${nativeContext().origins.admin}/sign-in`)
  const scripts = await admin.locator('script[src]').evaluateAll((elements) => {
    const assets = new URL('assets/', document.baseURI)
    return elements
      .map((element) => new URL((element as HTMLScriptElement).src))
      .filter((url) => url.origin === assets.origin && url.pathname.startsWith(assets.pathname))
      .map((url) => url.pathname)
  })
  expect(scripts.length).toBeGreaterThan(0)
  for (const path of scripts) {
    const result = await page.evaluate(async (path) => {
      const response = await fetch(path)
      return { status: response.status, type: response.headers.get('content-type') }
    }, path)
    expect(result.status === 404 || !result.type?.includes('javascript')).toBe(true)
  }
  await admin.close()
})

test('account-scoped IDs resolve own data while confirmed foreign-only resources stay isolated', async ({
  page,
  browser,
  session,
}) => {
  const secondContext = await browser.newContext({ baseURL: nativeContext().origins.user })
  const pools: Awaited<ReturnType<typeof nativeForeignPool>>[] = []
  try {
    const second = await login(await secondContext.newPage(), 1)
    expect(second.me.subject !== session.me.subject).toBe(true)
    for (const user of [session.user, second.user]) {
      const native = await nativeJmap(user, 'Mailbox/get', {})
      expect(native.accountId).toBe(user.accountId)
    }
    const folders = await sdk.userMailFolders({ client: second.client })
    expect(folders.data?.some((folder) => folder.id === second.user.mailboxIds.inbox)).toBe(true)
    // Seed IDs can coincide across accounts. A coincident ID must resolve the owner's
    // native record, not be rejected merely because the same string exists elsewhere.
    for (const [resource, id] of [
      ['Email', second.user.messageId],
      ['ContactCard', second.user.contactId],
      ['CalendarEvent', second.user.eventId],
      ['Mailbox', second.user.mailboxIds.inbox],
    ] as const) {
      const native = await nativeJmap(session.user, `${resource}/get`, { ids: [id] })
      const own = (native.list as Record<string, unknown>[])[0]
      if (resource === 'Email') {
        const response = await sdk.userMailMessage({ client: session.client, path: { id } })
        if (own) {
          expect(response.response?.status).toBe(200)
          expect(response.data?.subject).toBe(own.subject)
        } else expect([403, 404]).toContain(response.response?.status)
      } else if (resource === 'ContactCard') {
        const response = await sdk.contactGet({ client: session.client, path: { id } })
        if (own) {
          expect(response.response?.status).toBe(200)
          expect(response.data?.full_name).toBe((own.name as { full: string }).full)
        } else expect([403, 404]).toContain(response.response?.status)
      } else if (resource === 'CalendarEvent') {
        const response = await sdk.getCalendarEvent({ client: session.client, path: { id } })
        if (own) {
          expect(response.response?.status).toBe(200)
          expect(response.data?.title).toBe(own.title)
          expect(response.data?.isOrigin).toBe(own.isOrigin)
        } else expect([403, 404]).toContain(response.response?.status)
      } else {
        const ownFolders = await sdk.userMailFolders({ client: session.client })
        expect(ownFolders.response?.status).toBe(200)
        const response = await sdk.userMailMessages({
          client: session.client,
          query: { folder: id },
        })
        if (own) {
          expect(ownFolders.data?.find((folder) => folder.id === id)?.name).toBe(own.name)
          expect(response.response?.status).toBe(200)
        } else expect([403, 404]).toContain(response.response?.status)
      }
    }

    const ownBooks = await sdk.addressBookList({ client: session.client })
    const otherBooks = await sdk.addressBookList({ client: second.client })
    expect(ownBooks.response?.status).toBe(200)
    expect(otherBooks.response?.status).toBe(200)
    expect(ownBooks.data?.length).toBeGreaterThan(0)
    expect(otherBooks.data?.length).toBeGreaterThan(0)
    const attachmentText = `Attachment owned by the second actor ${randomUUID()}`
    const upload = await sdk.userMailUpload({
      client: second.client,
      body: {
        data: Buffer.from(attachmentText).toString('base64'),
        mime: 'text/plain',
        name: 'foreign-owner.txt',
      },
    })
    expect(upload.response?.status).toBe(200)
    expect(Boolean(upload.data?.blob_id)).toBe(true)
    const marker = `Second actor resource ${randomUUID()}`
    const event = {
      calendar_id: session.user.calendarId,
      title: 'Rejected unowned edit',
      description: 'Public isolation check',
      start: `${nativeContext().seedDate}T12:00:00`,
      time_zone: 'UTC',
      duration_minutes: 30,
      all_day: false,
    }
    for (const resource of ['Email', 'ContactCard', 'CalendarEvent', 'Mailbox'] as const) {
      const create = Object.fromEntries(
        Array.from({ length: 4 }, (_, index) => {
          const name = `${marker} ${resource} ${index}`
          const value =
            resource === 'Email'
              ? {
                  mailboxIds: { [second.user.mailboxIds.inbox]: true },
                  keywords: { $draft: true },
                  from: [{ email: second.user.email }],
                  to: [{ email: second.user.email }],
                  subject: name,
                  textBody: [{ partId: 'text', type: 'text/plain' }],
                  bodyValues: {
                    text: { value: name, isEncodingProblem: false, isTruncated: false },
                  },
                  attachments: [
                    {
                      blobId: upload.data!.blob_id,
                      name: 'foreign-owner.txt',
                      type: 'text/plain',
                      disposition: 'attachment',
                    },
                  ],
                }
              : resource === 'ContactCard'
                ? {
                    '@type': 'Card',
                    version: '1.0',
                    uid: randomUUID(),
                    name: { full: name },
                    addressBookIds: { [otherBooks.data![0].id]: true },
                  }
                : resource === 'CalendarEvent'
                  ? {
                      calendarIds: { [second.user.calendarId]: true },
                      title: name,
                      start: `${nativeContext().seedDate}T12:00:00`,
                      timeZone: 'UTC',
                      duration: 'PT30M',
                    }
                  : { name }
          return [`resource-${index}`, value]
        }),
      )
      // One fixed native batch; no retries or fabricated globally unique aliases.
      const pool = await nativeForeignPool(session.user, second.user, resource, create)
      pools.push(pool)
      const foreign = pool.foreignRecords.find((record) => record.id === pool.id)!
      for (const own of pool.ownRecords) {
        const sameIdForeign = pool.foreignRecords.find((record) => record.id === own.id)!
        const id = String(own.id)
        if (resource === 'Email') {
          const response = await sdk.userMailMessage({ client: session.client, path: { id } })
          expect(response.response?.status).toBe(200)
          expect(response.data?.subject).toBe(own.subject)
          expect(response.data?.subject).not.toBe(sameIdForeign.subject)
        } else if (resource === 'ContactCard') {
          const response = await sdk.contactGet({ client: session.client, path: { id } })
          expect(response.response?.status).toBe(200)
          expect(response.data?.full_name).toBe((own.name as { full: string }).full)
          expect(response.data?.full_name).not.toBe((sameIdForeign.name as { full: string }).full)
        } else if (resource === 'CalendarEvent') {
          const response = await sdk.getCalendarEvent({ client: session.client, path: { id } })
          expect(response.response?.status).toBe(200)
          expect(response.data?.title).toBe(own.title)
          expect(response.data?.title).not.toBe(sameIdForeign.title)
        } else {
          const ownFolders = await sdk.userMailFolders({ client: session.client })
          expect(ownFolders.response?.status).toBe(200)
          expect(ownFolders.data?.find((folder) => folder.id === id)?.name).toBe(own.name)
          expect(own.name).not.toBe(sameIdForeign.name)
        }
      }
      const path = { id: pool.id }
      if (resource === 'Email') {
        const other = await sdk.userMailMessage({ client: second.client, path })
        expect(other.response?.status).toBe(200)
        expect(other.data?.subject).toBe(foreign.subject)
        expect([403, 404]).toContain(
          (await sdk.userMailMessage({ client: session.client, path })).response?.status,
        )
        expect([403, 404]).toContain(
          (
            await sdk.userMailChangeMessage({
              client: session.client,
              path,
              body: { action: 'star' },
            })
          ).response?.status,
        )
        const blob = other.data!.attachments.find(
          (part) => part.name === 'foreign-owner.txt',
        )!.blob_id
        const ownMessage = await sdk.userMailMessage({
          client: session.client,
          path: { id: session.user.messageId },
        })
        expect(ownMessage.response?.status).toBe(200)
        expect(ownMessage.data?.attachments.some((part) => part.blob_id === blob)).toBe(false)
        const otherPart = await sdk.userMailPart({
          client: second.client,
          path: { id: pool.id, blob },
          parseAs: 'text',
        })
        expect(otherPart.response?.status).toBe(200)
        expect(otherPart.data).toBe(attachmentText)
        for (const id of [session.user.messageId, pool.id]) {
          expect([403, 404]).toContain(
            (await sdk.userMailPart({ client: session.client, path: { id, blob } })).response
              ?.status,
          )
        }
      } else if (resource === 'ContactCard') {
        const other = await sdk.contactGet({ client: second.client, path })
        expect(other.response?.status).toBe(200)
        expect(other.data?.full_name).toBe((foreign.name as { full: string }).full)
        expect([403, 404]).toContain(
          (await sdk.contactGet({ client: session.client, path })).response?.status,
        )
        expect([403, 404]).toContain(
          (
            await sdk.contactUpdate({
              client: session.client,
              path,
              body: {
                full_name: 'Rejected unowned edit',
                address_book_ids: [ownBooks.data![0].id],
              },
            })
          ).response?.status,
        )
      } else if (resource === 'CalendarEvent') {
        expect((await sdk.getCalendarEvent({ client: second.client, path })).response?.status).toBe(
          200,
        )
        expect([403, 404]).toContain(
          (await sdk.getCalendarEvent({ client: session.client, path })).response?.status,
        )
        expect([403, 404]).toContain(
          (await sdk.updateCalendarEvent({ client: session.client, path, body: event })).response
            ?.status,
        )
      } else {
        expect(
          (await sdk.userMailFolders({ client: second.client })).data?.find(
            (folder) => folder.id === pool.id,
          )?.name,
        ).toBe(foreign.name)
        expect([403, 404]).toContain(
          (await sdk.userMailMessages({ client: session.client, query: { folder: pool.id } }))
            .response?.status,
        )
        expect([403, 404]).toContain(
          (
            await sdk.userMailRenameFolder({
              client: session.client,
              path,
              body: { name: 'Rejected unowned edit' },
            })
          ).response?.status,
        )
      }
      const unchanged = await nativeJmap(second.user, `${resource}/get`, { ids: [pool.id] })
      expect((unchanged.list as Record<string, unknown>[])[0]).toEqual(foreign)
    }

    const denied = await sdk.logout({ client: personalClient(page) })
    expect(denied.response?.status).toBe(403)
    const wrongOrigin = await sdk.logout({
      client: session.client,
      headers: { Origin: nativeContext().origins.admin },
    })
    expect(wrongOrigin.response?.status).toBe(403)
    const wrongToken = await sdk.logout({ client: personalClient(page, second.me.csrf_token) })
    expect(wrongToken.response?.status).toBe(403)
    expect((await sdk.me({ client: session.client })).response?.status).toBe(200)
    expect((await sdk.logout({ client: session.client })).response?.status).toBe(204)
    expect((await sdk.me({ client: personalClient(page) })).response?.status).toBe(401)
    expect((await sdk.me({ client: second.client })).response?.status).toBe(200)
  } finally {
    try {
      for (const pool of pools.reverse()) await pool.destroy()
    } finally {
      await secondContext.close()
    }
  }
})

test('an unbound callback never creates a personal session', async ({ page }) => {
  try {
    await page.goto(
      '/api/v1/auth/sso/callback?code=fixture-invalid&state=fixture-invalid&iss=fixture-invalid',
    )
  } catch {
    throw new Error('Unbound callback navigation failed (query withheld)')
  }
  expect(new URL(page.url()).pathname === '/sign-in').toBe(true)
  expect((await sdk.me({ client: personalClient(page) })).response?.status).toBe(401)
})

test('a real consumed callback cannot establish a session in another browser', async ({
  page,
  browser,
}) => {
  let callback = ''
  page.on('request', (request) => {
    const url = new URL(request.url())
    if (url.origin === nativeContext().origins.user && url.pathname === '/api/v1/auth/sso/callback')
      callback = request.url()
  })
  const first = await login(page)
  expect(Boolean(callback)).toBe(true)
  const other = await browser.newContext({ baseURL: nativeContext().origins.user })
  try {
    const otherPage = await other.newPage()
    try {
      await otherPage.goto(callback)
    } catch {
      await otherPage.close()
      throw new Error('Callback replay navigation failed (query withheld)')
    }
    expect(new URL(otherPage.url()).pathname === '/sign-in').toBe(true)
    expect((await sdk.me({ client: personalClient(otherPage) })).response?.status).toBe(401)
    expect((await sdk.me({ client: first.client })).response?.status).toBe(200)
  } finally {
    await other.close()
  }
})
