import { randomUUID } from 'node:crypto'
import { writeFile } from 'node:fs/promises'
import {
  test,
  expect,
  login,
  nativeContext,
  personalClient,
  validateNativeBearer,
  sdk,
} from './native-context'
import { nativeForeignPool, nativeJmap } from './native-tls'
import { findErrorMessage, translate } from '../src/i18n'
import type {
  Compose,
  ComposeAttachment,
  ContactInput,
  DraftWrite,
  SendResult,
} from '../src/api/user-generated/types.gen'

const inlinePng = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==',
  'base64',
)

test('bearer admission rejects raw credential pairs without requiring JWT syntax', () => {
  expect(() => validateNativeBearer('fixture-principal:not-an-oauth-grant')).toThrow(
    'Native bearer file must contain an OAuth access token, not raw credentials',
  )
  expect(validateNativeBearer('opaque-access-grant-material')).toBe('opaque-access-grant-material')
})

test('sender identities stay contained and keyboard accessible with long labels', async ({
  page,
}) => {
  await login(page)
  let longName = false
  let selectedLabel = ''
  await page.route('**/api/v1/mail/identities', async (route) => {
    const response = await route.fetch()
    expect(response.ok()).toBe(true)
    const identities = (await response.json()) as { id: string; email: string; name: string }[]
    expect(identities.length).toBeGreaterThan(0)
    const name = longName ? 'A long sender name with Unicode 測試 '.repeat(8) : 'Sender'
    selectedLabel = `${name} <${identities[0].email}>`
    await route.fulfill({
      response,
      json: identities.map((identity) => ({ ...identity, name })),
    })
  })
  for (const labelSize of ['short', 'long']) {
    longName = labelSize === 'long'
    selectedLabel = ''
    await page.goto('/mail')
    await page.getByRole('button', { name: /compose/i }).click()
    const dialog = page.getByRole('dialog')
    const sender = dialog.locator('#compose-from')
    await expect.poll(() => selectedLabel).not.toBe('')
    await expect(sender).toContainText(selectedLabel)
    for (const width of [390, 1440]) {
      await page.setViewportSize({ width, height: 900 })
      expect(
        await dialog.evaluate((element) => element.scrollWidth - element.clientWidth),
      ).toBeLessThanOrEqual(1)
      await sender.focus()
      await page.keyboard.press('Space')
      const choices = page.getByRole('listbox')
      await expect(choices).toBeVisible()
      const bounds = await choices.boundingBox()
      expect(bounds!.x).toBeGreaterThanOrEqual(0)
      expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width)
      const label = choices.getByRole('option').first().locator('span').last()
      expect(
        await label.evaluate((element) => element.scrollWidth - element.clientWidth),
      ).toBeLessThanOrEqual(1)
      await page.keyboard.press('Home')
      await expect(choices.getByRole('option').first()).toBeFocused()
      await page.keyboard.press('Enter')
      await expect(choices).toBeHidden()
      await expect(sender).toContainText(selectedLabel)
      await expect(sender).toBeFocused()
      await page.screenshot({
        path: test.info().outputPath(`sender-${labelSize}-${width}.png`),
      })
    }
    await dialog.getByRole('button', { name: 'Close', exact: true }).click()
    await expect(dialog).toBeHidden()
  }
})

test('native recipient refusal retains the editable draft and permits only an explicit corrected send', async ({
  session,
}) => {
  const identities = await sdk.userMailIdentities({ client: session.client })
  const domain = session.user.email.split('@')[1]
  const compose: Compose = {
    identity_id: identities.data![0].id,
    to: [{ email: `missing-${randomUUID()}@${domain}`, name: null }],
    subject: `Prequeue refusal ${randomUUID()}`,
    text: 'Isolated native recipient refusal',
    html: null,
    attachments: [],
    reply_to_message: null,
  }
  const saved = await sdk.userMailSaveDraft({
    client: session.client,
    body: { compose, previous_id: null },
  })
  expect(saved.response?.status).toBe(200)
  const body = { operation_id: randomUUID(), draft_id: saved.data!.id, compose }
  const rejected = await sdk.userMailSend({ client: session.client, body })
  expect(rejected.response?.status).toBe(409)
  expect(rejected.error).toMatchObject({ code: 'stalwart.rejected' })
  const operation = await sdk.userMailOperation({
    client: session.client,
    path: { id: body.operation_id },
  })
  expect(operation.data).toMatchObject({ status: 'rejected', filed: false })
  expect(operation.data?.submission_id).toBeTruthy()
  const retained = await sdk.userMailDraft({ client: session.client, path: { id: body.draft_id } })
  expect(retained.response?.status).toBe(200)
  expect(retained.data?.text).toBe(compose.text)
  const unsent = await sdk.userMailMessage({
    client: session.client,
    path: { id: operation.data!.email_id! },
  })
  expect(unsent.data?.mailbox_ids).not.toContain(session.user.mailboxIds.sent)
  const replay = await sdk.userMailSend({ client: session.client, body })
  expect(replay.data).toEqual(operation.data)
  const corrected = { ...compose, to: [{ email: nativeContext().users[1].email, name: null }] }
  const replacement = await sdk.userMailSaveDraft({
    client: session.client,
    body: { compose: corrected, previous_id: body.draft_id },
  })
  expect(replacement.response?.status).toBe(200)
  const sent = await sdk.userMailSend({
    client: session.client,
    body: { operation_id: randomUUID(), draft_id: replacement.data!.id, compose: corrected },
  })
  expect(sent.response?.status).toBe(200)
  expect(sent.data).toMatchObject({ status: 'sent', filed: true })
})

test('compose sends plaintext with an attachment once, hides Bcc and files native Sent', async ({
  page,
  browser,
  session,
}) => {
  const subject = `Acceptance ${randomUUID()}`
  const text = 'Public isolated attachment body'
  let dispatches = 0
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === '/api/v1/mail/send' && request.method() === 'POST')
      dispatches++
  })
  await page.goto('/mail')
  await page.getByRole('button', { name: /compose/i }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('button', { name: 'Cc', exact: true }).click()
  await expect(dialog.locator('#compose-cc')).toBeVisible()
  await expect(dialog.locator('#compose-cc')).toBeEditable()
  await dialog.getByRole('button', { name: 'Bcc', exact: true }).click()
  await expect(dialog.locator('#compose-bcc')).toBeVisible()
  await expect(dialog.locator('#compose-bcc')).toBeEditable()
  await page.locator('#compose-to').fill(`${nativeContext().users[1].email}, recipient@example.org`)
  await page.locator('#compose-bcc').fill('blind@example.org')
  await page.locator('#compose-subject').fill(subject)
  await page.locator('#compose-body').fill(text)
  for (const field of ['to', 'cc', 'bcc', 'subject']) {
    await page.locator(`#compose-${field}`).evaluate((input) => {
      // React handles the form keydown at its root. Observe after that bubbling
      // listener, not in a microtask from the input (which can run before the root).
      input.ownerDocument.addEventListener(
        'keydown',
        (event) => {
          input.setAttribute('data-enter-cancelled', String(event.defaultPrevented))
        },
        { once: true },
      )
    })
    await expect(page.locator(`#compose-${field}`)).toBeEnabled()
    await page.locator(`#compose-${field}`).press('Enter')
    await expect(page.locator(`#compose-${field}`)).toHaveAttribute('data-enter-cancelled', 'true')
    expect(dispatches, 'editing single-line fields must not send mail').toBe(0)
  }
  await page.locator('#compose-attachment').setInputFiles({
    name: 'fixture.txt',
    mimeType: 'text/plain',
    buffer: Buffer.from('Public isolated attachment'),
  })
  await expect(page.getByText('fixture.txt', { exact: true })).toBeVisible()
  const outcome = page.waitForResponse(
    (response) =>
      new URL(response.url()).pathname === '/api/v1/mail/send' &&
      response.request().method() === 'POST',
  )
  await page.getByRole('button', { name: /^send$/i }).click()
  const response = await outcome
  expect(response.status()).toBe(200)
  const sent: SendResult = await response.json()
  expect(sent.status).toBe('sent')
  expect(sent.filed).toBe(true)
  expect(dispatches, 'the UI must not blindly redispatch submission').toBe(1)
  expect(sent.email_id).toBeTruthy()
  const own = await sdk.userMailMessage({ client: session.client, path: { id: sent.email_id! } })
  expect(own.data?.mailbox_ids).toContain(session.user.mailboxIds.sent)
  expect(own.data?.attachments.some((attachment) => attachment.name === 'fixture.txt')).toBe(true)
  expect(own.data?.text_body).toContain(text)
  const operation = await sdk.userMailOperation({
    client: session.client,
    path: { id: sent.operation_id },
  })
  expect(operation.data?.submission_id).toBe(sent.submission_id)
  expect(dispatches).toBe(1)

  const recipientContext = await browser.newContext({ baseURL: nativeContext().origins.user })
  try {
    const recipient = await login(await recipientContext.newPage(), 1)
    let messageId: string | undefined
    await expect
      .poll(
        async () => {
          const list = await sdk.userMailMessages({
            client: recipient.client,
            query: { q: subject },
          })
          messageId = list.data?.items.find((message) => message.subject === subject)?.id
          return Boolean(messageId)
        },
        { timeout: 30_000 },
      )
      .toBe(true)
    const delivered = await sdk.userMailMessage({
      client: recipient.client,
      path: { id: messageId! },
    })
    expect(delivered.data?.bcc).toEqual([])
    const raw = await sdk.userMailRaw({
      client: recipient.client,
      path: { id: messageId! },
      parseAs: 'text',
    })
    expect(raw.response?.ok).toBe(true)
    expect(/^bcc:/im.test(String(raw.data).split(/\r?\n\r?\n/, 1)[0])).toBe(false)
  } finally {
    await recipientContext.close()
  }

  // Mailpit is an isolated in-network sink; only public fixture content enters diagnostics.
  const sink = nativeContext().origins.sink
  let captures: { ID: string; Subject: string }[] = []
  await expect
    .poll(
      async () => {
        const response = await fetch(`${sink}/api/v1/messages`, {
          signal: AbortSignal.timeout(15_000),
        })
        if (!response.ok) return false
        const data: { messages: { ID: string; Subject: string }[] } = await response.json()
        captures = data.messages.filter((message) => message.Subject === subject)
        return captures.length > 0
      },
      { timeout: 30_000 },
    )
    .toBe(true)
  const recipients = new Set<string>()
  for (const capture of captures) {
    const response = await fetch(`${sink}/api/v1/message/${encodeURIComponent(capture.ID)}`, {
      signal: AbortSignal.timeout(15_000),
    })
    expect(response.ok).toBe(true)
    const mail: {
      Text: string
      To: { Address: string }[]
      Bcc?: { Address: string }[]
      Attachments: { FileName: string }[]
    } = await response.json()
    expect(mail.Text).toContain(text)
    expect(mail.Attachments.some((attachment) => attachment.FileName === 'fixture.txt')).toBe(true)
    // Mailpit adds missing SMTP envelope recipients to stored Bcc. Privacy is checked
    // above on a real native recipient, not on the sink's deliberately modified MIME.
    for (const recipient of [...mail.To, ...(mail.Bcc ?? [])]) recipients.add(recipient.Address)
  }
  expect(recipients.has('recipient@example.org')).toBe(true)
  expect(recipients.has('blind@example.org')).toBe(true)
})

test('rich drafts preserve original HTML until an explicit body edit and submit both alternatives once', async ({
  page,
  session,
}) => {
  const subject = `Rich ${randomUUID()}`
  const html =
    '<p>Иван ☃ <strong>native bold</strong></p><ul><li><p>Native list</p></li></ul><p><a href="https://example.org">Native link</a></p>'
  const identities = await sdk.userMailIdentities({ client: session.client })
  expect(identities.response?.status).toBe(200)
  const compose: Compose = {
    identity_id: identities.data![0].id,
    to: [{ email: 'recipient@example.org', name: null }],
    bcc: [{ email: 'blind@example.org', name: null }],
    subject,
    text: 'Иван ☃ native bold\nNative list\nNative link',
    html,
    attachments: [],
    reply_to_message: null,
  }
  const owned = new Set<string>()
  try {
    const seeded = await sdk.userMailSaveDraft({
      client: session.client,
      body: { compose, previous_id: null },
    })
    expect(seeded.response?.status).toBe(200)
    owned.add(seeded.data!.id)
    const nativeSeed = await nativeJmap(session.user, 'Email/get', {
      ids: [seeded.data!.id],
      properties: ['id', 'textBody', 'htmlBody', 'bodyValues'],
      fetchTextBodyValues: true,
      fetchHTMLBodyValues: true,
    })
    const nativeDraft = (nativeSeed.list as Record<string, unknown>[])[0]
    const nativeHtmlPart = (nativeDraft.htmlBody as { partId: string }[])[0]
    const nativeTextPart = (nativeDraft.textBody as { partId: string }[])[0]
    const nativeBodies = nativeDraft.bodyValues as Record<string, { value: string }>
    const originalHtml = nativeBodies[nativeHtmlPart.partId].value
    expect(originalHtml).toContain('<strong>native bold</strong>')
    expect(originalHtml).toContain('Иван ☃')
    const restored = await sdk.userMailDraft({
      client: session.client,
      path: { id: seeded.data!.id },
    })
    expect(restored.response?.status).toBe(200)
    expect(restored.data?.html).toBe(originalHtml)
    expect(restored.data?.text).toBe(nativeBodies[nativeTextPart.partId].value)
    expect(restored.data?.bcc).toEqual(compose.bcc)

    let saves = 0
    let sends = 0
    page.on('request', (request) => {
      if (request.method() !== 'POST') return
      const path = new URL(request.url()).pathname
      if (path === '/api/v1/mail/drafts') saves++
      if (path === '/api/v1/mail/send') sends++
    })
    await page.goto('/mail')
    if (page.viewportSize()!.width >= 1024) {
      await page.getByRole('button', { name: /^Drafts\b/ }).click()
    } else {
      await page.getByRole('combobox', { name: 'Folders', exact: true }).click()
      await page.getByRole('option', { name: /^Drafts\b/ }).click()
    }
    await page.getByText(subject, { exact: true }).click()
    await page
      .getByRole('button', { name: translate('en', 'personalMail.editDraft'), exact: true })
      .click()
    const dialog = page.getByRole('dialog')
    const editor = dialog.getByRole('textbox', { name: 'Message', exact: true })
    await expect(editor).toContainText('Иван ☃')
    await expect(dialog.locator('#compose-format')).toContainText('Rich text')
    const clockTime = new Date()
    await page.clock.install({ time: clockTime })
    await page.clock.pauseAt(new Date(clockTime.getTime() + 60_000))
    await page.clock.fastForward(3000)
    expect(saves, 'mounting a rich draft must not normalize or autosave its body').toBe(0)

    await dialog.locator('#compose-subject').fill(`${subject} edited`)
    const subjectSave = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/mail/drafts' &&
        response.request().method() === 'POST',
    )
    await dialog.getByRole('button', { name: 'Save draft', exact: true }).click()
    const subjectOutcome = await subjectSave
    expect(subjectOutcome.status()).toBe(200)
    const subjectId = (await subjectOutcome.json()).id as string
    owned.add(subjectId)
    const subjectReadback = await sdk.userMailDraft({
      client: session.client,
      path: { id: subjectId },
    })
    expect(subjectReadback.data?.html).toBe(originalHtml)
    expect(saves).toBe(1)
    await expect(dialog.getByRole('button', { name: 'Save draft', exact: true })).toBeDisabled()

    await editor.press('ControlOrMeta+End')
    await editor.press('Enter')
    await dialog.getByRole('button', { name: 'Bold', exact: true }).click()
    await page.clock.runFor(50)
    await editor.pressSequentially('Edited Иван')
    await page.clock.runFor(50)
    const bodySave = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/mail/drafts' &&
        response.request().method() === 'POST',
    )
    await dialog.getByRole('button', { name: 'Save draft', exact: true }).click()
    const bodyOutcome = await bodySave
    expect(bodyOutcome.status()).toBe(200)
    const bodyId = (await bodyOutcome.json()).id as string
    owned.add(bodyId)
    const bodyReadback = await sdk.userMailDraft({ client: session.client, path: { id: bodyId } })
    expect(bodyReadback.response?.status).toBe(200)
    expect(bodyReadback.data?.text).toContain('Edited Иван')
    expect(bodyReadback.data?.html).toContain('<strong>Edited Иван</strong>')
    expect(bodyReadback.data?.html).toContain('native bold')
    expect(bodyReadback.data?.html).toContain('https://example.org')
    expect(bodyReadback.data?.bcc).toEqual(compose.bcc)
    expect(saves).toBe(2)
    await expect(dialog.getByRole('button', { name: 'Save draft', exact: true })).toBeDisabled()
    const formFits = await dialog.evaluate((element) => {
      const padding = Number.parseFloat(getComputedStyle(element).paddingRight)
      return (
        element.querySelector('form')!.getBoundingClientRect().right <=
        element.getBoundingClientRect().right - padding + 1
      )
    })
    expect(formFits, 'compose controls must stay inside the dialog padding on each viewport').toBe(
      true,
    )
    await page.screenshot({ path: test.info().outputPath('rich-compose.png'), fullPage: true })

    const send = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/mail/send' &&
        response.request().method() === 'POST',
    )
    await dialog.getByRole('button', { name: 'Send', exact: true }).click()
    const response = await send
    expect(response.status()).toBe(200)
    const submitted: SendResult = await response.json()
    expect(submitted.status).toBe('sent')
    expect(submitted.filed).toBe(true)
    expect(sends).toBe(1)
    owned.add(submitted.email_id!)
    const native = await nativeJmap(session.user, 'Email/get', {
      ids: [submitted.email_id],
      properties: ['id', 'textBody', 'htmlBody', 'bodyValues', 'bcc'],
      fetchTextBodyValues: true,
      fetchHTMLBodyValues: true,
    })
    const message = (native.list as Record<string, unknown>[])[0]
    const plainPart = (message.textBody as { partId: string }[])[0]
    const richPart = (message.htmlBody as { partId: string }[])[0]
    const bodies = message.bodyValues as Record<string, { value: string }>
    expect(bodies[plainPart.partId].value).toContain('Edited Иван')
    expect(bodies[richPart.partId].value).toContain('<strong>Edited Иван</strong>')
    expect(message.bcc ?? []).toEqual([])
    const raw = await sdk.userMailRaw({
      client: session.client,
      path: { id: submitted.email_id! },
      parseAs: 'text',
    })
    expect(raw.response?.status).toBe(200)
    expect(/^bcc:/im.test(String(raw.data).split(/\r?\n\r?\n/, 1)[0])).toBe(false)
  } finally {
    if (owned.size) {
      const existing = await nativeJmap(session.user, 'Email/get', {
        ids: [...owned],
        properties: ['id'],
      })
      const ids = (existing.list as { id: string }[]).map((message) => message.id)
      if (ids.length) {
        const removed = await nativeJmap(session.user, 'Email/set', { destroy: ids })
        expect(new Set(removed.destroyed as string[])).toEqual(new Set(ids))
      }
    }
  }
})

test('native duplicate content ids and over-limit bodies are refused without replacing the original', async ({
  session,
}) => {
  const folders = await sdk.userMailFolders({ client: session.client })
  expect(folders.response?.status).toBe(200)
  const drafts = folders.data!.find((folder) => folder.role === 'drafts')?.id
  expect(drafts, 'native draft creation requires a real owned Drafts folder').toBeTruthy()
  const uploaded = await sdk.userMailUpload({
    client: session.client,
    body: {
      name: 'inline.png',
      mime: 'image/png',
      data: inlinePng.toString('base64'),
    },
  })
  expect(uploaded.response?.status).toBe(200)
  const created = await nativeJmap(session.user, 'Email/set', {
    create: {
      // Duplicate Content-IDs make a body reference ambiguous; do not silently
      // drop one of the native parts to turn that message into an editable draft.
      duplicate: {
        mailboxIds: { [drafts!]: true },
        keywords: { $draft: true },
        subject: `Inline ${randomUUID()}`,
        htmlBody: [{ partId: 'html', type: 'text/html' }],
        bodyValues: {
          html: { value: '<p>Native inline</p><a href="cid:fixture@example.org">Inline part</a>' },
        },
        attachments: [
          {
            blobId: uploaded.data!.blob_id,
            name: 'first.png',
            type: 'image/png',
            disposition: 'inline',
            cid: 'fixture@example.org',
          },
          {
            blobId: uploaded.data!.blob_id,
            name: 'second.png',
            type: 'image/png',
            disposition: 'inline',
            cid: 'fixture@example.org',
          },
        ],
      },
      large: {
        mailboxIds: { [drafts!]: true },
        keywords: { $draft: true },
        subject: `Large ${randomUUID()}`,
        htmlBody: [{ partId: 'html', type: 'text/html' }],
        bodyValues: { html: { value: 'x'.repeat(1024 * 1024 + 1) } },
      },
    },
  })
  const ids = Object.values((created.created ?? {}) as Record<string, { id: string }>).map(
    (message) => message.id,
  )
  try {
    expect(
      Object.values((created.notCreated ?? {}) as Record<string, { type: string }>).map(
        (error) => error.type,
      ),
    ).toEqual([])
    expect(ids).toHaveLength(2)
    for (const id of ids) {
      const outcome = await sdk.userMailDraft({ client: session.client, path: { id } })
      expect(outcome.response?.status).toBe(400)
      expect(outcome.error).toMatchObject({ code: 'mail.unsupported_draft' })
    }
    const readback = await nativeJmap(session.user, 'Email/get', { ids, properties: ['id'] })
    expect(new Set((readback.list as { id: string }[]).map((message) => message.id))).toEqual(
      new Set(ids),
    )
  } finally {
    if (ids.length) {
      const removed = await nativeJmap(session.user, 'Email/set', { destroy: ids })
      expect(new Set(removed.destroyed as string[])).toEqual(new Set(ids))
    }
  }
})

test('contact CRUD preserves native-only card fields and renders authenticated contacts', async ({
  page,
  session,
}) => {
  const name = `Acceptance ${randomUUID()}`
  const books = await sdk.addressBookList({ client: session.client })
  expect(books.response?.status).toBe(200)
  const book = books.data!.find((book) => book.is_default) ?? books.data![0]
  expect(Boolean(book)).toBe(true)
  const body: ContactInput = {
    full_name: name,
    emails: ['contact@example.org'],
    phones: ['+12025550101'],
    organization: 'Example',
    notes: 'Public note',
    address_book_ids: [book.id],
  }
  const created = await sdk.contactCreate({ client: session.client, body })
  expect(created.response?.status).toBe(200)
  const id = created.data!.id
  const uid = created.data!.uid
  expect(typeof uid).toBe('string')
  expect(uid).toBeTruthy()
  try {
    const initialExport = await sdk.contactExport({
      client: session.client,
      path: { id },
      parseAs: 'text',
    })
    expect(initialExport.response?.status).toBe(200)
    expect(initialExport.data).toContain(uid!)
    const extras = {
      nicknames: { native: { name: 'Preserved native nickname' } },
      keywords: { preserved: true },
      emails: { native: { address: 'contact@example.org', contexts: { work: true }, pref: 1 } },
      phones: { native: { number: '+12025550101', contexts: { work: true }, pref: 1 } },
    }
    const seeded = await nativeJmap(session.user, 'ContactCard/set', { update: { [id]: extras } })
    expect(Boolean((seeded.updated as Record<string, unknown>)?.[id] !== undefined)).toBe(true)
    const before = await nativeJmap(session.user, 'ContactCard/get', { ids: [id] })
    const nativeBefore = (before.list as Record<string, unknown>[])[0]
    expect(nativeBefore.uid).toBe(uid)
    expect(nativeBefore.nicknames).toEqual(extras.nicknames)
    expect(
      (
        await sdk.contactUpdate({
          client: session.client,
          path: { id },
          body: { ...body, full_name: `${name} edited`, uid: 'must-not-replace-native-uid' },
        })
      ).response?.status,
    ).toBe(200)
    const after = await nativeJmap(session.user, 'ContactCard/get', { ids: [id] })
    const nativeAfter = (after.list as Record<string, unknown>[])[0]
    for (const field of ['uid', 'kind', 'nicknames', 'keywords', 'emails', 'phones'])
      expect(nativeAfter[field]).toEqual(nativeBefore[field])
    const read = await sdk.contactGet({ client: session.client, path: { id } })
    expect(read.data?.uid).toBe(uid)
    expect(read.data?.full_name).toBe(`${name} edited`)
    expect(read.data?.emails).toEqual(body.emails)
    const exported = await sdk.contactExport({
      client: session.client,
      path: { id },
      parseAs: 'text',
    })
    expect(exported.response?.status).toBe(200)
    expect(exported.data).toContain(uid!)
    const reimported = await sdk.contactImport({
      client: session.client,
      body: { content: exported.data!, address_book_id: book.id },
    })
    expect(reimported.response?.status).toBe(200)
    expect(reimported.data?.created).toEqual([])
    expect(reimported.data?.failed).toEqual([
      expect.objectContaining({ index: 0, code: 'contact.uid_exists' }),
    ])
    expect((await sdk.contactGet({ client: session.client, path: { id } })).data?.uid).toBe(uid)
    await page.goto('/contacts')
    await page.locator('#contacts-search').fill(`${name} edited`)
    await expect(page.getByText(`${name} edited`, { exact: true }).first()).toBeVisible()
    await page.keyboard.press('Tab')
    expect(await page.evaluate(() => document.activeElement !== document.body)).toBe(true)
    await page.screenshot({
      path: test.info().outputPath('authenticated-contacts.png'),
      fullPage: true,
    })
  } finally {
    expect((await sdk.contactDelete({ client: session.client, path: { id } })).response?.ok).toBe(
      true,
    )
  }
  expect((await sdk.contactGet({ client: session.client, path: { id } })).response?.status).toBe(
    404,
  )
})

test('UID-less native contact export explains the unsupported identity without changing the card', async ({
  page,
  session,
}) => {
  const id = session.user.contactId
  const before = await nativeJmap(session.user, 'ContactCard/get', { ids: [id] })
  const original = (before.list as Record<string, unknown>[])[0]
  expect(original).toBeTruthy()
  expect(original.uid).toBeUndefined()
  const detail = await sdk.contactGet({ client: session.client, path: { id } })
  expect(detail.response?.status).toBe(200)
  const name = detail.data!.full_name
  let exports = 0
  let downloads = 0
  let writes = 0
  page.on('download', () => downloads++)
  page.on('request', (request) => {
    const path = new URL(request.url()).pathname
    if (!path.startsWith('/api/v1/contacts')) return
    if (request.method() === 'GET' && path.endsWith('/export')) exports++
    if (['POST', 'PATCH', 'DELETE'].includes(request.method())) writes++
  })
  await page.goto('/contacts')
  await page.locator('#contacts-search').fill(name)
  const outcome = page.waitForResponse(
    (response) => new URL(response.url()).pathname === `/api/v1/contacts/${id}/export`,
  )
  await page.getByRole('button', { name: `Export ${name} as vCard`, exact: true }).click()
  const response = await outcome
  expect(response.status()).toBe(409)
  expect(await response.json()).toMatchObject({ code: 'contact.export_uid_missing' })
  await expect(
    page.getByText(findErrorMessage('en', 'contact.export_uid_missing')!, {
      exact: true,
    }),
  ).toBeVisible()
  const after = await nativeJmap(session.user, 'ContactCard/get', { ids: [id] })
  expect((after.list as Record<string, unknown>[])[0]).toEqual(original)
  expect(exports).toBe(1)
  expect(writes).toBe(0)
  expect(downloads).toBe(0)
  await page.screenshot({
    path: test.info().outputPath('contacts-export-uid-missing.png'),
    fullPage: true,
  })
})

test('vCard import, native download and reimport retain Unicode and native-only metadata', async ({
  page,
  session,
}) => {
  const name = `Transfer Иван ${randomUUID()}`
  const uid = `urn:uuid:${randomUUID()}`
  const content = [
    'BEGIN:VCARD',
    'VERSION:4.0',
    `UID:${uid}`,
    `FN:${name}`,
    'N:Example;Иван;;;',
    'NICKNAME:Native nickname',
    'EMAIL;TYPE=work;PREF=1:transfer@example.org',
    'TEL;TYPE=work;PREF=1:+12025550101',
    'CATEGORIES:preserved',
    'ADR;TYPE=work:;;Example Street;Example City;;;',
    'URL:https://example.org/contact',
    'PHOTO;VALUE=uri:https://example.org/photo.png',
    'NOTE:Native metadata roundtrip',
    'END:VCARD',
    '',
  ].join('\r\n')
  const firstBook = await sdk.addressBookCreate({
    client: session.client,
    body: { name: `Import ${randomUUID()}` },
  })
  expect(firstBook.response?.status).toBe(200)
  const secondBook = await sdk.addressBookCreate({
    client: session.client,
    body: { name: `Reimport ${randomUUID()}` },
  })
  expect(secondBook.response?.status).toBe(200)
  const books = [firstBook.data!, secondBook.data!]
  const ids: string[] = []
  let dispatches = 0
  page.on('request', (request) => {
    if (
      new URL(request.url()).pathname === '/api/v1/contacts/import' &&
      request.method() === 'POST'
    )
      dispatches++
  })
  try {
    await page.goto('/contacts')
    await page.getByRole('button', { name: 'Import vCard', exact: true }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('combobox', { name: 'Destination address book' }).click()
    await page.getByRole('option', { name: books[0].name, exact: true }).click()
    await expect(dialog.getByRole('combobox', { name: 'Destination address book' })).toBeFocused()
    await dialog
      .locator('#contacts-import-file')
      .setInputFiles({ name: 'contacts.vcf', mimeType: 'text/vcard', buffer: Buffer.from(content) })
    expect(dispatches).toBe(0)
    const outcome = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/contacts/import' &&
        response.request().method() === 'POST',
    )
    await dialog.getByRole('button', { name: 'Import vCard', exact: true }).click()
    const imported = await outcome
    expect(imported.status()).toBe(200)
    const result = await imported.json()
    ids.push(...result.created.map((card: { id: string }) => card.id))
    expect(result.failed).toEqual([])
    expect(result.created).toHaveLength(1)
    expect(dispatches).toBe(1)
    await expect(dialog.getByRole('status')).toHaveText(
      translate('en', 'contacts.importResult', { created: 1, failed: 0 }),
    )
    expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(
      true,
    )
    await expect(dialog.getByRole('button', { name: 'Import vCard', exact: true })).toBeDisabled()
    await page.screenshot({
      path: test.info().outputPath('contacts-import-confirmed.png'),
      fullPage: true,
    })
    await dialog.getByRole('button', { name: 'Close', exact: true }).click()
    const before = await nativeJmap(session.user, 'ContactCard/get', { ids: [ids[0]] })
    const original = (before.list as Record<string, unknown>[])[0]
    expect(original.uid).toBe(uid)
    for (const field of ['nicknames', 'keywords', 'addresses', 'links', 'media'])
      expect(original[field]).toBeTruthy()
    await page.locator('#contacts-search').fill(name)
    const downloadEvent = page.waitForEvent('download')
    await page.getByRole('button', { name: `Export ${name} as vCard`, exact: true }).click()
    const download = await downloadEvent
    expect(download.suggestedFilename()).toBe('contact.vcf')
    const stream = await download.createReadStream()
    expect(stream).not.toBeNull()
    const chunks: Buffer[] = []
    for await (const chunk of stream!) chunks.push(Buffer.from(chunk))
    const exported = Buffer.concat(chunks).toString('utf8')
    expect(exported).toContain('BEGIN:VCARD')
    expect(exported).toContain(uid)
    expect(exported).toContain(name)
    const reimported = await sdk.contactImport({
      client: session.client,
      body: { content: exported, address_book_id: books[1].id },
    })
    expect(reimported.response?.status).toBe(200)
    ids.push(...reimported.data!.created.map((card) => card.id))
    expect(reimported.data!.failed).toEqual([])
    expect(reimported.data!.created).toHaveLength(1)
    const after = await nativeJmap(session.user, 'ContactCard/get', { ids: [ids[1]] })
    const copy = (after.list as Record<string, unknown>[])[0]
    for (const field of [
      'uid',
      'name',
      'nicknames',
      'keywords',
      'emails',
      'phones',
      'addresses',
      'links',
      'media',
      'notes',
    ])
      expect(copy[field]).toEqual(original[field])
    expect(copy.addressBookIds).toEqual({ [books[1].id]: true })
    // Native UID uniqueness is per book. A duplicate must not overwrite the
    // existing contact; another valid card in the same file can still succeed.
    const freshName = `Second transfer ${randomUUID()}`
    const mixed =
      content + content.replace(uid, `urn:uuid:${randomUUID()}`).replace(name, freshName)
    const partial = await sdk.contactImport({
      client: session.client,
      body: { content: mixed, address_book_id: books[0].id },
    })
    expect(partial.response?.status).toBe(200)
    ids.push(...partial.data!.created.map((card) => card.id))
    expect(partial.data!.created).toHaveLength(1)
    expect(partial.data!.created[0].full_name).toBe(freshName)
    expect(partial.data!.failed).toMatchObject([{ index: 0, code: 'contact.uid_exists' }])
    const retained = await nativeJmap(session.user, 'ContactCard/get', { ids: [ids[0]] })
    expect((retained.list as Record<string, unknown>[])[0]).toEqual(original)
    // Two distinct cards with the same UID in different books are not a safe
    // JMAP-to-DAV correspondence. Do not silently export the first match.
    const ambiguous = await sdk.contactExport({ client: session.client, path: { id: ids[0] } })
    expect(ambiguous.response?.status).toBe(409)
    expect(ambiguous.error).toMatchObject({ code: 'contact.export_ambiguous' })
    expect(dispatches).toBe(1)
  } finally {
    for (const id of ids)
      expect((await sdk.contactDelete({ client: session.client, path: { id } })).response?.ok).toBe(
        true,
      )
    for (const book of books)
      expect(
        (await sdk.addressBookDelete({ client: session.client, path: { id: book.id } })).response
          ?.ok,
      ).toBe(true)
  }
})

test('201 identical native contacts remain reachable for editing and deletion across pages', async ({
  page,
  browser,
  session,
  isMobile,
}) => {
  const name = `Pagination ${randomUUID()} with a deliberately long address book display name`
  const createdBook = await sdk.addressBookCreate({ client: session.client, body: { name } })
  expect(createdBook.response?.status).toBe(200)
  const bookId = createdBook.data!.id
  const ids: string[] = []
  let deletedId: string | undefined
  let otherContext: Awaited<ReturnType<typeof browser.newContext>> | undefined
  try {
    // Bounded native sets avoid assuming a server's maximum objects per mutation.
    for (let start = 0; start < 201; start += 50) {
      const create = Object.fromEntries(
        Array.from({ length: Math.min(50, 201 - start) }, (_, offset) => [
          `card${String(start + offset).padStart(3, '0')}`,
          {
            '@type': 'Card',
            version: '1.0',
            uid: randomUUID(),
            kind: 'individual',
            name: { full: name },
            addressBookIds: { [bookId]: true },
            emails: {
              native: { address: 'contact@example.org', contexts: { work: true }, pref: 1 },
            },
            nicknames: { native: { name: 'Preserved native nickname' } },
            keywords: { preserved: true },
          },
        ]),
      )
      const seeded = await nativeJmap(session.user, 'ContactCard/set', { create })
      const created = seeded.created as Record<string, { id: string }>
      expect(Object.keys(created)).toHaveLength(Math.min(50, 201 - start))
      ids.push(...Object.values(created).map((card) => card.id))
    }
    const first = await sdk.contactList({
      client: session.client,
      query: { q: name, address_book: bookId },
    })
    expect(first.data?.total).toBe(201)
    expect(first.data?.items).toHaveLength(200)
    // Raw HTTP exercises position against the route without assuming a generated query DTO.
    const secondResponse = await page.request.get(
      `/api/v1/contacts?${new URLSearchParams({ q: name, address_book: bookId, position: '200' })}`,
    )
    expect(secondResponse.status()).toBe(200)
    const second = await secondResponse.json()
    expect(second.total).toBe(201)
    expect(second.items).toHaveLength(1)
    const lastId: string = second.items[0].id
    // Native IDs are opaque variable-length strings, not creation-order counters.
    // All names match, so the search contract breaks ties by the ID string.
    const orderedIds = [...ids].sort()
    expect(first.data!.items.map((card) => card.id)).toEqual(orderedIds.slice(0, 200))
    expect(lastId).toBe(orderedIds[200])
    const firstIds = new Set(first.data!.items.map((card) => card.id))
    expect(firstIds.has(lastId)).toBe(false)
    expect(new Set([...firstIds, lastId])).toEqual(new Set(ids))
    const before = await nativeJmap(session.user, 'ContactCard/get', { ids: [lastId] })
    const beforeCard = (before.list as Record<string, unknown>[])[0]

    otherContext = await browser.newContext({ baseURL: nativeContext().origins.user })
    const other = await login(await otherContext.newPage(), 1)
    const otherPage = await sdk.contactList({ client: other.client, query: { q: name } })
    expect(otherPage.data?.total).toBe(0)
    expect(otherPage.data?.items).toEqual([])

    await page.goto('/contacts')
    await page.getByRole('combobox', { name: 'Address books' }).click()
    await page.getByRole('option', { name, exact: true }).click()
    // Wait for the closing Select to restore focus before typing into another control.
    await expect(page.getByRole('combobox', { name: 'Address books' })).toBeFocused()
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
      page.viewportSize()!.width,
    )
    const search = page.locator('#contacts-search')
    await search.fill(name)
    await expect(search).toHaveAttribute('aria-expanded', 'true')
    const suggestion = page.getByRole('listbox').getByRole('option').first()
    if (isMobile) await suggestion.tap()
    else await suggestion.click()
    await expect(search).toBeFocused()
    await expect(search).toHaveAttribute('aria-expanded', 'false')
    await search.press('ArrowDown')
    await expect(search).toHaveAttribute('aria-expanded', 'true')
    await search.press('Escape')
    await expect(search).toHaveAttribute('aria-expanded', 'false')
    await search.press('ArrowDown')
    await expect(search).toHaveAttribute('aria-expanded', 'true')
    await expect(page.locator('tbody tr')).toHaveCount(200)
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    await expect(search).toHaveAttribute('aria-expanded', 'false')
    await expect(page.getByRole('listbox')).toHaveCount(0)
    await expect(page.locator('tbody tr')).toHaveCount(1)
    await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeDisabled()
    await page.screenshot({
      path: test.info().outputPath('contacts-last-page-desktop.png'),
      fullPage: true,
    })
    await page.getByRole('button', { name: `Edit ${name}`, exact: true }).click()
    await page.locator('#contact-full-name').fill(`${name} edited`)
    const updated = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === `/api/v1/contacts/${lastId}` &&
        response.request().method() === 'PATCH',
    )
    await page.getByRole('dialog').getByRole('button', { name: 'Save', exact: true }).click()
    expect((await updated).status()).toBe(200)
    await expect(page.locator('tbody tr')).toHaveCount(200)
    const after = await nativeJmap(session.user, 'ContactCard/get', { ids: [lastId] })
    const afterCard = (after.list as Record<string, unknown>[])[0]
    expect((afterCard.name as { full: string }).full).toBe(`${name} edited`)
    for (const field of ['uid', 'kind', 'emails', 'nicknames', 'keywords'])
      expect(afterCard[field]).toEqual(beforeCard[field])
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    await expect(page.locator('tbody tr')).toHaveCount(1)
    await page.setViewportSize({ width: 390, height: 844 })
    await page.screenshot({
      path: test.info().outputPath('contacts-last-page-mobile.png'),
      fullPage: true,
    })
    await page.getByRole('button', { name: `Delete ${name} edited`, exact: true }).click()
    const removed = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === `/api/v1/contacts/${lastId}` &&
        response.request().method() === 'DELETE',
    )
    await page.getByRole('alertdialog').getByRole('button', { name: 'Delete', exact: true }).click()
    expect((await removed).status()).toBe(204)
    deletedId = lastId
    const deleted = await nativeJmap(session.user, 'ContactCard/get', { ids: [lastId] })
    expect(deleted.list).toEqual([])
    await expect(page.locator('tbody tr')).toHaveCount(200)
    await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeDisabled()
    const emptyResponse = await page.request.get(
      `/api/v1/contacts?${new URLSearchParams({ q: name, address_book: bookId, position: '200' })}`,
    )
    const empty = await emptyResponse.json()
    expect(emptyResponse.status()).toBe(200)
    expect(empty.total).toBe(200)
    expect(empty.items).toEqual([])
  } finally {
    await otherContext?.close()
    const destroy = ids.filter((id) => id !== deletedId)
    for (let start = 0; start < destroy.length; start += 50) {
      await nativeJmap(session.user, 'ContactCard/set', {
        destroy: destroy.slice(start, start + 50),
      })
    }
    await sdk.addressBookDelete({ client: session.client, path: { id: bookId } })
  }
})

test('a second real organizer schedules a fresh invitation and native RSVP persists', async ({
  page,
  browser,
  session,
}) => {
  const context = await browser.newContext({ baseURL: nativeContext().origins.user })
  let eventId: string | undefined
  const name = `Scheduled acceptance ${randomUUID()}`
  try {
    const organizer = await login(await context.newPage(), 1)
    const created = await sdk.createCalendarEvent({
      client: organizer.client,
      body: {
        calendar_id: organizer.user.calendarId,
        title: name,
        description: 'Public native scheduling proof',
        start: `${nativeContext().seedDate}T14:00:00`,
        time_zone: 'UTC',
        duration_minutes: 30,
        all_day: false,
        attendees: [session.user.email],
      },
    })
    expect(created.response?.status).toBe(201)
    eventId = created.data!.id
    let attendeeId: string | undefined
    await expect
      .poll(
        async () => {
          const events = await sdk.listCalendarEvents({
            client: session.client,
            query: {
              calendar_id: session.user.calendarId,
              time_zone: 'UTC',
              after: `${nativeContext().seedDate}T00:00:00`,
              before: `${nativeContext().seedDate}T23:59:59`,
            },
          })
          const attendee = events.data?.find((event) => event.title === name)
          attendeeId = attendee?.baseEventId ?? attendee?.id
          return Boolean(attendeeId)
        },
        { timeout: 30_000 },
      )
      .toBe(true)
    const before = await nativeJmap(session.user, 'CalendarEvent/get', { ids: [attendeeId] })
    const event = (before.list as Record<string, unknown>[])[0]
    expect(event.isOrigin).toBe(false)
    expect(Boolean(event.participants)).toBe(true)
    await page.goto('/calendar')
    await page.locator('#calendar-date').fill(nativeContext().seedDate)
    const invitation = page
      .getByRole('article')
      .filter({
        has: page.getByRole('heading', { name, exact: true }),
      })
      .first()
    await expect(invitation).toBeVisible()
    const response = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname.endsWith('/rsvp') &&
        response.request().method() === 'POST',
    )
    await invitation.getByRole('button', { name: /^accept$/i }).click()
    expect((await response).ok()).toBe(true)
    await expect
      .poll(
        async () => {
          const read = await nativeJmap(session.user, 'CalendarEvent/get', { ids: [attendeeId] })
          const own = (
            read.list as {
              participants?: Record<
                string,
                { calendarAddress?: string; participationStatus?: string }
              >
            }[]
          )[0]
          return Object.values(own.participants ?? {}).some(
            (participant) =>
              participant.calendarAddress === `mailto:${session.user.email}` &&
              participant.participationStatus === 'accepted',
          )
        },
        { timeout: 30_000 },
      )
      .toBe(true)
    await sdk.deleteCalendarEvent({ client: session.client, path: { id: attendeeId! } })
  } finally {
    if (eventId) {
      const organizerPage = context.pages()[0]
      const organizer = await sdk.me({ client: personalClient(organizerPage) })
      if (organizer.data)
        await sdk.deleteCalendarEvent({
          client: personalClient(organizerPage, organizer.data.csrf_token),
          path: { id: eventId },
        })
    }
    await context.close()
  }
})

test('a native folder hierarchy renders nested on desktop and as ancestry in the mobile picker', async ({
  page,
  session,
}) => {
  const suffix = randomUUID()
  const names = {
    parent: `Parent ${suffix}`,
    child: `Child ${suffix}`,
    grandchild: `Grandchild ${suffix}`,
    created: `Created ${suffix}`,
  }
  const created: string[] = []
  let childId: string | undefined
  let grandchildId: string | undefined
  let folderWrites = 0
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === '/api/v1/mail/folders' && request.method() === 'POST')
      folderWrites++
  })
  try {
    const parent = await sdk.userMailCreateFolder({
      client: session.client,
      body: { name: names.parent, parent_id: null },
    })
    expect(parent.response?.status).toBe(200)
    created.push(parent.data!.id)
    const child = await sdk.userMailCreateFolder({
      client: session.client,
      body: { name: names.child, parent_id: parent.data!.id },
    })
    expect(child.response?.status).toBe(200)
    childId = child.data!.id
    created.push(childId)
    const grandchild = await sdk.userMailCreateFolder({
      client: session.client,
      body: { name: names.grandchild, parent_id: childId },
    })
    expect(grandchild.response?.status).toBe(200)
    grandchildId = grandchild.data!.id
    created.push(grandchildId)
    const seeded = await sdk.userMailFolders({ client: session.client })
    expect(seeded.data?.find((folder) => folder.id === childId)?.parent_id).toBe(parent.data!.id)
    expect(seeded.data?.find((folder) => folder.id === grandchildId)?.parent_id).toBe(childId)

    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.goto('/mail')
    const parentButton = page.getByRole('button', { name: new RegExp(names.parent) })
    const childButton = page.getByRole('button', { name: new RegExp(names.child) })
    await expect(parentButton).toBeVisible()
    // The native child is a nested list item inside the parent's branch, and the
    // grandchild is nested one level deeper; the desktop tree is not flat.
    const parentItem = page.locator('nav li').filter({ has: parentButton })
    await expect(parentItem.locator('ul button', { hasText: new RegExp(names.child) })).toHaveCount(
      1,
    )
    const childItem = parentItem.locator('li').filter({ has: childButton })
    await expect(
      childItem.locator('ul button', { hasText: new RegExp(names.grandchild) }),
    ).toHaveCount(1)

    const childMessages = page.waitForResponse((response) => {
      const url = new URL(response.url())
      return url.pathname === '/api/v1/mail/messages' && url.searchParams.get('folder') === childId
    })
    await childButton.click()
    expect((await childMessages).status()).toBe(200)
    await page.screenshot({
      path: test.info().outputPath('mail-folder-hierarchy-desktop.png'),
      fullPage: true,
    })

    // The mobile picker labels the grandchild with its full native ancestry.
    await page.setViewportSize({ width: 390, height: 844 })
    const picker = page.getByRole('combobox', { name: 'Folders' })
    await picker.click()
    const grandchildOption = page.getByRole('option', {
      name: new RegExp(`${names.parent} / ${names.child} / ${names.grandchild}`),
    })
    await expect(grandchildOption).toBeVisible()
    const grandchildMessages = page.waitForResponse((response) => {
      const url = new URL(response.url())
      return (
        url.pathname === '/api/v1/mail/messages' && url.searchParams.get('folder') === grandchildId
      )
    })
    await grandchildOption.click()
    expect((await grandchildMessages).status()).toBe(200)
    await expect(picker).toContainText(`${names.parent} / ${names.child} / ${names.grandchild}`)
    await page.screenshot({
      path: test.info().outputPath('mail-folder-hierarchy-mobile.png'),
      fullPage: true,
    })

    // A new folder is created under the parent chosen in the dialog's own control.
    await page.setViewportSize({ width: 1440, height: 1000 })
    folderWrites = 0
    await page.getByRole('button', { name: 'New folder', exact: true }).click()
    const dialog = page.getByRole('dialog')
    await dialog.locator('#mail-folder-name').fill(names.created)
    await dialog.getByRole('combobox', { name: 'Parent folder' }).click()
    await page
      .getByRole('option', {
        name: new RegExp(`^${names.parent} / ${names.child}$`),
      })
      .click()
    const createRequest = page.waitForRequest(
      (request) =>
        new URL(request.url()).pathname === '/api/v1/mail/folders' && request.method() === 'POST',
    )
    const createOutcome = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/mail/folders' &&
        response.request().method() === 'POST',
    )
    await dialog.getByRole('button', { name: 'Save', exact: true }).click()
    const posted = await createRequest
    expect(posted.postDataJSON().parent_id).toBe(childId)
    const outcome = await createOutcome
    expect(outcome.status()).toBe(200)
    created.push((await outcome.json()).id)
    expect(folderWrites).toBe(1)
    const readback = await sdk.userMailFolders({ client: session.client })
    expect(
      readback.data?.find((folder) => folder.id === created[created.length - 1])?.parent_id,
    ).toBe(childId)
    await expect(dialog).not.toBeVisible()
    await expect(page.getByRole('button', { name: new RegExp(names.created) })).toBeVisible()
    await page.screenshot({
      path: test.info().outputPath('mail-folder-hierarchy.png'),
      fullPage: true,
    })
  } finally {
    // Children must be destroyed before their parents; a nonempty folder is refused.
    for (const id of [...created].reverse()) {
      expect(
        (await sdk.userMailDeleteFolder({ client: session.client, path: { id } })).response?.ok,
      ).toBe(true)
    }
  }
})

test('a forward starts a fresh owned native message: the raw rich body and inline part survive save, rebinding and one send', async ({
  page,
  browser,
  session,
}) => {
  const run = randomUUID()
  const subject = `Forward ${run}`
  const regularText = `Regular attachment ${run}`
  const png = inlinePng
  const rawHtml =
    '<p>Иван ☃ native forward</p><p><img src="cid:pic@example.org" alt="logo"> <a href="https://example.org">Native link</a></p>'
  const ownBcc = `forward-blind-${run}@example.org`
  const owned = new Set<string>()
  const submissions = new Set<string>()
  const b64 = (value: string | Buffer) => Buffer.from(value).toString('base64')
  const upload = (client: typeof session.client, name: string, mime: string, data: string) =>
    sdk.userMailUpload({ client, body: { name, mime, data } })
  let foreign: Awaited<ReturnType<typeof nativeForeignPool>> | undefined
  const secondContext = await browser.newContext({ baseURL: nativeContext().origins.user })
  try {
    const textUp = await upload(session.client, 'notes.txt', 'text/plain', b64(regularText))
    const imageUp = await upload(session.client, 'logo.png', 'image/png', b64(png))
    expect([textUp.response?.status, imageUp.response?.status]).toEqual([200, 200])
    const created = await nativeJmap(session.user, 'Email/set', {
      create: {
        source: {
          mailboxIds: { [session.user.mailboxIds.inbox]: true },
          from: [{ email: session.user.email, name: 'Sender' }],
          to: [{ email: 'recipient@example.org' }],
          bcc: [{ email: `source-blind-${run}@example.org` }],
          inReplyTo: ['<earlier@example.org>'],
          references: ['<root@example.org>'],
          subject,
          textBody: [{ partId: 'text', type: 'text/plain' }],
          htmlBody: [{ partId: 'html', type: 'text/html' }],
          bodyValues: { text: { value: 'Иван ☃ native forward' }, html: { value: rawHtml } },
          attachments: [
            {
              blobId: textUp.data!.blob_id,
              name: 'notes.txt',
              type: 'text/plain',
              disposition: 'attachment',
            },
            {
              blobId: imageUp.data!.blob_id,
              type: 'image/png',
              disposition: 'inline',
              cid: 'pic@example.org',
            },
          ],
        },
      },
    })
    const sourceId = (created.created as Record<string, { id: string }> | undefined)?.source?.id
    expect(sourceId, 'native source creation must succeed').toBeTruthy()
    owned.add(sourceId!)
    const sourceProps = ['subject', 'htmlBody', 'textBody', 'bodyValues']
    const readSource = async () =>
      nativeJmap(session.user, 'Email/get', {
        ids: [sourceId!],
        properties: sourceProps,
        fetchHTMLBodyValues: true,
        fetchTextBodyValues: true,
      })
    const source = ((await readSource()).list as Record<string, unknown>[])[0]
    const values = source.bodyValues as Record<string, { value: string }>
    const htmlPart = (source.htmlBody as { partId: string }[])[0].partId
    const textPart = (source.textBody as { partId: string }[])[0].partId
    const storedHtml = values[htmlPart].value
    const storedText = values[textPart].value

    const forward = await sdk.userMailForward({ client: session.client, path: { id: sourceId! } })
    const forwardError = forward.error as { code?: unknown } | undefined
    const forwardCode = typeof forwardError?.code === 'string' ? forwardError.code : undefined
    if (forward.response?.status !== 200) {
      let nativeParts: Record<string, unknown> = {}
      let nativeReadFailed = false
      try {
        const inspected = await nativeJmap(session.user, 'Email/get', {
          ids: [sourceId!],
          properties: ['bodyStructure', 'textBody', 'htmlBody', 'attachments'],
        })
        nativeParts = (inspected.list as Record<string, unknown>[])[0] ?? {}
      } catch {
        nativeReadFailed = true
      }
      const partShape = (value: unknown, depth = 0): unknown => {
        if (!value || typeof value !== 'object' || Array.isArray(value) || depth > 4) return null
        const part = value as Record<string, unknown>
        const shape = Object.fromEntries(
          [
            'partId',
            'blobId',
            'type',
            'charset',
            'name',
            'cid',
            'disposition',
            'size',
            'language',
            'location',
          ]
            .filter((key) => Object.hasOwn(part, key))
            .map((key) => [key, part[key]]),
        )
        if (Array.isArray(part.subParts))
          shape.subParts = part.subParts.slice(0, 16).map((child) => partShape(child, depth + 1))
        return shape
      }
      const partList = (value: unknown) =>
        Array.isArray(value) ? value.slice(0, 16).map((part) => partShape(part)) : null
      const metadata = Buffer.from(
        JSON.stringify(
          {
            code: forwardCode ?? null,
            nativeReadFailed,
            bodyStructure: partShape(nativeParts.bodyStructure),
            textBody: partList(nativeParts.textBody),
            htmlBody: partList(nativeParts.htmlBody),
            attachments: partList(nativeParts.attachments),
            bodyValues: Object.fromEntries(
              Object.entries(values).map(([id, body]) => [
                id,
                {
                  valueUtf8Bytes: Buffer.byteLength(body.value),
                  ...Object.fromEntries(
                    ['isTruncated', 'isEncodingProblem']
                      .filter((key) => Object.hasOwn(body, key))
                      .map((key) => [key, (body as Record<string, unknown>)[key]]),
                  ),
                },
              ]),
            ),
          },
          null,
          2,
        ),
      )
      const metadataPath = test.info().outputPath('native-forward-metadata.json')
      await writeFile(metadataPath, metadata, { mode: 0o600, flag: 'wx' })
      await test.info().attach('native-forward-metadata.json', {
        contentType: 'application/json',
        path: metadataPath,
      })
    }
    expect(forward.response?.status, forwardCode).toBe(200)
    const fwd = forward.data!
    // Blank recipients, a fresh message and the canonical native body, not the request string.
    expect([fwd.subject, fwd.forward_of_message, fwd.reply_to_message]).toEqual([
      `Fwd: ${subject}`,
      sourceId,
      null,
    ])
    expect([fwd.to, fwd.cc, fwd.bcc]).toEqual([[], [], []])
    expect([fwd.html, fwd.text]).toEqual([storedHtml, storedText])
    const meta = (name: string) => (fwd.attachments ?? []).find((part) => part.name === name)
    expect(meta('notes.txt')).toMatchObject({ mime: 'text/plain', inline: false })
    expect(meta('notes.txt')?.cid == null).toBe(true)
    expect(fwd.attachments?.find((part) => part.cid === 'pic@example.org')).toMatchObject({
      name: null,
      mime: 'image/png',
      cid: 'pic@example.org',
      inline: true,
    })

    const second = await login(await secondContext.newPage(), 1)
    const foreignUp = await upload(second.client, 'foreign.txt', 'text/plain', b64(run))
    expect(foreignUp.response?.status).toBe(200)
    // Native IDs are account-local. More distinct foreign records than the entire
    // owner population guarantees a foreign-only ID without guessing an ordinal.
    const population = await nativeJmap(session.user, 'Email/query', {
      limit: 1,
      calculateTotal: true,
    })
    expect(Number.isSafeInteger(population.total)).toBe(true)
    expect(population.total as number).toBeGreaterThanOrEqual(0)
    expect(population.total as number).toBeLessThanOrEqual(64)
    const foreignCreate = Object.fromEntries(
      Array.from({ length: (population.total as number) + 1 }, (_, index) => [
        `foreign${index}`,
        {
          mailboxIds: { [second.user.mailboxIds.inbox]: true },
          from: [{ email: second.user.email }],
          to: [{ email: second.user.email }],
          subject: `Foreign ${run} ${index}`,
          textBody: [{ partId: 'text', type: 'text/plain' }],
          bodyValues: { text: { value: 'Foreign body' } },
          attachments: [
            {
              blobId: foreignUp.data!.blob_id,
              name: 'foreign.txt',
              type: 'text/plain',
              disposition: 'attachment',
            },
          ],
        },
      ]),
    )
    foreign = await nativeForeignPool(session.user, second.user, 'Email', foreignCreate)
    // A foreign-only source is denied by the owner-scoped forward route; a foreign blob
    // cannot substitute an owned forward part, and the refusal precedes any mutation.
    expect(
      (await sdk.userMailForward({ client: session.client, path: { id: foreign.id } })).response
        ?.status,
    ).toBe(404)
    const substituted: DraftWrite = {
      compose: {
        ...fwd,
        to: [{ email: session.user.email, name: null }],
        attachments: (fwd.attachments ?? []).map((file) =>
          file.name === 'notes.txt' ? { ...file, blob_id: foreignUp.data!.blob_id } : file,
        ),
      },
      previous_id: null,
    }
    expect(
      (await sdk.userMailSaveDraft({ client: session.client, body: substituted })).response?.status,
    ).toBe(404)
    const untouched = ((await readSource()).list as Record<string, unknown>[])[0]
    expect(untouched.subject).toBe(subject)
    expect((untouched.bodyValues as Record<string, { value: string }>)[htmlPart].value).toBe(
      storedHtml,
    )

    let saves = 0
    let sends = 0
    page.on('request', (request) => {
      if (request.method() !== 'POST') return
      const pathname = new URL(request.url()).pathname
      if (pathname === '/api/v1/mail/drafts') saves++
      if (pathname === '/api/v1/mail/send') sends++
    })
    await page.goto('/mail')
    await page.getByText(subject, { exact: true }).first().click()
    await expect(page.getByRole('button', { name: 'Forward', exact: true })).toBeVisible()
    const now = new Date()
    await page.clock.install({ time: now })
    await page.getByRole('button', { name: 'Forward', exact: true }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog.locator('#compose-subject')).toHaveValue(`Fwd: ${subject}`)
    for (const field of ['to', 'cc', 'bcc'])
      await expect(dialog.locator(`#compose-${field}`)).toHaveValue('')
    await expect(dialog.getByText('notes.txt', { exact: true }).first()).toBeVisible()
    // The inline part carries its own localized marker in the attachment row.
    await expect(dialog.getByText(/Unnamed attachment\s*·\s*Inline/)).toBeVisible()
    // Unsupported rich markup (<img>) never reaches Tiptap: the body stays a read-only preview.
    await expect(dialog.getByText(/uses formatting or parts this editor cannot show/)).toBeVisible()
    await expect(dialog.locator('#compose-body')).toHaveAttribute('readonly', '')
    await page.clock.pauseAt(new Date(now.getTime() + 60_000))
    await page.clock.fastForward(3000)
    expect(saves, 'mounting a forward must not autosave it').toBe(0)

    await dialog.locator('#compose-to').fill('recipient@example.org')
    await dialog.getByRole('button', { name: 'Bcc', exact: true }).click()
    await expect(dialog.locator('#compose-bcc')).toBeVisible()
    await expect(dialog.locator('#compose-bcc')).toBeEditable()
    await dialog.locator('#compose-bcc').fill(ownBcc)
    await dialog.locator('#compose-subject').fill(`Fwd: ${subject} edited`)
    const save = () =>
      page.waitForResponse(
        (response) =>
          new URL(response.url()).pathname === '/api/v1/mail/drafts' &&
          response.request().method() === 'POST',
      )
    const firstWait = save()
    await dialog.getByRole('button', { name: 'Save draft', exact: true }).click()
    const firstOutcome = await firstWait
    expect(firstOutcome.status()).toBe(200)
    const first = (await firstOutcome.json()) as { id: string; attachments: ComposeAttachment[] }
    owned.add(first.id)
    expect(saves).toBe(1)
    // The response carries the draft's own canonical part identities, by exact metadata.
    expect(first.attachments).toHaveLength(2)
    expect(first.attachments.find((part) => part.name === 'notes.txt')).toMatchObject({
      inline: false,
      mime: 'text/plain',
    })
    expect(first.attachments.find((part) => part.cid === 'pic@example.org')).toMatchObject({
      name: null,
      mime: 'image/png',
      cid: 'pic@example.org',
      inline: true,
    })
    const firstRead = await sdk.userMailDraft({ client: session.client, path: { id: first.id } })
    expect([firstRead.response?.status, firstRead.data?.html, firstRead.data?.text]).toEqual([
      200,
      storedHtml,
      storedText,
    ])
    // The next save and send must no longer depend on the source. Destroy it first.
    await expect(dialog.getByRole('button', { name: 'Save draft', exact: true })).toBeDisabled()
    const removed = await nativeJmap(session.user, 'Email/set', { destroy: [sourceId!] })
    expect(new Set(removed.destroyed as string[])).toEqual(new Set([sourceId!]))
    owned.delete(sourceId!)
    expect(
      (await nativeJmap(session.user, 'Email/get', { ids: [sourceId!], properties: ['id'] })).list,
    ).toEqual([])

    await dialog.locator('#compose-subject').fill(`Fwd: ${subject} again`)
    const secondWait = save()
    await dialog.getByRole('button', { name: 'Save draft', exact: true }).click()
    const secondOutcome = await secondWait
    expect(secondOutcome.status()).toBe(200)
    const replacement = (await secondOutcome.json()) as { id: string }
    owned.add(replacement.id)
    owned.delete(first.id)
    expect(saves).toBe(2)
    expect(
      (await nativeJmap(session.user, 'Email/get', { ids: [first.id], properties: ['id'] })).list,
    ).toEqual([])
    const secondRead = await sdk.userMailDraft({
      client: session.client,
      path: { id: replacement.id },
    })
    expect([secondRead.data?.html, secondRead.data?.bcc]).toEqual([
      storedHtml,
      [{ email: ownBcc, name: null }],
    ])
    await page.screenshot({ path: test.info().outputPath('native-forward.png'), fullPage: true })

    const dispatch = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === '/api/v1/mail/send' &&
        response.request().method() === 'POST',
    )
    await dialog.getByRole('button', { name: 'Send', exact: true }).click()
    const sentResponse = await dispatch
    expect(sentResponse.status()).toBe(200)
    const sent: SendResult = await sentResponse.json()
    expect([sent.status, sends]).toEqual(['sent', 1])
    expect(typeof sent.filed).toBe('boolean')
    const observed = await sdk.userMailOperation({
      client: session.client,
      path: { id: sent.operation_id },
    })
    expect(observed.response?.status).toBe(200)
    expect(observed.data).toEqual(sent)
    if (!sent.filed) {
      // Submission is already confirmed. A conditional cleanup conflict may
      // retain the source draft, but must not hide the send or dispatch again.
      const retained = await sdk.userMailDraft({
        client: session.client,
        path: { id: replacement.id },
      })
      expect(retained.response?.status).toBe(200)
      expect(retained.data?.html).toBe(storedHtml)
      await expect(
        dialog.getByText(/Submission succeeded, but Sent filing or draft cleanup/),
      ).toBeVisible()
    }
    owned.add(sent.email_id!)
    submissions.add(sent.submission_id!)
    const sentProps = [
      'htmlBody',
      'textBody',
      'bodyValues',
      'attachments',
      'bodyStructure',
      'bcc',
      'inReplyTo',
      'references',
      'mailboxIds',
    ]
    const message = (
      (
        await nativeJmap(session.user, 'Email/get', {
          ids: [sent.email_id!],
          properties: sentProps,
          fetchHTMLBodyValues: true,
          fetchTextBodyValues: true,
        })
      ).list as Record<string, unknown>[]
    )[0]
    const sentHtml = (message.bodyValues as Record<string, { value: string }>)[
      (message.htmlBody as { partId: string }[])[0].partId
    ].value
    expect(sentHtml).toContain('Иван ☃')
    expect(sentHtml).toContain('cid:pic@example.org')
    expect(sentHtml).toBe(storedHtml)
    expect(
      (message.bodyValues as Record<string, { value: string }>)[
        (message.textBody as { partId: string }[])[0].partId
      ].value,
    ).toBe(storedText)
    expect([message.bcc ?? [], message.inReplyTo ?? [], message.references ?? []]).toEqual([
      [],
      [],
      [],
    ])
    expect((message.mailboxIds as Record<string, boolean>)[session.user.mailboxIds.sent]).toBe(true)
    const sentMatches = await nativeJmap(session.user, 'EmailSubmission/query', {
      filter: { emailIds: [sent.email_id!] },
      limit: 10,
      calculateTotal: true,
    })
    expect(sentMatches.total).toBe(1)
    expect(sentMatches.ids).toEqual([sent.submission_id])
    const raw = await sdk.userMailRaw({
      client: session.client,
      path: { id: sent.email_id! },
      parseAs: 'text',
    })
    const header = String(raw.data).split(/\r?\n\r?\n/, 1)[0]
    expect([
      /^bcc:/im.test(header),
      /^in-reply-to:/im.test(header),
      /^references:/im.test(header),
    ]).toEqual([false, false, false])
    type SentPart = {
      blobId: string | null
      name?: string | null
      type: string
      cid?: string | null
      disposition?: string | null
      subParts?: SentPart[] | null
    }
    const sentParts: SentPart[] = []
    const collectParts = (part: SentPart) => {
      if (part.subParts?.length) part.subParts.forEach(collectParts)
      else sentParts.push(part)
    }
    collectParts(message.bodyStructure as SentPart)
    expect(sentParts).toHaveLength(4)
    const regularParts = sentParts.filter((part) => part.name === 'notes.txt')
    const inlineParts = sentParts.filter(
      (part) => (part.cid ?? '').replace(/[<>]/g, '') === 'pic@example.org',
    )
    expect(regularParts).toHaveLength(1)
    expect(inlineParts).toHaveLength(1)
    const sentRegular = regularParts[0]!
    const sentInline = inlineParts[0]!
    expect(sentRegular).toMatchObject({ type: 'text/plain', disposition: 'attachment' })
    expect(sentInline).toMatchObject({ type: 'image/png', disposition: 'inline' })
    expect(sentInline.name ?? null).toBeNull()
    expect((sentInline.cid ?? '').replace(/[<>]/g, '')).toBe('pic@example.org')
    // Content identity is the downloaded bytes, never a native blob id.
    const regularPart = await sdk.userMailPart({
      client: session.client,
      path: { id: sent.email_id!, blob: sentRegular.blobId! },
      parseAs: 'text',
    })
    expect(regularPart.data).toBe(regularText)
    const imagePart = await sdk.userMailPart({
      client: session.client,
      path: { id: sent.email_id!, blob: sentInline.blobId! },
      parseAs: 'arrayBuffer',
    })
    expect(Buffer.from(imagePart.data as unknown as ArrayBuffer).equals(png)).toBe(true)
  } finally {
    if (foreign) await foreign.destroy()
    await secondContext.close()
    if (submissions.size)
      await nativeJmap(session.user, 'EmailSubmission/set', { destroy: [...submissions] })
    if (owned.size) {
      const existing = (
        (await nativeJmap(session.user, 'Email/get', { ids: [...owned], properties: ['id'] }))
          .list as { id: string }[]
      ).map((record) => record.id)
      if (existing.length)
        expect(
          new Set(
            (await nativeJmap(session.user, 'Email/set', { destroy: existing }))
              .destroyed as string[],
          ),
        ).toEqual(new Set(existing))
    }
  }
})
