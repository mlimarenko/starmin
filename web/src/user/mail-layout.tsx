import { useSyncExternalStore, type ReactNode } from 'react'
import { useDefaultLayout } from 'react-resizable-panels'
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from '@/components/ui/resizable'
import { useI18n } from '@/i18n/provider'
import { mailLayoutStorage } from './mail-layout-storage'

const DESKTOP_QUERY = '(min-width: 1024px)'

function subscribeViewport(onChange: () => void) {
  const query = window.matchMedia(DESKTOP_QUERY)
  query.addEventListener('change', onChange)
  return () => query.removeEventListener('change', onChange)
}
function isDesktop() {
  return window.matchMedia(DESKTOP_QUERY).matches
}
function serverViewport() {
  return false
}

/** One content tree: desktop split panes become stacked list/reader views on mobile. */
export function MailLayout({
  folders,
  messages,
  reader,
}: {
  folders: ReactNode
  messages: ReactNode
  reader: ReactNode
}) {
  const { t } = useI18n()
  const desktop = useSyncExternalStore(subscribeViewport, isDesktop, serverViewport)
  const { defaultLayout, onLayoutChanged } = useDefaultLayout({
    id: 'starmin-mail-layout',
    storage: mailLayoutStorage,
  })
  if (!desktop)
    return (
      <div className="grid min-w-0 grid-cols-1 gap-4">
        {folders}
        {messages}
        {reader}
      </div>
    )
  return (
    <ResizablePanelGroup
      id="mail-layout"
      orientation="horizontal"
      defaultLayout={defaultLayout}
      onLayoutChanged={onLayoutChanged}
      className="items-stretch"
    >
      <ResizablePanel id="mail-folders" defaultSize={208} minSize={160} maxSize={320}>
        {folders}
      </ResizablePanel>
      <ResizableHandle
        aria-label={t('personalMail.resizeFolders')}
        title={t('personalMail.resizeHint')}
      />
      <ResizablePanel id="mail-messages" defaultSize={360} minSize={260} maxSize="45%">
        {messages}
      </ResizablePanel>
      <ResizableHandle
        aria-label={t('personalMail.resizeMessages')}
        title={t('personalMail.resizeHint')}
      />
      <ResizablePanel id="mail-reader" minSize={320}>
        {reader}
      </ResizablePanel>
    </ResizablePanelGroup>
  )
}
