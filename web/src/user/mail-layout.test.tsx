// @vitest-environment jsdom
import { act, type ComponentProps, type ReactNode, type HTMLAttributes } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { beforeEach, afterEach, describe, expect, it, vi } from 'vitest'
import { Group } from 'react-resizable-panels'
import { MailLayout } from './mail-layout'
import { mailLayoutStorage } from './mail-layout-storage'

const layout = vi.hoisted(() => ({
  saved: { 'mail-folders': 20, 'mail-messages': 30, 'mail-reader': 50 },
  hook: vi.fn(),
  persist: vi.fn(),
  group: vi.fn(),
}))
vi.mock('react-resizable-panels', () => ({
  useDefaultLayout: layout.hook,
  Group: (props: ComponentProps<typeof Group>) => {
    layout.group(props)
    return <div data-testid="desktop-layout">{props.children}</div>
  },
  Panel: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  Separator: ({ children, ...props }: HTMLAttributes<HTMLDivElement>) => (
    <div role="separator" {...props}>
      {children}
    </div>
  ),
}))
vi.mock('@/i18n/provider', () => ({ useI18n: () => ({ t: (key: string) => key }) }))

let root: Root
let container: HTMLDivElement
let desktop: boolean
let listener: (() => void) | undefined
const remove = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  desktop = false
  listener = undefined
  vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
    get matches() {
      return desktop
    },
    media: query,
    onchange: null,
    addListener: vi.fn(),
    removeListener: vi.fn(),
    addEventListener: (_event: string, callback: unknown) => {
      listener = callback as () => void
    },
    removeEventListener: remove,
    dispatchEvent: vi.fn(() => true),
  }))
  layout.hook.mockReturnValue({ defaultLayout: layout.saved, onLayoutChanged: layout.persist })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.restoreAllMocks()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})
async function render() {
  await act(async () =>
    root.render(
      <MailLayout
        folders={<nav>Folders</nav>}
        messages={<section>Messages</section>}
        reader={<article>Reader</article>}
      />,
    ),
  )
}
describe('mail layout viewport and persistence wiring', () => {
  it('renders one mobile content tree without resize controls', async () => {
    await render()
    expect(container.querySelectorAll('[role="separator"]')).toHaveLength(0)
    expect(container.querySelectorAll('nav,section,article')).toHaveLength(3)
    expect(layout.group).not.toHaveBeenCalled()
  })
  it('passes saved sizes and the canonical persistence callback to the desktop group', async () => {
    desktop = true
    await render()
    expect(layout.hook).toHaveBeenCalledWith({
      id: 'starmin-mail-layout',
      storage: mailLayoutStorage,
    })
    const props = layout.group.mock.calls.at(-1)![0]
    expect(props.defaultLayout).toBe(layout.saved)
    expect(props.onLayoutChanged).toBe(layout.persist)
    expect(props.orientation).toBe('horizontal')
    expect(container.querySelectorAll('[role="separator"]')).toHaveLength(2)
    expect(container.querySelector('[aria-label="personalMail.resizeMessages"]')).not.toBeNull()
  })
  it('responds to viewport changes without rendering duplicate mail content', async () => {
    await render()
    await act(async () => {
      desktop = true
      listener!()
    })
    expect(container.querySelectorAll('[role="separator"]')).toHaveLength(2)
    expect(container.querySelectorAll('nav,section,article')).toHaveLength(3)
    await act(async () => {
      desktop = false
      listener!()
    })
    expect(container.querySelectorAll('[role="separator"]')).toHaveLength(0)
    expect(container.querySelectorAll('nav,section,article')).toHaveLength(3)
  })
})
