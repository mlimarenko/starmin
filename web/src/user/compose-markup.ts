/** Rich-markup classification and conversion for the compose body.
 *
 * Parsing stays in an unmounted template's inert content, not a live document.
 * Draft markup is inspected without displaying scripts or remote resources.
 */

export type BodyFormat = 'plain' | 'rich'

/** Nodes and marks the Tiptap StarterKit + Link schema round-trips. Anything else
 * (images, tables, scripts, styles) would be dropped, so a draft containing it is
 * never edited in place. */
const ALLOWED_TAGS = new Set([
  'P',
  'BR',
  'STRONG',
  'B',
  'EM',
  'I',
  'U',
  'S',
  'STRIKE',
  'DEL',
  'CODE',
  'PRE',
  'BLOCKQUOTE',
  'H1',
  'H2',
  'H3',
  'H4',
  'H5',
  'H6',
  'UL',
  'OL',
  'LI',
  'A',
  'HR',
])
const ALLOWED_ATTRIBUTES: Record<string, ReadonlySet<string>> = {
  A: new Set(['href', 'target', 'rel']),
}

const BLOCK_TAGS = new Set([
  'P',
  'DIV',
  'LI',
  'H1',
  'H2',
  'H3',
  'H4',
  'H5',
  'H6',
  'BLOCKQUOTE',
  'PRE',
  'UL',
  'OL',
  'TABLE',
  'TR',
])

function parseMarkup(html: string): DocumentFragment {
  const template = document.createElement('template')
  template.innerHTML = html
  return template.content
}

/** True when the markup is exactly what the rich editor can read and write back. */
export function supportedRichMarkup(html: string): boolean {
  // Document-level metadata and root attributes are not part of the editor schema.
  // Fragment parsing may discard their wrappers; require explicit conversion instead.
  if (/<(?:!doctype\b|\/?(?:html|head|body)\b)/i.test(html)) return false
  for (const element of parseMarkup(html).querySelectorAll('*')) {
    if (!ALLOWED_TAGS.has(element.tagName)) return false
    if (
      element.tagName === 'A' &&
      element.hasAttribute('href') &&
      !safeLinkHref(element.getAttribute('href')!)
    )
      return false
    for (const attribute of element.attributes) {
      const allowed = ALLOWED_ATTRIBUTES[element.tagName]
      if (!allowed?.has(attribute.name)) return false
    }
  }
  return true
}

/** Only explicit https, http and mailto links reach the editor; never javascript: or data:. */
export function safeLinkHref(href: string): boolean {
  const value = href.trim()
  if (!value) return false
  try {
    const url = new URL(value)
    return ['https:', 'http:', 'mailto:'].includes(url.protocol)
  } catch {
    return false
  }
}

function escapeHtml(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}

/** Preserve explicit newlines and Unicode when converting plain text to rich paragraphs. */
export function plainToHtml(text: string): string {
  if (text === '') return ''
  return text
    .split('\n')
    .map((line) => `<p>${escapeHtml(line)}</p>`)
    .join('')
}

/** Lossy plain rendering of arbitrary HTML, used only after explicit confirmation. */
export function richToPlain(html: string): string {
  const parts: string[] = []
  const walk = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      parts.push(node.textContent ?? '')
      return
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return
    const tag = (node as Element).tagName
    if (['SCRIPT', 'STYLE', 'TITLE', 'META', 'LINK', 'BASE', 'TEMPLATE', 'NOSCRIPT'].includes(tag))
      return
    if (tag === 'BR') {
      parts.push('\n')
      return
    }
    const block = BLOCK_TAGS.has(tag)
    if (block && parts.length) parts.push('\n')
    node.childNodes.forEach(walk)
    if (block) parts.push('\n')
  }
  parseMarkup(html).childNodes.forEach(walk)
  return parts
    .join('')
    .replace(/\n{3,}/g, '\n\n')
    .trim()
}

/** Empty plain paragraphs are harmless; unsupported or structural markup still needs consent. */
export function hasRichContent(html: string | null | undefined): boolean {
  if (html == null) return false
  const body = parseMarkup(html)
  return (
    !supportedRichMarkup(html) ||
    (body.textContent ?? '').trim().length > 0 ||
    body.querySelector('img,hr,ul,ol,pre,blockquote,h1,h2,h3,h4,h5,h6') !== null
  )
}
