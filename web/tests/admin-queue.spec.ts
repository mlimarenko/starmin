import { randomUUID } from 'node:crypto'
import type { PageQueuedSummary, QueuedDetail } from '../src/api/generated/types.gen'
import { adminLogin, adminMutation, adminRead, adminText, test, expect } from './admin-context'
import { nativeContext } from './native-context'
import { nativeJmap } from './native-tls'

for (const language of ['en', 'ru'] as const) {
  test(`official queue omits recipient cancellation, deletes whole messages and retries to isolated sink ${language}`, async ({
    page,
  }) => {
    await adminLogin(page, language)
    const csrf = (await (await page.request.get('/api/v1/auth/me')).json()).csrf_token as string
    const mutationHeaders = { 'X-CSRF-Token': csrf, Origin: nativeContext().origins.admin }
    const user = nativeContext().users[0]
    const marker = `queue-${randomUUID()}`
    const recipients = [`${marker}-one@example.org`, `${marker}-two@example.org`]
    const identities = await nativeJmap(user, 'Identity/get', { ids: null })
    const identity = (identities.list as { id: string; email: string }[]).find(
      (item) => item.email === user.email,
    )
    expect(identity).toBeTruthy()
    const emails: string[] = []
    const queue = () => adminRead<PageQueuedSummary>(page, `/api/v1/queue?q=${marker}`)
    async function held(subject: string) {
      const result = await nativeJmap(user, 'Email/set', {
        create: {
          message: {
            mailboxIds: { [user.mailboxIds.inbox]: true },
            keywords: { $draft: true },
            from: [{ email: user.email }],
            to: recipients.map((email) => ({ email })),
            subject,
            textBody: [{ partId: 'body', type: 'text/plain' }],
            bodyValues: {
              body: {
                value: 'Public isolated queue acceptance.',
                isTruncated: false,
                isEncodingProblem: false,
              },
            },
          },
        },
      })
      const id = (result.created as Record<string, { id: string }> | undefined)?.message.id
      expect(id).toBeTruthy()
      emails.push(id!)
      const submitted = await nativeJmap(user, 'EmailSubmission/set', {
        create: {
          held: {
            emailId: id,
            identityId: identity!.id,
            envelope: {
              mailFrom: {
                email: user.email,
                parameters: {
                  HOLDUNTIL: new Date(Date.now() + 3_600_000)
                    .toISOString()
                    .replace(/\.\d{3}Z$/, 'Z'),
                },
              },
              rcptTo: recipients.map((email) => ({ email })),
            },
          },
        },
      })
      expect(Object.keys((submitted.created ?? {}) as Record<string, unknown>)).toEqual(['held'])
      await expect.poll(async () => (await queue()).total, { timeout: 15_000 }).toBe(1)
      const item = (await queue()).items[0]
      expect(item.recipients).toEqual(recipients)
      expect(item.status).toBe('scheduled')
      return item.id
    }
    async function open(id: string) {
      await page.goto(`/queue?q=${marker}`)
      const row = page
        .getByRole('row')
        .filter({ has: page.getByRole('button', { name: user.email, exact: true }) })
      await row.getByRole('button', { name: user.email, exact: true }).click()
      const sheet = page.getByRole('dialog')
      await expect(sheet.getByText(recipients[0], { exact: true })).toBeVisible()
      expect((await adminRead<QueuedDetail>(page, `/api/v1/queue/${id}`)).sender).toBe(user.email)
      return sheet
    }
    try {
      const first = await held(`${marker} delete`)
      const sheet = await open(first)
      const before = await adminRead<QueuedDetail>(page, `/api/v1/queue/${first}`)
      await expect(
        sheet.getByRole('button', { name: /cancel recipient|отменить получателя/i }),
      ).toHaveCount(0)
      const refused = await page.request.post(`/api/v1/queue/${first}/recipients/cancel`, {
        headers: mutationHeaders,
        data: { address: recipients[1] },
      })
      expect(refused.status()).toBe(404)
      expect((await refused.json()).code).toBe('not_found')
      expect(
        (await adminRead<QueuedDetail>(page, `/api/v1/queue/${first}`)).recipients_detail,
      ).toEqual(before.recipients_detail)
      await page.screenshot({
        path: `${process.env.STARMIN_NATIVE_EVIDENCE_DIR}/admin-queue-${language}-${test.info().project.name}.png`,
      })
      await sheet
        .getByRole('button', { name: adminText(language, 'queue.delete'), exact: true })
        .click()
      await adminMutation(
        page,
        `/api/v1/queue/${first}`,
        'DELETE',
        () =>
          page
            .getByRole('alertdialog')
            .getByRole('button', { name: adminText(language, 'common.delete'), exact: true })
            .click(),
        204,
      )
      expect((await page.request.get(`/api/v1/queue/${first}`)).status()).toBe(404)
      const second = await held(`${marker} retry`)
      const retrySheet = await open(second)
      await adminMutation(page, `/api/v1/queue/${second}/retry`, 'POST', () =>
        retrySheet
          .getByRole('button', { name: adminText(language, 'queue.retry'), exact: true })
          .click(),
      )
      await expect
        .poll(
          async () => {
            const response = await fetch(`${nativeContext().origins.sink}/api/v1/messages`, {
              signal: AbortSignal.timeout(15_000),
            })
            expect(response.ok).toBe(true)
            const data: { messages: { Subject: string }[] } = await response.json()
            return data.messages.some((message) => message.Subject === `${marker} retry`)
          },
          { timeout: 30_000 },
        )
        .toBe(true)
      await expect.poll(async () => (await queue()).total, { timeout: 15_000 }).toBe(0)
    } finally {
      for (const item of (await queue()).items) {
        expect(
          (
            await page.request.delete(`/api/v1/queue/${item.id}`, {
              headers: mutationHeaders,
            })
          ).status(),
        ).toBe(204)
      }
      if (emails.length) {
        const destroyed = await nativeJmap(user, 'Email/set', { destroy: emails })
        expect(destroyed.destroyed).toEqual(emails)
      }
    }
  })
}
