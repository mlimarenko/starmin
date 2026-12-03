// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import type { Editor } from '@tiptap/core'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ComposeBody, RichEditor } from './compose-body'

vi.mock('@/i18n/provider', () => ({
  useI18n: () => ({ t: (key: string) => key, formatError: () => 'translated error' }),
}))

let root: Root
let container: HTMLDivElement

async function settle() {
  await act(async () => {
    await Promise.resolve()
  })
}

async function render(node: React.ReactNode) {
  await act(async () => root.render(node))
  await settle()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

describe('compose body', () => {
  it('keeps the plain textarea and always sends html null', async () => {
    const onChange = vi.fn()
    await render(
      <ComposeBody
        format="plain"
        html={null}
        text="hello"
        disabled={false}
        blocked={false}
        onChange={onChange}
      />,
    )
    const textarea = document.getElementById('compose-body') as HTMLTextAreaElement
    expect(textarea.value).toBe('hello')
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(
        textarea,
        'hello there',
      )
      textarea.dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(onChange).toHaveBeenCalledWith({ html: null, text: 'hello there' })
  })

  it('mounts the rich editor without rewriting or autosaving the loaded draft', async () => {
    const onChange = vi.fn()
    await render(
      <RichEditor
        html="<p>Loaded <strong>rich</strong></p>"
        disabled={false}
        onChange={onChange}
      />,
    )
    const surface = document.querySelector('.ProseMirror') as HTMLElement
    expect(surface).toBeTruthy()
    expect(surface.getAttribute('contenteditable')).toBe('true')
    expect(surface.textContent).toContain('Loaded rich')
    // Mounting normalises nothing and schedules no save.
    expect(onChange).not.toHaveBeenCalled()
  })

  it('derives the HTML and text alternative from a real editor transaction', async () => {
    const onChange = vi.fn()
    let editor: Editor | undefined
    await render(
      <RichEditor
        html="<p>seed</p>"
        disabled={false}
        onChange={onChange}
        editorRef={(instance) => {
          editor = instance
        }}
      />,
    )
    expect(editor).toBeTruthy()
    await act(async () => {
      editor!.commands.setContent('<p>Edited <strong>rich</strong></p>')
    })
    expect(onChange).toHaveBeenCalled()
    const last = onChange.mock.calls.at(-1)![0]
    expect(last.html).toContain('Edited')
    expect(last.html).toContain('<strong>rich</strong>')
    expect(last.text).toContain('Edited rich')
  })

  it('renders an unsupported draft read-only and never raises a change', async () => {
    const onChange = vi.fn()
    await render(
      <ComposeBody
        format="rich"
        html='<table><tr><td>grid</td></tr></table><img src="https://example.org/pixel"><iframe src="https://example.org/frame"></iframe><script>alert(1)</script>'
        text=""
        disabled={false}
        blocked
        onChange={onChange}
      />,
    )
    const surface = document.getElementById('compose-body') as HTMLTextAreaElement
    expect(surface.readOnly).toBe(true)
    expect(surface.value).toBe('grid')
    expect(document.querySelector('.ProseMirror')).toBeNull()
    expect(document.querySelector('img,iframe,script')).toBeNull()
    expect(onChange).not.toHaveBeenCalled()
  })

  it('rejects an unsafe link address instead of inserting it', async () => {
    const onChange = vi.fn()
    await render(<RichEditor html="<p>text</p>" disabled={false} onChange={onChange} />)
    const link = document.getElementById('compose-link') as HTMLInputElement
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
        link,
        'javascript:alert(1)',
      )
      link.dispatchEvent(new Event('input', { bubbles: true }))
    })
    const apply = [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'personalMail.applyLink',
    )!
    await act(async () => apply.click())
    expect(document.body.textContent).toContain('personalMail.linkInvalid')
    expect((document.querySelector('.ProseMirror') as HTMLElement).innerHTML).not.toContain(
      'javascript:',
    )
  })
})
