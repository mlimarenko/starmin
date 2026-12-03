import { useEffect, useRef, useState } from 'react'
import type { Editor } from '@tiptap/core'
import { EditorContent, useEditor } from '@tiptap/react'
import StarterKit from '@tiptap/starter-kit'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { richToPlain, safeLinkHref, type BodyFormat } from './compose-markup'

interface RichEditorProps {
  html: string
  disabled: boolean
  onChange: (next: { html: string; text: string }) => void
  /** Imperative handle used by tests to drive real editor transactions. */
  editorRef?: (editor: Editor) => void
}

export function RichEditor({ html, disabled, onChange, editorRef }: RichEditorProps) {
  const { t } = useI18n()
  // Tiptap echoes an update while mounting the initial document. Seeding the last
  // serialization on create and comparing makes mount a no-op: only a real document
  // change (user edit) raises the text alternative, so the loaded draft is never
  // rewritten or autosaved.
  const lastHtml = useRef<string | null>(null)
  const editor = useEditor(
    {
      editable: !disabled,
      shouldRerenderOnTransaction: true,
      extensions: [
        StarterKit.configure({
          link: {
            openOnClick: false,
            autolink: false,
            linkOnPaste: false,
            protocols: [],
            HTMLAttributes: { rel: 'noopener noreferrer', target: '_blank' },
            isAllowedUri: (url, { defaultValidate }) =>
              /^(https?|mailto):/i.test(url) && Boolean(defaultValidate(url)),
          },
        }),
      ],
      // Initial content is the persisted draft, verbatim: mounting never rewrites it.
      content: html,
      editorProps: {
        attributes: {
          id: 'compose-body',
          role: 'textbox',
          'aria-label': t('personalMail.body'),
          'aria-multiline': 'true',
          'aria-readonly': String(disabled),
        },
      },
      onCreate: ({ editor }) => {
        lastHtml.current = editor.getHTML()
      },
      onUpdate: ({ editor }) => {
        const next = editor.getHTML()
        if (lastHtml.current === null) {
          lastHtml.current = next
          return
        }
        if (next === lastHtml.current) return
        lastHtml.current = next
        onChange({ html: next, text: editor.getText() })
      },
    },
    [],
  )
  const [link, setLink] = useState('')
  const [linkError, setLinkError] = useState(false)

  useEffect(() => {
    editor?.setEditable(!disabled)
  }, [editor, disabled])

  useEffect(() => {
    if (editor) editorRef?.(editor)
  }, [editor, editorRef])

  if (!editor) return null
  const locked = disabled

  function applyLink() {
    if (!safeLinkHref(link)) {
      setLinkError(true)
      return
    }
    editor?.chain().focus().extendMarkRange('link').setLink({ href: link.trim() }).run()
    setLink('')
    setLinkError(false)
  }

  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div
        role="toolbar"
        aria-label={t('personalMail.format')}
        className="flex flex-wrap items-center gap-1"
      >
        {(
          [
            ['bold', t('personalMail.bold')],
            ['italic', t('personalMail.italic')],
            ['bulletList', t('personalMail.bulletList')],
            ['orderedList', t('personalMail.numberedList')],
          ] as const
        ).map(([command, label]) => (
          <Button
            key={command}
            type="button"
            variant={editor.isActive(command) ? 'secondary' : 'ghost'}
            size="sm"
            disabled={locked}
            aria-label={label}
            aria-pressed={editor.isActive(command)}
            onClick={() => {
              const chain = editor.chain().focus()
              if (command === 'bold') chain.toggleBold().run()
              else if (command === 'italic') chain.toggleItalic().run()
              else if (command === 'bulletList') chain.toggleBulletList().run()
              else chain.toggleOrderedList().run()
            }}
          >
            {label}
          </Button>
        ))}
        <Button
          type="button"
          variant="ghost"
          size="sm"
          disabled={locked}
          aria-label={t('personalMail.removeLink')}
          onClick={() => editor.chain().focus().extendMarkRange('link').unsetLink().run()}
        >
          {t('personalMail.removeLink')}
        </Button>
        <Input
          id="compose-link"
          className="h-8 w-40 min-w-0"
          disabled={locked}
          value={link}
          placeholder={t('personalMail.linkAddress')}
          aria-label={t('personalMail.linkAddress')}
          aria-invalid={linkError}
          spellCheck={false}
          onChange={(event) => {
            setLink(event.target.value)
            setLinkError(false)
          }}
        />
        <Button type="button" variant="outline" size="sm" disabled={locked} onClick={applyLink}>
          {t('personalMail.applyLink')}
        </Button>
      </div>
      {linkError ? (
        <p role="alert" className="text-sm text-destructive">
          {t('personalMail.linkInvalid')}
        </p>
      ) : null}
      <div className="min-h-48 max-h-96 overflow-y-auto rounded-md border border-input bg-transparent px-3 py-2 text-sm focus-within:ring-2 focus-within:ring-ring [&_.ProseMirror]:min-h-44 [&_.ProseMirror]:break-words [&_.ProseMirror]:outline-none [&_.ProseMirror_a]:text-primary [&_.ProseMirror_a]:underline [&_.ProseMirror_blockquote]:border-l-2 [&_.ProseMirror_blockquote]:pl-4 [&_.ProseMirror_h1]:text-xl [&_.ProseMirror_h2]:text-lg [&_.ProseMirror_ol]:list-decimal [&_.ProseMirror_ol]:pl-6 [&_.ProseMirror_ul]:list-disc [&_.ProseMirror_ul]:pl-6">
        <EditorContent editor={editor} />
      </div>
    </div>
  )
}

export interface ComposeBodyProps {
  format: BodyFormat
  html: string | null
  text: string
  disabled: boolean
  blocked: boolean
  onChange: (next: { html: string | null; text: string }) => void
}

/** Unsupported markup never reaches the editor parser. Its inert text preview is read-only;
 * the compose model preserves the original HTML until an explicit conversion. */
export function ComposeBody({ format, html, text, disabled, blocked, onChange }: ComposeBodyProps) {
  if (blocked)
    return (
      <Textarea
        id="compose-body"
        className="min-h-48 sm:min-h-64"
        readOnly
        disabled={disabled}
        value={richToPlain(html ?? '')}
        rows={12}
      />
    )
  if (format === 'plain')
    return (
      <Textarea
        id="compose-body"
        className="min-h-48 sm:min-h-64"
        disabled={disabled}
        value={text}
        rows={12}
        onChange={(event) => onChange({ html: null, text: event.target.value })}
      />
    )
  return <RichEditor html={html ?? ''} disabled={disabled} onChange={onChange} />
}
