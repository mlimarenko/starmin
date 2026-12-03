import { randomUUID } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { connect as connectTcp, type Socket } from 'node:net'
import { connect as connectTls } from 'node:tls'
import {
  adminCredentialStep,
  adminLogin,
  adminMutation,
  adminRead,
  test,
  expect,
} from './admin-context'
import { nativeContext, privateFile, type NativeUser } from './native-context'
import { nativeJmap } from './native-tls'
import type { ListAdmissionView, ListDetail } from '../src/api/generated/types.gen'

/** A real TLS-authenticated SMTP session; authentication payloads never enter assertions. */
async function recipientProbe(user: NativeUser | null, recipients: string[], subject?: string) {
  const context = nativeContext()
  const tlsOptions = {
    servername: new URL(context.origins.native).hostname,
    ca: readFileSync(context.caFile),
    rejectUnauthorized: true,
  }
  let socket: Socket = user
    ? connectTls({ host: 'stalwart', port: 465, ...tlsOptions })
    : connectTcp({ host: 'stalwart', port: 25 })
  let buffer = ''
  let phase = `${user ? 'submission' : 'inbound'} greeting for ${recipients[0]}`
  let failure: Error | null = null
  let waiter: { resolve: (code: number) => void; reject: (error: Error) => void } | null = null
  function drain() {
    if (!waiter) return
    if (failure) {
      waiter.reject(failure)
      waiter = null
      return
    }
    while (buffer.includes('\r\n')) {
      const end = buffer.indexOf('\r\n')
      const line = buffer.slice(0, end)
      buffer = buffer.slice(end + 2)
      if (/^\d{3} /.test(line)) {
        waiter.resolve(Number(line.slice(0, 3)))
        waiter = null
        return
      }
      if (!/^\d{3}-/.test(line)) {
        failure = new Error('Malformed native SMTP response')
        drain()
        return
      }
    }
  }
  const onData = (data: Buffer) => {
    buffer += data.toString('utf8')
    if (buffer.length > 64 * 1024) failure = new Error('Native SMTP response exceeded its bound')
    drain()
  }
  const onError = () => {
    failure = new Error(`Native SMTP TLS session failed during ${phase}`)
    drain()
  }
  const onClose = () => {
    failure ??= new Error(`Native SMTP session closed during ${phase}`)
    drain()
  }
  const onTimeout = () => {
    failure = new Error(`Native SMTP response timed out during ${phase}`)
    drain()
    socket.destroy()
  }
  function listen(stream: Socket) {
    stream.setTimeout(15_000)
    stream.on('data', onData).on('error', onError).on('close', onClose).on('timeout', onTimeout)
  }
  listen(socket)
  const response = () =>
    new Promise<number>((resolve, reject) => {
      waiter = { resolve, reject }
      drain()
    })
  const command = (line: string) => {
    phase = `${user ? 'submission' : 'inbound'} ${line.includes('\r\n') ? 'message content' : line.split(' ', 1)[0]}`
    socket.write(`${line}\r\n`)
    return response()
  }
  try {
    expect(await response()).toBe(220)
    expect(await command('EHLO mail.example.com')).toBe(250)
    if (!user) {
      expect(await command('STARTTLS')).toBe(220)
      const plain = socket
      plain
        .off('data', onData)
        .off('error', onError)
        .off('close', onClose)
        .off('timeout', onTimeout)
      socket = connectTls({ socket: plain, ...tlsOptions })
      listen(socket)
      expect(await command('EHLO mail.example.com')).toBe(250)
    }
    if (user) {
      const auth = Buffer.from(`\0${user.email}\0${privateFile(user.passwordFile)}`).toString(
        'base64',
      )
      const code = await command(`AUTH PLAIN ${auth}`)
      if (code !== 235) throw new Error('Native SMTP account authentication failed')
    }
    expect(await command(`MAIL FROM:<${user?.email ?? context.users[0].email}>`)).toBe(250)
    const result: number[] = []
    for (const recipient of recipients) result.push(await command(`RCPT TO:<${recipient}>`))
    if (subject) {
      expect(result.every((code) => code === 250)).toBe(true)
      expect(await command('DATA')).toBe(354)
      expect(
        await command(
          [
            `From: <${user!.email}>`,
            `To: ${recipients.join(', ')}`,
            `Subject: ${subject}`,
            `Message-ID: <${randomUUID()}@example.com>`,
            'MIME-Version: 1.0',
            'Content-Type: text/plain; charset=utf-8',
            '',
            'Native SMTP list admission.',
            '.',
          ].join('\r\n'),
        ),
      ).toBe(250)
    }
    expect(await command('RSET')).toBe(250)
    await command('QUIT')
    return result
  } finally {
    socket.destroy()
  }
}

async function submitToList(user: NativeUser, recipient: string, subject: string) {
  const identities = await nativeJmap(user, 'Identity/get', { ids: null })
  const identity = (identities.list as { id: string; email: string }[]).find(
    (row) => row.email === user.email,
  )
  expect(identity).toBeTruthy()
  const created = await nativeJmap(user, 'Email/set', {
    create: {
      message: {
        mailboxIds: { [user.mailboxIds.inbox]: true },
        keywords: { $draft: true },
        from: [{ email: user.email }],
        to: [{ email: recipient }],
        subject,
        textBody: [{ partId: 'body', type: 'text/plain' }],
        bodyValues: { body: { value: 'Native list admission acceptance.' } },
      },
    },
  })
  const id = (created.created as Record<string, { id: string }>)?.message?.id
  expect(id).toBeTruthy()
  try {
    const submitted = await nativeJmap(user, 'EmailSubmission/set', {
      create: {
        message: {
          emailId: id,
          identityId: identity!.id,
          envelope: { mailFrom: { email: user.email }, rcptTo: [{ email: recipient }] },
        },
      },
    })
    const submissionId = (submitted.created as Record<string, { id: string }>)?.message?.id
    expect(submissionId).toBeTruthy()
    const readback = await nativeJmap(user, 'EmailSubmission/get', {
      ids: [submissionId],
      properties: ['id', 'undoStatus', 'deliveryStatus'],
    })
    return (
      readback.list as {
        undoStatus: string
        deliveryStatus: Record<string, { delivered: string; smtpReply: string }>
      }[]
    )[0]
  } finally {
    await nativeJmap(user, 'Email/set', { destroy: [id] })
  }
}

test('sender admission applies from the editor to authenticated SMTP and native webmail', async ({
  page,
}, info) => {
  await adminLogin(page, 'en')
  const profile = await (await page.request.get('/api/v1/auth/me')).json()
  const headers = {
    'X-CSRF-Token': profile.csrf_token as string,
    Origin: nativeContext().origins.admin,
  }
  const [allowed, denied] = nativeContext().users
  const domain = allowed.email.split('@')[1]
  const marker = `admission-${randomUUID().slice(0, 8)}`
  const email = `${marker}@${domain}`
  const alias = `${marker}-alias@${domain}`
  const parentEmail = `${marker}-parent@${domain}`
  const lists: ListDetail[] = []
  let failure: unknown
  try {
    const created = await page.request.post('/api/v1/lists', {
      headers,
      data: { email, members: [denied.email], aliases: [alias] },
    })
    expect(created.status()).toBe(201)
    const list = (await created.json()) as ListDetail
    lists.push(list)
    const createdParent = await page.request.post('/api/v1/lists', {
      headers,
      data: { email: parentEmail, members: [] },
    })
    expect(createdParent.status()).toBe(201)
    const parent = (await createdParent.json()) as ListDetail
    lists.push(parent)
    await page.goto(`/lists/${list.id}`)
    const section = page.getByRole('region', { name: 'Who can send to this list' })
    await section.getByRole('combobox', { name: 'Senders' }).click()
    await page.getByRole('option', { name: 'Allowed accounts', exact: true }).click()
    await section.getByLabel('Allow', { exact: true }).fill(`*@${domain}`)
    await section.getByLabel('Deny', { exact: true }).fill(denied.email)
    await section.getByRole('button', { name: 'Save and apply', exact: true }).click()
    await adminMutation(page, `/api/v1/lists/${list.id}/admission`, 'PUT', () =>
      page
        .getByRole('alertdialog')
        .getByRole('button', { name: 'Save and apply', exact: true })
        .click(),
    )
    await expect(
      section.getByRole('button', { name: 'Save and apply', exact: true }),
    ).toBeDisabled()
    const current = await adminRead<ListAdmissionView>(page, `/api/v1/lists/${list.id}/admission`)
    expect(current.policy).toEqual({
      mode: 'authenticated',
      allow: [`*@${domain}`],
      deny: [denied.email],
    })
    expect(current.configured).toBe(true)
    const extraAlias = `${marker}-extra@${domain}`
    await page.locator('#list-alias').fill(extraAlias)
    await adminMutation(page, `/api/v1/lists/${list.id}`, 'PATCH', () =>
      page.getByRole('button', { name: 'Add address', exact: true }).click(),
    )
    const changedParent = await page.request.patch(`/api/v1/lists/${parent.id}`, {
      headers,
      data: { add_members: [extraAlias] },
    })
    expect(changedParent.status()).toBe(200)
    const stale = await page.request.put(`/api/v1/lists/${list.id}/admission`, {
      headers,
      data: { policy: current.policy, revision: current.revision, confirm: true },
    })
    expect(stale.status()).toBe(409)
    expect((await stale.json()).code).toBe('lists.admission_stale')
    // Fresh sessions prove activation without restarting the native server.
    // Cover recipients in one session per identity, rather than exhausting the native connection throttle.
    const addresses = [
      email,
      alias,
      email.replace('@', '+tag@'),
      parentEmail,
      extraAlias,
      extraAlias.replace('@', '+tag@'),
    ]
    expect(await recipientProbe(allowed, addresses, `${marker}-smtp`)).toEqual([
      250, 250, 250, 250, 250, 250,
    ])
    expect(await recipientProbe(denied, [...addresses, allowed.email])).toEqual([
      550, 550, 550, 550, 550, 550, 250,
    ])
    expect(await recipientProbe(null, [email])).toEqual([550])
    const rejected = await submitToList(denied, parentEmail, `${marker}-denied`)
    expect(rejected.undoStatus).toBe('final')
    expect(rejected.deliveryStatus[parentEmail].delivered).toBe('no')
    expect(rejected.deliveryStatus[parentEmail].smtpReply).toMatch(/^550 /)
    const submitted = await submitToList(allowed, alias, `${marker}-allowed`)
    expect(submitted.deliveryStatus[alias].smtpReply).toMatch(/^250 /)
    for (const suffix of ['smtp', 'allowed']) {
      await expect
        .poll(async () => {
          const delivered = await nativeJmap(denied, 'Email/query', {
            filter: { subject: `${marker}-${suffix}` },
          })
          return (delivered.ids as string[]).length
        })
        .toBe(1)
    }
    const absent = await nativeJmap(denied, 'Email/query', {
      filter: { subject: `${marker}-denied` },
    })
    expect(absent.ids).toEqual([])
    await page.reload()
    await expect(section.getByLabel('Deny', { exact: true })).toHaveValue(denied.email)
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
    ).toBe(true)
    await section.screenshot({ path: info.outputPath('list-admission.png') })
    const fresh = await adminRead<ListAdmissionView>(page, `/api/v1/lists/${list.id}/admission`)
    const denyAll = await page.request.put(`/api/v1/lists/${list.id}/admission`, {
      headers,
      data: {
        policy: { mode: 'authenticated', allow: [], deny: [] },
        revision: fresh.revision,
        confirm: true,
      },
    })
    expect(denyAll.status()).toBe(200)
    expect(await recipientProbe(allowed, [email, parentEmail])).toEqual([550, 550])
  } catch (error) {
    failure = error
  }
  try {
    if (lists[0]) {
      const view = await adminRead<ListAdmissionView>(
        page,
        '/api/v1/lists/' + lists[0].id + '/admission',
      )
      if (view.policy.mode !== 'open') {
        const reset = await page.request.put('/api/v1/lists/' + lists[0].id + '/admission', {
          headers,
          data: {
            policy: { mode: 'open', allow: [], deny: [] },
            revision: view.revision,
            confirm: true,
          },
        })
        expect(reset.status()).toBe(200)
      }
    }
    for (const list of lists.reverse()) {
      const removed = await page.request.delete(
        '/api/v1/lists/' + list.id + '?confirm=' + encodeURIComponent(list.email),
        { headers },
      )
      expect(removed.status()).toBe(204)
    }
  } catch (error) {
    failure ??= error
    // Preserve the behavioral failure rather than replacing it with a teardown assertion.
    await info.attach('incomplete-list-cleanup', {
      body: JSON.stringify(lists.map(({ id, email }) => ({ id, email }))),
      contentType: 'application/json',
    })
  }
  if (failure) throw failure
})

test('admission requires every write capability and directory permission for reads', async ({
  page,
}) => {
  await adminLogin(page, 'en')
  const origin = nativeContext().origins.admin
  const profile = await (await page.request.get('/api/v1/auth/me')).json()
  const headers = { Origin: origin, 'X-CSRF-Token': profile.csrf_token as string }
  const email = `admission-permissions-${randomUUID().slice(0, 8)}@${nativeContext().users[0].email.split('@')[1]}`
  const created = await page.request.post('/api/v1/lists', {
    headers,
    data: { email, members: [] },
  })
  expect(created.status()).toBe(201)
  const list = (await created.json()) as ListDetail
  const path = `/api/v1/lists/${list.id}/admission`
  const initial = await adminRead<ListAdmissionView>(page, path)
  const tokenIds: number[] = []
  try {
    await adminCredentialStep(page, async () => {
      for (const capabilities of [
        ['view-directory'],
        ['view-directory', 'manage-directory', 'manage-server'],
        ['view-directory', 'manage-directory', 'run-server-actions'],
        ['view-directory', 'manage-server', 'run-server-actions'],
        ['manage-directory'],
      ]) {
        const minted = await page.request.post('/api/v1/tokens', {
          headers,
          data: {
            name: 'List admission permission check',
            capabilities,
            expires_at: new Date(Date.now() + 3_600_000).toISOString(),
          },
        })
        expect(minted.status()).toBe(201)
        const credential = await minted.json()
        tokenIds.push(credential.item.id)
        const bearer = { Authorization: `Bearer ${credential.secret}`, Origin: origin, Cookie: '' }
        const read = await page.request.get(path, { headers: bearer })
        expect(read.status()).toBe(capabilities.includes('view-directory') ? 200 : 403)
        const deniedWrite = await page.request.put(path, {
          headers: bearer,
          data: {
            policy: { mode: 'authenticated', allow: [], deny: [] },
            revision: initial.revision,
            confirm: true,
          },
        })
        expect(deniedWrite.status()).toBe(403)
      }
    })
    const noConfirmation = await page.request.put(path, {
      headers,
      data: {
        policy: { mode: 'authenticated', allow: [], deny: [] },
        revision: initial.revision,
        confirm: false,
      },
    })
    expect(noConfirmation.status()).toBe(400)
    expect(await adminRead<ListAdmissionView>(page, path)).toEqual(initial)
  } finally {
    for (const id of tokenIds) {
      const revoked = await page.request.post(`/api/v1/tokens/${id}/revoke`, { headers })
      expect(revoked.status()).toBe(200)
    }
    const removed = await page.request.delete(
      `/api/v1/lists/${list.id}?confirm=${encodeURIComponent(email)}`,
      { headers },
    )
    expect(removed.status()).toBe(204)
  }
})

test('unsupported list restrictions reject REST and MCP writes without partial native changes', async ({
  page,
}) => {
  await adminLogin(page, 'en')
  const origin = nativeContext().origins.admin
  const profile = await (await page.request.get('/api/v1/auth/me')).json()
  const headers = { 'X-CSRF-Token': profile.csrf_token as string, Origin: origin }
  const prefix = `list-boundary-${randomUUID().slice(0, 8)}`
  const domain = nativeContext().users[0].email.split('@')[1]
  const email = `${prefix}@${domain}`
  let listId = ''
  let tokenId = 0
  try {
    const created = await page.request.post('/api/v1/lists', {
      headers,
      data: {
        email,
        members: [nativeContext().users[0].email],
        aliases: [`alias-${email}`],
        description: 'Original description',
      },
    })
    expect(created.status()).toBe(201)
    const original = await created.json()
    listId = original.id

    await adminCredentialStep(page, async () => {
      const minted = await page.request.post('/api/v1/tokens', {
        headers,
        data: {
          name: prefix,
          capabilities: ['manage-directory'],
          expires_at: new Date(Date.now() + 3_600_000).toISOString(),
        },
      })
      expect(minted.status()).toBe(201)
      const credential = await minted.json()
      tokenId = credential.item.id
      const mcpHeaders = {
        Authorization: `Bearer ${credential.secret}`,
        Origin: origin,
        Accept: 'application/json, text/event-stream',
        'MCP-Protocol-Version': '2025-11-25',
      }

      for (const field of ['senderAcl', 'sender_policy', 'members_typo']) {
        const restriction = { [field]: { deny: [`*shop*@${domain}`] } }
        const createBody = { email: `rejected-${email}`, members: [], ...restriction }
        const updateBody = {
          description: 'Must not apply',
          add_members: [],
          aliases: [],
          ...restriction,
        }

        for (const [method, path, body] of [
          ['POST', '/api/v1/lists', createBody],
          ['PATCH', `/api/v1/lists/${listId}`, updateBody],
        ] as const) {
          const response = await page.request.fetch(path, { method, headers, data: body })
          expect(response.status()).toBe(400)
          expect((await response.json()).code).toBe('lists.invalid_request')
        }

        for (const [name, body, path] of [
          ['lists_create', createBody, undefined],
          ['lists_update', updateBody, { id: listId }],
        ] as const) {
          const response = await page.request.post('/api/v1/mcp', {
            headers: mcpHeaders,
            data: {
              jsonrpc: '2.0',
              id: `${field}-${name}`,
              method: 'tools/call',
              params: { name, arguments: { body, ...(path ? { path } : {}) } },
            },
          })
          expect(response.status()).toBe(200)
          const rpc = await response.json()
          expect(rpc.result.isError).toBe(true)
          expect(rpc.result.structuredContent.status).toBe(400)
          expect(rpc.result.structuredContent.body.code).toBe('lists.invalid_request')
        }

        const current = await page.request.get(`/api/v1/lists/${listId}`)
        expect(current.status()).toBe(200)
        expect(await current.json()).toEqual(original)
        const rejected = await page.request.get(`/api/v1/lists?q=rejected-${prefix}`)
        expect(rejected.status()).toBe(200)
        expect((await rejected.json()).items).toEqual([])
      }
    })
  } finally {
    if (tokenId) {
      const revoked = await page.request.post(`/api/v1/tokens/${tokenId}/revoke`, { headers })
      expect(revoked.status()).toBe(200)
    }
    if (listId) {
      const deleted = await page.request.delete(
        `/api/v1/lists/${listId}?confirm=${encodeURIComponent(email)}`,
        { headers },
      )
      expect(deleted.status()).toBe(204)
    }
  }
})

test('concurrent member additions never silently drop another request', async ({ page }) => {
  await adminLogin(page, 'en')
  const origin = nativeContext().origins.admin
  const profile = await (await page.request.get('/api/v1/auth/me')).json()
  const headers = { 'X-CSRF-Token': profile.csrf_token as string, Origin: origin }
  const prefix = `list-delta-${randomUUID().slice(0, 8)}`
  const domain = nativeContext().users[0].email.split('@')[1]
  const email = `${prefix}@${domain}`
  const first = `first-${prefix}@${domain}`
  const second = `second-${prefix}@${domain}`
  let listId = ''
  try {
    const created = await page.request.post('/api/v1/lists', {
      headers,
      data: { email, members: [], description: 'Membership delta' },
    })
    expect(created.status()).toBe(201)
    listId = (await created.json()).id

    // The full-set replacement contract is gone: membership changes are deltas.
    const fullSet = await page.request.patch(`/api/v1/lists/${listId}`, {
      headers,
      data: { members: [first] },
    })
    expect(fullSet.status()).toBe(400)
    expect((await fullSet.json()).code).toBe('lists.invalid_request')

    const add = (address: string) =>
      page.request.patch(`/api/v1/lists/${listId}`, {
        headers,
        data: { add_members: [address] },
      })
    const [left, right] = await Promise.all([add(first), add(second)])
    // An intersecting write either succeeds or fails explicitly and is retried;
    // it must never return success while dropping the other addition.
    for (const [address, response] of [
      [first, left],
      [second, right],
    ] as const) {
      if (response.status() !== 200) {
        const retried = await add(address)
        expect(retried.status()).toBe(200)
      }
    }

    const detail = await (await page.request.get(`/api/v1/lists/${listId}`)).json()
    const members = (detail.members as { address: string }[]).map((member) => member.address)
    expect(members).toContain(first)
    expect(members).toContain(second)
  } finally {
    if (listId) {
      const deleted = await page.request.delete(
        `/api/v1/lists/${listId}?confirm=${encodeURIComponent(email)}`,
        { headers },
      )
      expect(deleted.status()).toBe(204)
    }
  }
})
