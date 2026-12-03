// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import {
  hasRichContent,
  plainToHtml,
  richToPlain,
  safeLinkHref,
  supportedRichMarkup,
} from './compose-markup'

describe('rich markup subset', () => {
  it('accepts the nodes and marks the editor round-trips', () => {
    for (const html of [
      '<p>plain</p>',
      '<p><strong>bold</strong> <em>italic</em> <u>u</u> <s>s</s></p>',
      '<ul><li><p>one</p></li></ul><ol><li><p>two</p></li></ol>',
      '<blockquote><p>quote</p></blockquote><pre><code>x</code></pre>',
      '<h1>title</h1><hr><p><a target="_blank" rel="noopener noreferrer" href="https://example.org">link</a></p>',
      '',
    ]) {
      expect(supportedRichMarkup(html), html).toBe(true)
    }
  })

  it('refuses images, tables, scripts and styling it would silently drop', () => {
    for (const html of [
      '<p>hi</p><img src="https://example.org/x.png">',
      '<table><tr><td>x</td></tr></table>',
      '<p onclick="alert(1)">x</p><script>alert(1)</script>',
      '<p style="color:red" class="x">x</p>',
      '<div><p>x</p></div>',
      '<p><a href="https://example.org" download>x</a></p>',
      '<!doctype html><html><head><style>p { color: red }</style><title>Draft title</title></head><body><p>x</p></body></html>',
      '<meta name="description" content="Native metadata"><p>x</p>',
      '<body style="color: red"><p>x</p></body>',
      '<p><a href="javascript:alert(1)">x</a></p>',
    ]) {
      expect(supportedRichMarkup(html), html).toBe(false)
    }
  })

  it('only allows explicit https, http and mailto links', () => {
    for (const href of ['https://example.org', 'http://example.org', 'mailto:x@example.org']) {
      expect(safeLinkHref(href), href).toBe(true)
    }
    for (const href of [
      'javascript:alert(1)',
      'data:text/html,<script>alert(1)</script>',
      'www.example.org',
      'file:///etc/passwd',
      '',
    ]) {
      expect(safeLinkHref(href), href).toBe(false)
    }
  })

  it('keeps newlines and Unicode when converting plain text to paragraphs', () => {
    expect(plainToHtml('a ☃\nb <c>')).toBe('<p>a ☃</p><p>b &lt;c&gt;</p>')
    expect(plainToHtml('')).toBe('')
  })

  it('detects content for the lossy conversion confirmation', () => {
    expect(hasRichContent(null)).toBe(false)
    expect(hasRichContent('')).toBe(false)
    expect(hasRichContent('<p></p>')).toBe(false)
    expect(hasRichContent('<p>text</p>')).toBe(true)
    expect(hasRichContent('<table><tr><td></td></tr></table><hr>')).toBe(true)
    expect(hasRichContent('<table><tr><td></td></tr></table>')).toBe(true)
  })

  it('extracts readable plain text from arbitrary HTML without executing it', () => {
    const html = '<h1>Title</h1><p>Body <strong>bold</strong></p><ul><li>one</li><li>two</li></ul>'
    const text = richToPlain(html)
    expect(text).toContain('Title')
    expect(text).toContain('Body bold')
    expect(text).toContain('one')
    expect(text).toContain('two')
  })
})
