// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { I18nProvider } from '@/i18n/provider'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { Pagination } from './pagination'

let root: Root
let container: HTMLDivElement
const onPage = vi.fn()
const onPerPage = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  onPage.mockClear()
  onPerPage.mockClear()
  Element.prototype.scrollIntoView = vi.fn()
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function render(page = 0, total = 250, disabled = false) {
  await act(async () =>
    root.render(
      <I18nProvider>
        <Pagination
          page={page}
          total={total}
          perPage={25}
          onPage={onPage}
          onPerPage={onPerPage}
          disabled={disabled}
        />
      </I18nProvider>,
    ),
  )
}

function button(label: string) {
  return container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!
}

describe('Pagination', () => {
  it('uses numbered buttons and a bounded window instead of manual input', async () => {
    await render(50, 250_000_000)
    expect(container.querySelector('input')).toBeNull()
    expect(container.querySelectorAll('button[aria-label^="Page "]')).toHaveLength(5)
    expect(button('Page 51').getAttribute('aria-current')).toBe('page')
    await act(async () => button('Page 52').click())
    expect(onPage).toHaveBeenCalledExactlyOnceWith(51)
    expect(button('Page 10000000')).not.toBeNull()
  })

  it('navigates to first, last and neighbouring pages without an off-by-one', async () => {
    await render(4)
    for (const [label, target] of [
      ['Page 1', 0],
      ['Page 10', 9],
      ['Previous', 3],
      ['Next', 5],
    ] as const) {
      await act(async () => button(label).click())
      expect(onPage).toHaveBeenLastCalledWith(target)
    }
    onPage.mockClear()
    await act(async () => button('Page 5').click())
    expect(onPage).not.toHaveBeenCalled()
  })

  it('tracks controlled navigation and recovers after results shrink', async () => {
    await render(1)
    expect(button('Page 2').getAttribute('aria-current')).toBe('page')
    await render(2, 75)
    expect(button('Page 3').getAttribute('aria-current')).toBe('page')
    expect(button('Next').disabled).toBe(true)
    await render(9, 25)
    expect(container.querySelector('[aria-current="page"]')).toBeNull()
    await act(async () => button('Page 1').click())
    expect(onPage).toHaveBeenCalledExactlyOnceWith(0)
  })

  it('does not invent a page for an empty result or navigate at a disabled boundary', async () => {
    await render(0, 0)
    expect(container.textContent).toContain('No pages')
    expect(container.querySelectorAll('button[aria-label^="Page "]')).toHaveLength(0)
    expect(button('Previous').disabled).toBe(true)
    expect(button('Next').disabled).toBe(true)
    await render()
    await act(async () => button('Previous').click())
    expect(onPage).not.toHaveBeenCalled()
    await render(0, 250, true)
    expect([...container.querySelectorAll('button')].every((item) => item.disabled)).toBe(true)
    expect(container.querySelector('nav')!.getAttribute('aria-label')).toBe('Pagination')
  })

  it('offers larger page sizes with the same accessible control', async () => {
    await render()
    const trigger = container.querySelector<HTMLButtonElement>('[role="combobox"]')!
    expect(trigger.getAttribute('aria-label')).toBe('Rows per page')
    await act(async () =>
      trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true })),
    )
    const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
      (item) => item.textContent === '100',
    )!
    expect(option).toBeDefined()
    await act(async () => option.click())
    expect(onPerPage).toHaveBeenCalledExactlyOnceWith(100)
  })
})
