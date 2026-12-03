// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Compose } from './compose'
import type { Compose as ComposeMessage } from './mail-api'
import { ApiError } from '@/api/client'

const api = vi.hoisted(() => ({
  save: vi.fn(),
  send: vi.fn(),
  operation: vi.fn(),
  upload: vi.fn(),
}))
vi.mock('./mail-api', () => ({
  listIdentities: async () => [{ id: 'identity', email: 'me@example.org', name: 'Me' }],
  saveDraft: api.save,
  sendMessage: api.send,
  getOperation: api.operation,
  uploadAttachment: api.upload,
}))
vi.mock('@/i18n/provider', () => ({
  useI18n: () => ({ t: (key: string) => key, formatError: () => 'translated error' }),
}))

let root: Root
let client: QueryClient
let container: HTMLDivElement
const initial = {
  identity_id: 'identity',
  to: [{ email: 'to@example.org', name: null }],
  cc: [],
  bcc: [{ email: 'private@example.org', name: null }],
  subject: 'Subject',
  text: 'Body',
  html: null,
  attachments: [],
  reply_to_message: null,
}
const onClose = vi.fn()
const onSaved = vi.fn()
function button(label: string) {
  return [...document.querySelectorAll('button')].find((item) => item.textContent === label)!
}
function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((yes, no) => {
    resolve = yes
    reject = no
  })
  return { promise, resolve, reject }
}
async function settle(ms = 1) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })
}
async function change(id: string, value: string) {
  const input = document.getElementById(id) as HTMLInputElement | HTMLTextAreaElement
  await act(async () => {
    const prototype =
      input instanceof HTMLTextAreaElement
        ? HTMLTextAreaElement.prototype
        : HTMLInputElement.prototype
    Object.getOwnPropertyDescriptor(prototype, 'value')!.set!.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}
async function render(draftId?: string) {
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <Compose initial={initial} draftId={draftId} onClose={onClose} onSaved={onSaved} />
      </QueryClientProvider>,
    ),
  )
  await settle()
}
async function renderMessage(message: ComposeMessage, draftId?: string) {
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <Compose initial={message} draftId={draftId} onClose={onClose} onSaved={onSaved} />
      </QueryClientProvider>,
    ),
  )
  await settle()
}

beforeEach(() => {
  vi.resetAllMocks()
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  api.save.mockImplementation(async ({ compose }: { compose: ComposeMessage }) => ({
    id: 'draft',
    attachments: compose.attachments ?? [],
  }))
  api.send.mockRejectedValue(new Error('response lost'))
  api.operation.mockResolvedValue({ operation_id: 'operation', status: 'pending', filed: false })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } })
})
afterEach(async () => {
  await act(async () => root.unmount())
  client.clear()
  container.remove()
  vi.clearAllMocks()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('native personal composer', () => {
  it('permits only an explicit corrected send after inspecting a created submission rejected before queueing', async () => {
    api.send.mockRejectedValueOnce(
      new ApiError(409, 'stalwart.rejected', 'Submission was rejected before queueing'),
    )
    api.operation.mockImplementationOnce(async (operation_id: string) => ({
      operation_id,
      status: 'rejected',
      filed: false,
      email_id: 'unsent-email',
      submission_id: 'rejected-submission',
    }))
    await render('native-draft')
    await act(async () => button('personalMail.send').click())
    await settle(5000)
    expect(api.send).toHaveBeenCalledTimes(1)
    expect(onClose).not.toHaveBeenCalled()
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(false)
    await change('compose-to', 'corrected@example.org')
    await settle(1201)
    expect(api.send).toHaveBeenCalledTimes(1)
    api.send.mockResolvedValueOnce({ operation_id: 'corrected', status: 'sent', filed: true })
    await act(async () => button('personalMail.send').click())
    expect(api.send).toHaveBeenCalledTimes(2)
    expect(api.send.mock.calls[1][0].operation_id).not.toBe(api.send.mock.calls[0][0].operation_id)
    expect(onClose).toHaveBeenCalledTimes(1)
  })
  it.each(['discard', 'unmount', 'discard-before-unmount'])(
    'cancels a pending manual flush on %s before saving discarded edits',
    async (boundary) => {
      const pending = deferred<{ id: string; attachments: [] }>()
      api.save.mockReturnValueOnce(pending.promise)
      await render('old-draft')
      await change('compose-subject', 'First')
      await settle(1201)
      await change('compose-subject', 'Discard this edit')
      await act(async () => button('personalMail.saveDraft').click())
      if (boundary !== 'unmount') {
        await act(async () => button('common.close').click())
        await act(async () => button('personalMail.discard').click())
        expect(onClose).toHaveBeenCalledTimes(1)
      }
      if (boundary !== 'discard-before-unmount') await act(async () => root.render(null))
      await act(async () => pending.resolve({ id: 'saved-first', attachments: [] }))
      await settle(5000)
      expect(api.save).toHaveBeenCalledTimes(1)
      expect(api.save.mock.calls[0][0].compose.subject).toBe('First')
      expect(api.send).not.toHaveBeenCalled()
    },
  )
  it.each([false, true])(
    'rebinds attachment occurrences rather than collapsing shared upload blobs (remove first: %s)',
    async (removeFirst) => {
      const first = { blob_id: 'shared-upload', name: 'first.txt', mime: 'text/plain' }
      const second = { ...first, name: 'second.txt' }
      const pending = deferred<{ id: string; attachments: (typeof first)[] }>()
      api.save.mockReturnValueOnce(pending.promise)
      await renderMessage({ ...initial, attachments: [first, second] }, 'old-draft')
      await change('compose-subject', 'First')
      await settle(1201)
      if (removeFirst) await act(async () => button('personalMail.remove').click())
      await act(async () => button('personalMail.saveDraft').click())
      await act(async () =>
        pending.resolve({
          id: 'saved-first',
          attachments: [
            { ...first, blob_id: 'first-part' },
            { ...second, blob_id: 'second-part' },
          ],
        }),
      )
      await change('compose-subject', 'Next')
      await settle(1201)
      expect(api.save.mock.calls[1][0].compose.attachments).toEqual([
        ...(removeFirst ? [] : [{ ...first, blob_id: 'first-part' }]),
        { ...second, blob_id: 'second-part' },
      ])
    },
  )
  it.each(['personalMail.send', 'personalMail.saveAndClose'])(
    'does not resume %s after the caller unmounts a pending flush',
    async (action) => {
      const pending = deferred<{ id: string; attachments: [] }>()
      api.save.mockReturnValueOnce(pending.promise)
      await render('old-draft')
      await change('compose-subject', 'First')
      await settle(1201)
      await change('compose-subject', 'Latest')
      if (action === 'personalMail.saveAndClose')
        await act(async () => button('common.close').click())
      await act(async () => button(action).click())
      await act(async () => root.render(null))
      await act(async () => pending.resolve({ id: 'saved-first', attachments: [] }))
      await settle(5000)
      expect(api.save).toHaveBeenCalledTimes(1)
      expect(api.send).not.toHaveBeenCalled()
      expect(onClose).not.toHaveBeenCalled()
    },
  )
  it('treats incomplete draft metadata as an unknown replacement and never retries or sends it', async () => {
    api.save.mockResolvedValueOnce({ id: 'new-draft', attachments: [] })
    await renderMessage(
      { ...initial, attachments: [{ blob_id: 'part', name: 'file.txt', mime: 'text/plain' }] },
      'old-draft',
    )
    await change('compose-subject', 'Changed')
    await settle(1201)
    expect(button('personalMail.send').disabled).toBe(true)
    expect(button('personalMail.saveDraft').disabled).toBe(true)
    expect((document.getElementById('compose-body') as HTMLTextAreaElement).disabled).toBe(false)
    expect(document.body.textContent).toContain('file.txt')
    await change('compose-body', 'Still editable')
    await settle(5000)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(api.send).not.toHaveBeenCalled()
  })
  it('requires explicit discard during a pending save and starts no further save after closing', async () => {
    const pending = deferred<{ id: string; attachments: [] }>()
    api.save.mockReturnValueOnce(pending.promise)
    await render('old-draft')
    await change('compose-subject', 'First')
    await settle(1201)
    await change('compose-subject', 'Discard this edit')
    await act(async () => button('common.close').click())
    expect(onClose).not.toHaveBeenCalled()
    await act(async () => button('personalMail.discard').click())
    expect(onClose).toHaveBeenCalledTimes(1)
    await act(async () => root.render(null))
    await act(async () => pending.resolve({ id: 'saved-first', attachments: [] }))
    await settle(5000)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(api.save.mock.calls[0][0].compose.subject).toBe('First')
  })
  it('debounces from the last edit rather than save completion', async () => {
    const pending = deferred<{ id: string; attachments: [] }>()
    api.save.mockReturnValueOnce(pending.promise)
    await render()
    await change('compose-subject', 'First')
    await settle(1200)
    await change('compose-subject', 'Latest')
    await settle(1000)
    await act(async () => pending.resolve({ id: 'first-draft', attachments: [] }))
    await settle(199)
    expect(api.save).toHaveBeenCalledTimes(1)
    await settle(1)
    expect(api.save).toHaveBeenCalledTimes(2)
    expect(api.save.mock.calls[1][0].compose.subject).toBe('Latest')
  })
  it('merges canonical part identities without resurrecting removals or losing pending uploads', async () => {
    const old = { blob_id: 'old-part', name: 'old.txt', mime: 'text/plain' }
    const kept = { blob_id: 'source-part', name: 'keep.txt', mime: 'text/plain' }
    const pending = deferred<{ id: string; attachments: (typeof old)[] }>()
    api.save.mockReturnValueOnce(pending.promise)
    api.upload.mockResolvedValueOnce({
      blob_id: 'old-part',
      name: 'new.txt',
      mime: 'text/plain',
    })
    await renderMessage({ ...initial, attachments: [old, kept], forward_of_message: 'source' })
    await change('compose-subject', 'Saving')
    await settle(1201)
    await act(async () => button('personalMail.remove').click())
    const fileInput = document.getElementById('compose-attachment') as HTMLInputElement
    const reader = vi.spyOn(FileReader.prototype, 'readAsDataURL').mockImplementation(function (
      this: FileReader,
    ) {
      Object.defineProperty(this, 'result', { value: 'data:text/plain;base64,bmV3' })
      this.onload?.(new ProgressEvent('load') as ProgressEvent<FileReader>)
    })
    Object.defineProperty(fileInput, 'files', {
      value: [new File(['new'], 'new.txt', { type: 'text/plain' })],
    })
    await act(async () => fileInput.dispatchEvent(new Event('change', { bubbles: true })))
    reader.mockRestore()
    expect(api.upload).toHaveBeenCalledTimes(1)
    await act(async () =>
      pending.resolve({
        id: 'owned-draft',
        attachments: [
          { ...old, blob_id: 'owned-old' },
          { ...kept, blob_id: 'owned-kept' },
        ],
      }),
    )
    expect(document.body.textContent).not.toContain('old.txt')
    expect(document.body.textContent).toContain('new.txt')
    await settle(1201)
    expect(api.save.mock.calls[1][0]).toMatchObject({
      previous_id: 'owned-draft',
      compose: {
        forward_of_message: null,
        attachments: [
          { ...kept, blob_id: 'owned-kept' },
          { blob_id: 'old-part', name: 'new.txt', mime: 'text/plain' },
        ],
      },
    })
  })
  it('keeps plain-conversion metadata when an inline draft save finishes later', async () => {
    const image = {
      blob_id: 'source-image',
      name: 'image.png',
      mime: 'image/png',
      inline: true,
      cid: 'image@example.org',
    }
    const pending = deferred<{ id: string; attachments: (typeof image)[] }>()
    api.save.mockReturnValueOnce(pending.promise)
    await renderMessage({
      ...initial,
      html: '<p>Body</p><img src="cid:image@example.org">',
      attachments: [image],
    })
    await change('compose-subject', 'Pending')
    await settle(1201)
    await act(async () => button('personalMail.convertToPlain').click())
    await act(async () => button('personalMail.convertConfirm').click())
    await act(async () =>
      pending.resolve({ id: 'owned-draft', attachments: [{ ...image, blob_id: 'owned-image' }] }),
    )
    await settle(1201)
    expect(api.save.mock.calls[1][0].compose).toMatchObject({
      html: null,
      attachments: [{ ...image, blob_id: 'owned-image', inline: false }],
    })
  })
  it.each(['personalMail.saveDraft', 'personalMail.send', 'personalMail.saveAndClose'])(
    'flushes the latest edit after pending autosave for %s',
    async (action) => {
      const pending = deferred<{ id: string; attachments: [] }>()
      api.save.mockReturnValueOnce(pending.promise)
      api.send.mockResolvedValueOnce({ status: 'sent', filed: true, operation_id: 'sent' })
      await render('old-draft')
      await change('compose-subject', 'First')
      await settle(1201)
      await change('compose-subject', 'Latest')
      if (action === 'personalMail.saveAndClose') {
        await act(async () => button('common.close').click())
        expect(document.body.textContent).toContain('personalMail.discardTitle')
      }
      await act(async () => {
        button(action).click()
        button(action).click()
      })
      expect(api.save).toHaveBeenCalledTimes(1)
      expect(api.send).not.toHaveBeenCalled()
      expect(onClose).not.toHaveBeenCalled()
      await act(async () => pending.resolve({ id: 'replacement-draft', attachments: [] }))
      expect(api.save).toHaveBeenCalledTimes(2)
      expect(api.save.mock.calls[1][0]).toMatchObject({
        previous_id: 'replacement-draft',
        compose: { subject: 'Latest' },
      })
      if (action === 'personalMail.send') {
        expect(api.send).toHaveBeenCalledTimes(1)
        expect(api.send.mock.calls[0][0]).toMatchObject({
          draft_id: 'draft',
          compose: { subject: 'Latest' },
        })
        expect(onClose).toHaveBeenCalledTimes(1)
      } else if (action === 'personalMail.saveAndClose') expect(onClose).toHaveBeenCalledTimes(1)
      else expect(onClose).not.toHaveBeenCalled()
    },
  )
  it('keeps failed saves editable and unsaved, and does not close after a failed explicit flush', async () => {
    api.save.mockRejectedValueOnce(new ApiError(422, 'mail.invalid_recipient', 'Invalid address'))
    await render('old-draft')
    await change('compose-subject', 'Unsaved')
    await act(async () => button('common.close').click())
    await act(async () => button('personalMail.saveAndClose').click())
    expect(onClose).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain('personalMail.draftSaveFailed')
    await act(async () => button('common.cancel').click())
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(false)
    expect((document.getElementById('compose-subject') as HTMLInputElement).value).toBe('Unsaved')
    await settle(5000)
    expect(api.save).toHaveBeenCalledTimes(1)
    await change('compose-subject', 'Corrected')
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(2)
    expect(document.body.textContent).toContain('personalMail.draftSaved')
  })
  it('keeps loaded Cc and Bcc visible and retains values when recipients are collapsed', async () => {
    await renderMessage({ ...initial, cc: [{ email: 'copy@example.org', name: null }] })
    expect(document.getElementById('compose-cc-row')!.hidden).toBe(false)
    expect(document.getElementById('compose-bcc-row')!.hidden).toBe(false)
    await act(async () => button('mail.cc').click())
    expect(document.getElementById('compose-cc-row')!.hidden).toBe(true)
    expect(button('mail.cc').getAttribute('aria-expanded')).toBe('false')
    await change('compose-subject', 'Changed')
    await settle(1201)
    expect(api.save.mock.calls[0][0].compose).toMatchObject({
      cc: [{ email: 'copy@example.org', name: null }],
      bcc: initial.bcc,
    })
    await act(async () => button('mail.cc').click())
    expect((document.getElementById('compose-cc') as HTMLInputElement).value).toBe(
      'copy@example.org',
    )
  })
  it('keeps typing, focus and caret intact while autosave is pending and saves the latest edit next', async () => {
    let complete!: (value: { id: string; attachments: [] }) => void
    api.save.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          complete = resolve
        }),
    )
    await render('old-draft')
    await change('compose-body', 'First edit')
    const body = document.getElementById('compose-body') as HTMLTextAreaElement
    body.focus()
    body.setSelectionRange(5, 5)
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(body.disabled).toBe(false)
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(false)
    expect(document.activeElement).toBe(body)
    expect(body.selectionStart).toBe(5)
    await change('compose-body', 'First newer edit')
    body.setSelectionRange(11, 11)
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(1)
    await act(async () => complete({ id: 'replacement-draft', attachments: [] }))
    expect(body.value).toBe('First newer edit')
    expect(document.activeElement).toBe(body)
    expect(body.selectionStart).toBe(11)
    expect(document.body.textContent).not.toContain('personalMail.draftSaved')
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(2)
    expect(api.save.mock.calls[1][0]).toMatchObject({
      previous_id: 'replacement-draft',
      compose: { text: 'First newer edit' },
    })
  })
  it('labels an unnamed inline part without putting the label into outgoing metadata', async () => {
    const file = {
      blob_id: 'unnamed-image',
      name: null,
      mime: 'image/png',
      cid: 'pic@example.org',
      inline: true,
    }
    api.save.mockResolvedValue({ id: 'owned-draft', attachments: [file] })
    await renderMessage({
      ...initial,
      html: '<img src="cid:pic@example.org">',
      attachments: [file],
    })
    expect(document.body.textContent).toContain('personalMail.unnamedAttachment')
    await change('compose-subject', 'Forward unnamed image')
    await settle(1201)
    expect(api.save.mock.calls[0][0].compose.attachments).toEqual([file])
  })
  it('adopts canonical saved part ids and drops the transient forward origin before replacement', async () => {
    const file = {
      blob_id: 'source-part',
      name: 'logo.png',
      mime: 'image/png',
      cid: 'pic@example.org',
      inline: true,
    }
    const canonical = { ...file, blob_id: 'draft-part' }
    api.save.mockResolvedValue({ id: 'owned-draft', attachments: [canonical] })
    const html = '<p>Forward</p><img src="cid:pic@example.org">'
    await renderMessage({ ...initial, html, attachments: [file], forward_of_message: 'source' })
    await settle(1201)
    expect(api.save).not.toHaveBeenCalled()
    await change('compose-subject', 'First save')
    await settle(1201)
    expect(api.save.mock.calls[0][0].compose.attachments).toEqual([file])
    await change('compose-subject', 'Replacement')
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(2)
    expect(api.save.mock.calls[1][0]).toMatchObject({
      previous_id: 'owned-draft',
      compose: { attachments: [canonical], forward_of_message: null, html },
    })
  })

  it('requires consent to convert inline images and keeps their content ids as file attachments', async () => {
    const file = {
      blob_id: 'owned-image',
      name: 'logo.png',
      mime: 'image/png',
      cid: 'pic@example.org',
      inline: true,
    }
    await renderMessage({
      ...initial,
      html: '<p>Forward</p><img src="cid:pic@example.org">',
      attachments: [file],
    })
    expect(document.body.textContent).toContain('personalMail.inlineAttachment')
    const convert = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.convertToPlain',
    )!
    await act(async () => convert.click())
    expect(document.body.textContent).toContain('personalMail.convertInlineDescription')
    expect(api.save).not.toHaveBeenCalled()
    const confirm = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.convertConfirm',
    )!
    await act(async () => confirm.click())
    await settle(1201)
    expect(api.save.mock.calls[0][0].compose).toMatchObject({
      html: null,
      text: 'Forward',
      attachments: [{ ...file, inline: false }],
    })
  })

  it('permits explicit correction after inspected native prequeue rejection without automatically sending again', async () => {
    api.send.mockRejectedValueOnce(
      new ApiError(409, 'stalwart.rejected', 'Submission was rejected before queueing'),
    )
    api.operation.mockImplementationOnce(async (operation_id: string) => ({
      operation_id,
      status: 'rejected',
      filed: false,
    }))
    await render('native-draft')
    await act(async () =>
      document
        .querySelector('form')!
        .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle(5000)
    expect(api.send).toHaveBeenCalledTimes(1)
    expect(api.operation).toHaveBeenCalledWith(api.send.mock.calls[0][0].operation_id)
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(false)
    expect(onClose).not.toHaveBeenCalled()
  })

  it('keeps a native server failure pending instead of assuming it preceded queueing', async () => {
    api.send.mockRejectedValueOnce(
      new ApiError(502, 'stalwart.unavailable', 'Native submission outcome is unknown'),
    )
    api.operation.mockImplementationOnce(async (operation_id: string) => ({
      operation_id,
      status: 'pending',
      filed: false,
    }))
    await render('native-draft')
    await act(async () =>
      document
        .querySelector('form')!
        .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle(5000)
    expect(api.send).toHaveBeenCalledTimes(1)
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(true)
    expect(onClose).not.toHaveBeenCalled()
  })
  it('does not unlock on an absent operation after a timeout while preflight may still be running', async () => {
    api.send.mockRejectedValueOnce(new Error('response lost'))
    api.operation.mockRejectedValueOnce(new ApiError(404, 'not_found', 'send operation not found'))
    await render('native-draft')
    await act(async () =>
      document
        .querySelector('form')!
        .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle(5000)
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(true)
    expect(api.send).toHaveBeenCalledTimes(1)
  })
  it('keeps a confirmed send with incomplete filing locked and never dispatches or autosaves it again', async () => {
    const confirmed = {
      operation_id: 'confirmed-operation',
      status: 'sent',
      filed: false,
      email_id: 'submitted-message',
      submission_id: 'native-submission',
    }
    api.send.mockResolvedValueOnce(confirmed)
    api.operation.mockResolvedValue(confirmed)
    await render('native-draft')
    const form = document.querySelector('form')!
    await act(async () =>
      form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle(5000)
    expect(document.body.textContent).toContain('personalMail.filingFailed')
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(true)
    const inspect = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.inspectSend',
    )!
    await act(async () => inspect.click())
    await settle()
    await act(async () =>
      form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle(5000)
    expect(api.operation).toHaveBeenCalledWith('confirmed-operation')
    expect(api.send).toHaveBeenCalledTimes(1)
    expect(api.save).not.toHaveBeenCalled()
    expect(onClose).not.toHaveBeenCalled()
    expect(document.body.textContent).not.toContain('personalMail.sendUnknown')
  })
  it('unlocks only a terminal rejected operation for an explicit corrected send', async () => {
    api.send.mockResolvedValueOnce({
      operation_id: 'rejected-key',
      status: 'rejected',
      filed: false,
    })
    await render('native-draft')
    await act(async () =>
      document
        .querySelector('form')!
        .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle(5000)
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(false)
    expect(api.send).toHaveBeenCalledTimes(1)
    expect(document.body.textContent).toContain('personalMail.notSubmitted')
  })
  it('allows correction after confirmed preflight rejection but never reuses a dispatched operation', async () => {
    api.send.mockRejectedValueOnce(new ApiError(404, 'not_found', 'identity not found'))
    api.operation.mockRejectedValueOnce(new ApiError(404, 'not_found', 'send operation not found'))
    await render('native-draft')
    await act(async () =>
      document
        .querySelector('form')!
        .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle()
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(false)
    await change('compose-subject', 'Corrected')
    api.send.mockResolvedValueOnce({ status: 'sent', filed: true, operation_id: 'new-operation' })
    await act(async () =>
      document
        .querySelector('form')!
        .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle()
    expect(api.send).toHaveBeenCalledTimes(2)
    expect(api.send.mock.calls[1][0].operation_id).not.toBe(api.send.mock.calls[0][0].operation_id)
    expect(onClose).toHaveBeenCalledTimes(1)
  })
  it('autosaves to native drafts and preserves Bcc and recipient separators', async () => {
    await render()
    await change('compose-to', 'one@example.org, ')
    expect((document.getElementById('compose-to') as HTMLInputElement).value).toBe(
      'one@example.org, ',
    )
    await change('compose-to', 'one@example.org, two@example.org')
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(
      api.save.mock.calls[0][0].compose.to.map((address: { email: string }) => address.email),
    ).toEqual(['one@example.org', 'two@example.org'])
    expect(api.save.mock.calls[0][0].compose.bcc[0].email).toBe('private@example.org')
    expect(document.body.textContent).toContain('personalMail.draftSaved')
  })
  it('never automatically retries an ambiguous send, and offers only outcome inspection', async () => {
    await render('native-draft')
    const form = document.querySelector('form')!
    await act(async () =>
      form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
    )
    await settle(5000)
    expect(api.send).toHaveBeenCalledTimes(1)
    expect(api.send.mock.calls[0][0].draft_id).toBe('native-draft')
    const send = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.send',
    )!
    expect(send.disabled).toBe(true)
    const inspect = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.inspectSend',
    )!
    await act(async () => inspect.click())
    await settle(5000)
    expect(api.operation).toHaveBeenCalledWith(api.send.mock.calls[0][0].operation_id)
    expect(api.send).toHaveBeenCalledTimes(1)
    expect(onClose).not.toHaveBeenCalled()
  })
  it('stops autosave after an unknown mutation outcome instead of creating duplicate drafts', async () => {
    api.save.mockRejectedValue(new Error('response lost'))
    await render('old-draft')
    await change('compose-subject', 'Changed')
    await settle(1201)
    await settle(5000)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect((document.getElementById('compose-subject') as HTMLInputElement).disabled).toBe(false)
    await change('compose-subject', 'Keep editing locally')
    await settle(5000)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(document.body.textContent).toContain('personalMail.inspectBeforeRetry')
  })
  it('keeps html null for a plain-text compose and mounts the textarea', async () => {
    await render()
    expect(document.getElementById('compose-body')!.tagName).toBe('TEXTAREA')
    await change('compose-subject', 'Plain change')
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(api.save.mock.calls[0][0].compose.html).toBeNull()
  })
  it('loads a supported rich draft verbatim and keeps its HTML when only the subject changes', async () => {
    const raw = '<p>Loaded <strong>rich</strong></p>'
    await renderMessage({ ...initial, html: raw })
    const surface = document.querySelector('.ProseMirror') as HTMLElement
    expect(surface.getAttribute('contenteditable')).toBe('true')
    expect(surface.textContent).toContain('Loaded rich')
    await settle(1201)
    // Mounting a draft must not dirty or autosave it.
    expect(api.save).not.toHaveBeenCalled()
    await change('compose-subject', 'Changed')
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(api.save.mock.calls[0][0].compose.html).toBe(raw)
  })
  it('preserves an unsupported rich draft byte-for-byte when only the subject is edited', async () => {
    const raw = '<table><tr><td>grid</td></tr></table><img src="https://example.org/x.png">'
    await renderMessage({ ...initial, html: raw })
    expect(document.body.textContent).toContain('personalMail.bodyBlocked')
    expect((document.getElementById('compose-body') as HTMLTextAreaElement).readOnly).toBe(true)
    expect(document.querySelector('.ProseMirror')).toBeNull()
    await change('compose-subject', 'New subject')
    await settle(1201)
    expect(api.save).toHaveBeenCalledTimes(1)
    expect(api.save.mock.calls[0][0].compose.html).toBe(raw)
    expect(api.save.mock.calls[0][0].compose.subject).toBe('New subject')
    expect(api.save.mock.calls[0][0].compose.text).toBe('Body')
  })
  it('requires confirmation before flattening an unsupported rich draft to plain', async () => {
    const raw = '<table><tr><td>grid</td></tr></table>'
    await renderMessage({ ...initial, html: raw })
    const convert = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.convertToPlain',
    )!
    await act(async () => convert.click())
    expect(document.body.textContent).toContain('personalMail.convertTitle')
    const confirm = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.convertConfirm',
    )!
    await act(async () => confirm.click())
    await settle(1201)
    expect(document.getElementById('compose-body')!.tagName).toBe('TEXTAREA')
    expect(api.save).toHaveBeenCalled()
    expect(api.save.mock.calls.at(-1)![0].compose.html).toBeNull()
  })

  it.each(['', 'Stale native alternative'])(
    'converts current HTML rather than the old plain alternative %j',
    async (text) => {
      const html = '<div><p>Fresh Иван <strong>body</strong></p></div>'
      await renderMessage({ ...initial, text, html })
      await settle(1201)
      expect(api.save).not.toHaveBeenCalled()
      const convert = [...document.querySelectorAll('button')].find(
        (button) => button.textContent === 'personalMail.convertToPlain',
      )!
      await act(async () => convert.click())
      expect(api.save).not.toHaveBeenCalled()
      const confirm = [...document.querySelectorAll('button')].find(
        (button) => button.textContent === 'personalMail.convertConfirm',
      )!
      await act(async () => confirm.click())
      expect((document.getElementById('compose-body') as HTMLTextAreaElement).value).toBe(
        'Fresh Иван body',
      )
      await settle(1201)
      expect(api.save).toHaveBeenCalledTimes(1)
      expect(api.save.mock.calls[0][0].compose).toMatchObject({
        text: 'Fresh Иван body',
        html: null,
      })
    },
  )

  it('cancels Enter in every single-line field instead of implicitly submitting the message', async () => {
    await render('native-draft')
    for (const field of ['compose-to', 'compose-cc', 'compose-bcc', 'compose-subject']) {
      const input = document.getElementById(field) as HTMLInputElement
      const event = new KeyboardEvent('keydown', {
        key: 'Enter',
        bubbles: true,
        cancelable: true,
      })
      await act(async () => {
        input.dispatchEvent(event)
      })
      expect(event.defaultPrevented, field).toBe(true)
    }
    await settle(5000)
    expect(api.send).not.toHaveBeenCalled()
    expect(api.save).not.toHaveBeenCalled()
  })

  it('cancels Enter in the rich-editor link address so it cannot implicitly send', async () => {
    await renderMessage({ ...initial, html: '<p>Body</p>' })
    const link = document.getElementById('compose-link') as HTMLInputElement
    expect(link).toBeTruthy()
    const event = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    await act(async () => {
      link.dispatchEvent(event)
    })
    expect(event.defaultPrevented).toBe(true)
    await settle(5000)
    expect(api.send).not.toHaveBeenCalled()
  })

  it('sends when Send is deliberately activated by pointer or keyboard', async () => {
    api.send.mockResolvedValueOnce({ operation_id: 'op', status: 'sent', filed: true })
    await render('native-draft')
    const send = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.send',
    )!
    expect(send.type).toBe('submit')
    const enter = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    await act(async () => {
      send.dispatchEvent(enter)
    })
    expect(enter.defaultPrevented).toBe(false)
    await act(async () => send.click())
    await settle(5000)
    expect(api.send).toHaveBeenCalledTimes(1)
    expect(onClose).toHaveBeenCalledTimes(1)
  })

  it('leaves Enter to the plain-text body so newlines still work', async () => {
    await render()
    const body = document.getElementById('compose-body') as HTMLTextAreaElement
    expect(body.tagName).toBe('TEXTAREA')
    const event = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    await act(async () => {
      body.dispatchEvent(event)
    })
    expect(event.defaultPrevented).toBe(false)
  })

  it('preserves keyboard activation of the attachment picker', async () => {
    await render()
    const input = document.getElementById('compose-attachment') as HTMLInputElement
    expect(input.type).toBe('file')
    const enter = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    await act(async () => input.dispatchEvent(enter))
    expect(enter.defaultPrevented).toBe(false)
    expect(api.send).not.toHaveBeenCalled()
  })

  it('leaves Enter to the rich body and to an in-progress IME composition', async () => {
    await renderMessage({ ...initial, html: '<p>Body</p>' })
    const surface = document.querySelector('.ProseMirror') as HTMLElement
    const rich = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    await act(async () => {
      surface.dispatchEvent(rich)
    })
    // ProseMirror owns the rich Enter and splits the block; the form guard must
    // neither submit the message nor strip the editor's multiline handling.
    expect(api.send).not.toHaveBeenCalled()
    expect(surface.querySelectorAll('p').length).toBe(2)
    const composing = new KeyboardEvent('keydown', {
      key: 'Enter',
      bubbles: true,
      cancelable: true,
      isComposing: true,
    })
    await act(async () => {
      ;(document.getElementById('compose-subject') as HTMLInputElement).dispatchEvent(composing)
    })
    expect(composing.defaultPrevented).toBe(false)
    // WebKit can clear isComposing before the IME commit keydown while retaining 229.
    const webkitCommit = new KeyboardEvent('keydown', {
      key: 'Enter',
      bubbles: true,
      cancelable: true,
      keyCode: 229,
    })
    await act(async () => {
      ;(document.getElementById('compose-subject') as HTMLInputElement).dispatchEvent(webkitCommit)
    })
    expect(webkitCommit.defaultPrevented).toBe(false)
  })
})
