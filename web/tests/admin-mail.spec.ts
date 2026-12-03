import type { Download } from '@playwright/test'
import type { PageAuditEntry } from '../src/api/generated/types.gen'
import { adminLogin, adminRead, adminText, test, expect } from './admin-context'
import { nativeContext } from './native-context'
import { nativeJmap } from './native-tls'

async function downloadedText(download: Download) {
  expect(await download.failure()).toBeNull()
  const stream = await download.createReadStream()
  if (!stream) throw new Error('Native mail download has no stream')
  const chunks: Buffer[] = []
  let bytes = 0
  for await (const chunk of stream) {
    bytes += chunk.length
    if (bytes > 1024 * 1024) throw new Error('Fixture download exceeds its bound')
    chunks.push(Buffer.from(chunk))
  }
  return Buffer.concat(chunks).toString('utf8')
}

for (const language of ['en', 'ru'] as const) {
  test(`admin mail folders, read, MIME and attachment downloads preserve flags and are audited ${language}`, async ({
    page,
  }) => {
    await adminLogin(page, language)
    const user = nativeContext().users[0]
    const flags = async () => {
      const result = await nativeJmap(user, 'Email/get', {
        ids: [user.messageId],
        properties: ['id', 'keywords', 'mailboxIds'],
      })
      const list = result.list as {
        id: string
        keywords: Record<string, boolean>
        mailboxIds: Record<string, boolean>
      }[]
      expect(list).toHaveLength(1)
      return list[0]
    }
    const baseline = await flags()
    const setFlags = async (
      keywords: Record<string, boolean>,
      mailboxIds: Record<string, boolean>,
    ) => {
      const result = await nativeJmap(user, 'Email/set', {
        update: { [user.messageId]: { keywords, mailboxIds } },
      })
      expect(Object.hasOwn(result.updated as Record<string, unknown>, user.messageId)).toBe(true)
    }
    const auditPath = `/api/v1/audit?q=${encodeURIComponent(user.email)}&per_page=200`
    const previousAudit = new Set(
      (await adminRead<PageAuditEntry>(page, auditPath)).items.map((entry) => entry.id),
    )
    try {
      await setFlags(
        { $flagged: true, 'acceptance-tag': true },
        { [user.mailboxIds.inbox]: true, [user.mailboxIds.sent]: true },
      )
      const before = await flags()
      // Stock derives this attachment keyword from MIME, not the submitted flags.
      expect(before.keywords).toEqual({
        $flagged: true,
        $hasattachment: true,
        'acceptance-tag': true,
      })
      expect(Object.keys(before.mailboxIds)).toHaveLength(2)
      expect(before.keywords.$seen).not.toBe(true)
      await page.goto(`/mailboxes/${user.accountId}`)
      await page
        .getByRole('tab', { name: adminText(language, 'mailbox.mail'), exact: true })
        .click()
      const message = page.getByRole('button').filter({ hasText: 'Fixture inbound message' })
      await expect(message).toBeVisible()
      await expect(message).toContainText('Public isolated inbound fixture message.')
      await message.click()
      await expect(
        page.getByRole('heading', { name: 'Fixture inbound message', exact: true }),
      ).toBeVisible()
      await expect(page.locator('article pre')).toContainText(
        'Public isolated inbound fixture message.',
      )
      const raw = page.waitForEvent('download')
      await page.getByRole('link', { name: adminText(language, 'mail.raw'), exact: true }).click()
      const mime = await downloadedText(await raw)
      expect(mime).toContain('Subject: Fixture inbound message')
      expect(mime).toContain('Public isolated inbound fixture message.')
      expect(mime).toContain('filename="fixture-note.txt"')
      const attachment = page.waitForEvent('download')
      await page.getByRole('link', { name: /fixture-note\.txt/ }).click()
      expect(await downloadedText(await attachment)).toContain(
        'Public isolated attachment fixture.',
      )
      expect(await flags()).toEqual(before)
      const audit = await adminRead<PageAuditEntry>(page, auditPath)
      for (const action of ['mail.folders', 'mail.list', 'mail.read', 'mail.download']) {
        expect(
          audit.items.some(
            (entry) =>
              !previousAudit.has(entry.id) && entry.action === action && entry.outcome === 'ok',
          ),
        ).toBe(true)
      }
      expect(
        audit.items.filter(
          (entry) =>
            !previousAudit.has(entry.id) &&
            entry.action === 'mail.download' &&
            entry.outcome === 'ok',
        ),
      ).toHaveLength(2)
      await page.screenshot({
        path: `${process.env.STARMIN_NATIVE_EVIDENCE_DIR}/admin-mail-${language}-${test.info().project.name}.png`,
      })
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
        page.viewportSize()!.width,
      )
    } finally {
      await setFlags(baseline.keywords, baseline.mailboxIds)
      expect(await flags()).toEqual(baseline)
    }
  })
}
