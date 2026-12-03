import { useEffect, useRef, useState } from 'react'

import {
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  Download,
  FileText,
  Info,
  Paperclip,
  RefreshCw,
} from 'lucide-react'

import type { Folder, CleanupSelection } from '@/api/endpoints'
import { attachmentUrl, rawMessageUrl } from '@/api/endpoints'
import { useFolders, useMessage, useMessages } from '@/api/queries'
import { EmptyState, ErrorState, LoadingState } from '@/components/data-state'
import { Pagination } from '@/components/pagination'
import { MailboxCleanupDialog } from '@/components/mailbox-cleanup-dialog'
import { Checkbox } from '@/components/ui/checkbox'
import { useRowSelection } from '@/lib/row-selection'
import { DEFAULT_PAGE_SIZE, MAIL_PAGE_SIZES } from '@/lib/pagination'
import { SearchInput } from '@/components/search-input'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Separator } from '@/components/ui/separator'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { useI18n } from '@/i18n/provider'
import { formatAddressList, formatBytes, formatDateTime } from '@/lib/format'
import { cn } from 'cn'

function folderDepths(folders: Folder[]): Map<string, number> {
  const byId = new Map(folders.map((folder) => [folder.id, folder]))
  const depths = new Map<string, number>()
  for (const folder of folders) {
    let depth = 0
    let current = folder.parent_id ? byId.get(folder.parent_id) : undefined
    while (current && depth < 10) {
      depth += 1
      current = current.parent_id ? byId.get(current.parent_id) : undefined
    }
    depths.set(folder.id, depth)
  }
  return depths
}

function defaultFolder(folders: Folder[]): string | undefined {
  return (folders.find((folder) => folder.role === 'inbox') ?? folders[0])?.id
}

function FolderList({
  folders,
  selected,
  onSelect,
}: {
  folders: Folder[]
  selected: string | null
  onSelect: (id: string) => void
}) {
  const { t } = useI18n()
  const depths = folderDepths(folders)
  if (folders.length === 0) {
    return <p className="text-sm text-muted-foreground">{t('mail.noFolders')}</p>
  }
  return (
    <ul className="flex flex-col gap-0.5">
      {folders.map((folder) => (
        <li key={folder.id}>
          <button
            type="button"
            onClick={() => onSelect(folder.id)}
            aria-current={folder.id === selected ? 'true' : undefined}
            style={{ paddingLeft: `${(depths.get(folder.id) ?? 0) * 12 + 8}px` }}
            className={
              'flex w-full items-center justify-between gap-2 rounded-md py-1 pr-2 text-left text-sm transition-colors hover:bg-muted ' +
              (folder.id === selected ? 'bg-primary/10 font-medium' : '')
            }
          >
            <span className="truncate">{folder.name}</span>
            {folder.unread > 0 ? (
              <span className="text-xs text-foreground/80 tabular-nums">{folder.unread}</span>
            ) : null}
          </button>
        </li>
      ))}
    </ul>
  )
}

interface MailProps {
  accountId: string
  email: string
  canManageMail: boolean
}

export function MailboxMail(props: MailProps) {
  return <MailboxMailView key={props.accountId} {...props} />
}

function MailboxMailView({ accountId, email, canManageMail }: MailProps) {
  const { t } = useI18n()
  const folders = useFolders(accountId, true)
  const [chosenFolder, setChosenFolder] = useState<string | null>(null)
  const [query, setQuery] = useState('')
  const [page, setPage] = useState(0)
  const [perPage, setPerPage] = useState<number>(DEFAULT_PAGE_SIZE)
  const [messageId, setMessageId] = useState<string | null>(null)
  const reader = useRef<HTMLElement>(null)
  const messageButtons = useRef(new Map<string, HTMLButtonElement>())
  const returnFocus = useRef<string | null>(null)

  useEffect(() => {
    if (messageId) reader.current?.focus()
    else if (returnFocus.current) {
      messageButtons.current.get(returnFocus.current)?.focus()
      returnFocus.current = null
    }
  }, [messageId])

  // Before the operator picks one, fall back to the inbox (or the first folder).
  const folderId = chosenFolder ?? defaultFolder(folders.data ?? []) ?? null
  const isTrash =
    folders.data?.some((folder) => folder.id === folderId && folder.role === 'trash') ?? false

  const messages = useMessages(
    accountId,
    { folder: folderId ?? undefined, q: query || undefined, page, per_page: perPage },
    folderId !== null,
  )
  const message = useMessage(accountId, messageId)
  const currentItems = messages.data?.items ?? []
  const selectedIndex = currentItems.findIndex((item) => item.id === messageId)
  const canNavigate = !messages.isPlaceholderData && !messages.isError && selectedIndex >= 0
  const scope = JSON.stringify([accountId, folderId, query, canManageMail])
  const selection = useRowSelection(
    scope,
    messages.isPlaceholderData || messages.isError ? [] : (messages.data?.items ?? []),
    (item) => item.id,
  )
  const [cleanup, setCleanup] = useState<{
    scope: string
    selection?: Extract<CleanupSelection, { kind: 'selected' }>
    mode?: 'trash'
  } | null>(null)

  function selectFolder(id: string) {
    setChosenFolder(id)
    setPage(0)
    setMessageId(null)
  }

  function closeMessage() {
    returnFocus.current = messageId
    setMessageId(null)
  }

  function navigateMessage(offset: number) {
    const next = currentItems[selectedIndex + offset]
    if (canNavigate && next) setMessageId(next.id)
  }

  return (
    <div className="flex h-full min-h-0 flex-col gap-3 overflow-hidden">
      <Alert>
        <Info className="size-4" aria-hidden />
        <AlertDescription>{t('mail.auditedNotice')}</AlertDescription>
      </Alert>

      <div className="flex min-h-0 flex-1 flex-col gap-4 lg:grid lg:grid-cols-[10rem_minmax(15rem,1fr)_minmax(0,1.5fr)] lg:grid-rows-[minmax(0,1fr)]">
        <aside
          className={cn('shrink-0 lg:min-h-0 lg:overflow-y-auto', messageId && 'hidden lg:block')}
        >
          <h2 className="mb-1.5 text-xs font-medium text-muted-foreground uppercase">
            {t('mail.folders')}
          </h2>
          {folders.isLoading ? (
            <LoadingState rows={3} />
          ) : folders.isError ? (
            <ErrorState error={folders.error} onRetry={() => void folders.refetch()} />
          ) : (
            <>
              <div className="lg:hidden">
                <Select value={folderId ?? undefined} onValueChange={selectFolder}>
                  <SelectTrigger aria-label={t('mail.folders')}>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {(folders.data ?? []).map((folder) => (
                      <SelectItem key={folder.id} value={folder.id}>
                        {folder.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              <div className="hidden lg:block">
                <FolderList
                  folders={folders.data ?? []}
                  selected={folderId}
                  onSelect={selectFolder}
                />
              </div>
            </>
          )}
        </aside>

        <section
          aria-label={t('mail.messageList')}
          aria-busy={messages.isFetching}
          className={cn(
            'flex min-h-0 min-w-0 flex-1 flex-col gap-2',
            messageId && 'hidden lg:flex',
          )}
        >
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-sm font-medium">{t('mail.messageList')}</h2>
            <Button
              variant="ghost"
              size="sm"
              disabled={folders.isFetching || messages.isFetching || !folderId}
              onClick={() => {
                void folders.refetch()
                void messages.refetch()
                if (messageId) void message.refetch()
              }}
            >
              <RefreshCw className="size-4" aria-hidden />
              {t('mail.refresh')}
            </Button>
          </div>
          {canManageMail && isTrash ? (
            <Button
              variant="outline"
              size="sm"
              onClick={() => setCleanup({ scope, mode: 'trash' })}
            >
              {t('cleanup.trash')}
            </Button>
          ) : null}
          {canManageMail && !isTrash ? (
            <div className="flex flex-wrap items-center gap-2">
              <Checkbox
                aria-label={t('common.selectAllRows')}
                checked={selection.all ? true : selection.some ? 'indeterminate' : false}
                disabled={messages.isPlaceholderData || !messages.data?.items.length}
                onCheckedChange={(checked) => selection.selectAll(checked === true)}
              />
              <span className="text-sm">
                {t('common.selectedCount', { count: selection.selectedIds.length })}
              </span>
              <Button
                size="sm"
                disabled={!folderId || !selection.selectedIds.length || messages.isPlaceholderData}
                onClick={() => {
                  if (folderId)
                    setCleanup({
                      scope,
                      selection: {
                        kind: 'selected',
                        folder_id: folderId,
                        ids: [...selection.selectedIds],
                      },
                    })
                }}
              >
                {t('cleanup.move')}
              </Button>
            </div>
          ) : null}
          <SearchInput
            value={query}
            onChange={(value) => {
              setQuery(value)
              setPage(0)
              setMessageId(null)
            }}
            placeholder={t('mail.search')}
          />
          {messages.isError ? (
            <ErrorState error={messages.error} onRetry={() => void messages.refetch()} />
          ) : messages.isLoading ? (
            <LoadingState rows={6} />
          ) : messages.data && messages.data.items.length > 0 ? (
            <>
              <ul
                className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain rounded-md border"
                tabIndex={0}
                aria-label={t('mail.messageList')}
              >
                {messages.data.items.map((summary) => (
                  <li key={summary.id} className="flex items-center gap-2">
                    {canManageMail && !isTrash ? (
                      <Checkbox
                        className="ml-2 shrink-0"
                        aria-label={t('common.selectRow', {
                          label: summary.subject || t('mail.noSubject'),
                        })}
                        checked={selection.ids.has(summary.id)}
                        disabled={messages.isPlaceholderData}
                        onCheckedChange={() => selection.toggle(summary.id)}
                      />
                    ) : null}
                    <button
                      type="button"
                      ref={(node) => {
                        if (node) messageButtons.current.set(summary.id, node)
                        else messageButtons.current.delete(summary.id)
                      }}
                      aria-current={summary.id === messageId ? 'true' : undefined}
                      disabled={messages.isPlaceholderData}
                      onClick={() => setMessageId(summary.id)}
                      className={
                        'flex min-w-0 w-full flex-col gap-1 border-b border-l-2 px-2 py-2 text-left text-sm transition-colors last:border-b-0 hover:bg-muted disabled:opacity-50 ' +
                        (summary.id === messageId
                          ? 'border-l-primary bg-primary/10'
                          : 'border-l-transparent')
                      }
                    >
                      <div className="flex w-full items-center gap-2">
                        {!summary.seen ? (
                          <span className="size-2 shrink-0 rounded-full bg-primary" aria-hidden />
                        ) : null}
                        <span className="min-w-0 flex-1 truncate font-medium">
                          {summary.subject || t('mail.noSubject')}
                        </span>
                        {summary.has_attachment ? (
                          <Paperclip className="size-3.5 shrink-0 text-foreground/80" aria-hidden />
                        ) : null}
                      </div>
                      <div className="flex w-full flex-wrap justify-between gap-x-2 text-xs text-foreground/80">
                        <span className="truncate">{formatAddressList(summary.from)}</span>
                        <span className="shrink-0">{formatDateTime(summary.received_at)}</span>
                      </div>
                      {summary.preview ? (
                        <p className="line-clamp-2 w-full break-words text-xs text-foreground/80">
                          {summary.preview}
                        </p>
                      ) : null}
                    </button>
                  </li>
                ))}
              </ul>
              <Pagination
                page={page}
                perPage={perPage}
                pageSizes={MAIL_PAGE_SIZES}
                onPerPage={(size) => {
                  setPerPage(size)
                  setPage(0)
                  setMessageId(null)
                }}
                total={messages.data.total}
                onPage={(nextPage) => {
                  setPage(nextPage)
                  setMessageId(null)
                }}
              />
            </>
          ) : (
            <EmptyState message={t('mail.noMessages')} />
          )}
        </section>

        <section
          ref={reader}
          tabIndex={-1}
          aria-label={t('mail.reader')}
          className={cn(
            'min-h-0 min-w-0 overflow-y-auto overscroll-contain outline-none',
            messageId === null && 'hidden lg:block',
          )}
        >
          {messageId ? (
            <div className="sticky top-0 z-10 flex flex-wrap items-center justify-between gap-2 bg-background py-2">
              <Button variant="outline" size="sm" onClick={closeMessage}>
                <ArrowLeft className="size-4" aria-hidden />
                {t('mail.backToList')}
              </Button>
              <div className="flex items-center gap-1">
                {canNavigate ? (
                  <span className="text-xs text-muted-foreground tabular-nums">
                    {t('mail.position', { current: selectedIndex + 1, total: currentItems.length })}
                  </span>
                ) : null}
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t('mail.previousMessage')}
                  title={t('mail.previousMessage')}
                  disabled={!canNavigate || selectedIndex === 0}
                  onClick={() => navigateMessage(-1)}
                >
                  <ChevronLeft className="size-4" aria-hidden />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t('mail.nextMessage')}
                  title={t('mail.nextMessage')}
                  disabled={!canNavigate || selectedIndex === currentItems.length - 1}
                  onClick={() => navigateMessage(1)}
                >
                  <ChevronRight className="size-4" aria-hidden />
                </Button>
              </div>
            </div>
          ) : null}
          {messageId === null ? (
            <EmptyState message={t('mail.selectMessage')} />
          ) : message.isLoading ? (
            <LoadingState rows={6} />
          ) : message.isError ? (
            <ErrorState error={message.error} onRetry={() => void message.refetch()} />
          ) : message.data ? (
            <article className="flex flex-col gap-4 rounded-md border p-4">
              <header className="flex flex-wrap items-start justify-between gap-2">
                <h2 className="min-w-0 break-words text-base font-semibold">
                  {message.data.subject || t('mail.noSubject')}
                </h2>
                <Button variant="outline" size="sm" asChild>
                  <a href={rawMessageUrl(accountId, message.data.id)} download>
                    <Download className="size-4" aria-hidden />
                    {t('mail.raw')}
                  </a>
                </Button>
              </header>
              <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">
                <dt className="text-muted-foreground">{t('mail.from')}</dt>
                <dd className="break-words">{formatAddressList(message.data.from)}</dd>
                <dt className="text-muted-foreground">{t('mail.to')}</dt>
                <dd className="break-words">{formatAddressList(message.data.to)}</dd>
                {message.data.cc.length > 0 ? (
                  <>
                    <dt className="text-muted-foreground">{t('mail.cc')}</dt>
                    <dd className="break-words">{formatAddressList(message.data.cc)}</dd>
                  </>
                ) : null}
                <dt className="text-muted-foreground">{t('mail.received')}</dt>
                <dd>{formatDateTime(message.data.received_at)}</dd>
                <dt className="text-muted-foreground">{t('mail.size')}</dt>
                <dd>{formatBytes(message.data.size)}</dd>
              </dl>

              {message.data.attachments.length > 0 ? (
                <>
                  <Separator />
                  <div className="flex flex-col gap-1.5">
                    <h3 className="flex items-center gap-2 text-sm font-medium">
                      <Paperclip className="size-4" aria-hidden />
                      {t('mail.attachments')}
                    </h3>
                    <ul className="flex flex-wrap gap-2">
                      {message.data.attachments.map((attachment) => (
                        <li key={attachment.blob_id} className="min-w-0 max-w-full">
                          <Button
                            variant="outline"
                            size="sm"
                            className="h-auto max-w-full py-2"
                            asChild
                          >
                            <a
                              href={attachmentUrl(
                                accountId,
                                attachment.blob_id,
                                attachment.name ?? 'attachment',
                                attachment.type,
                              )}
                              download={attachment.name ?? undefined}
                            >
                              <FileText className="size-4" aria-hidden />
                              <span className="min-w-0 break-all whitespace-normal text-left">
                                {attachment.name ?? t('mail.attachment')}
                              </span>
                              <span className="shrink-0 text-muted-foreground">
                                {formatBytes(attachment.size)}
                              </span>
                            </a>
                          </Button>
                        </li>
                      ))}
                    </ul>
                  </div>
                </>
              ) : null}

              <Separator />

              {message.data.html_body && message.data.text_body ? (
                <Tabs defaultValue="html">
                  <TabsList>
                    <TabsTrigger value="html">{t('mail.htmlBody')}</TabsTrigger>
                    <TabsTrigger value="text">{t('mail.textBody')}</TabsTrigger>
                  </TabsList>
                  <TabsContent value="html">
                    <MessageHtml
                      html={message.data.html_body}
                      subject={message.data.subject ?? ''}
                    />
                  </TabsContent>
                  <TabsContent value="text">
                    <pre className="max-h-[28rem] overflow-auto break-words text-sm whitespace-pre-wrap">
                      {message.data.text_body}
                    </pre>
                  </TabsContent>
                </Tabs>
              ) : message.data.html_body ? (
                <MessageHtml html={message.data.html_body} subject={message.data.subject ?? ''} />
              ) : message.data.text_body ? (
                <pre className="max-h-[28rem] overflow-auto break-words text-sm whitespace-pre-wrap">
                  {message.data.text_body}
                </pre>
              ) : (
                <p className="text-sm text-muted-foreground">{t('common.empty')}</p>
              )}
            </article>
          ) : null}
        </section>
      </div>
      {canManageMail && cleanup?.scope === scope ? (
        <MailboxCleanupDialog
          accountId={accountId}
          email={email}
          open
          onClose={() => setCleanup(null)}
          initialSelection={cleanup.selection}
          initialMode={cleanup.mode}
          onExecuted={() => {
            selection.clear()
            setMessageId(null)
          }}
        />
      ) : null}
    </div>
  )
}

function MessageHtml({ html, subject }: { html: string; subject: string }) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col gap-1">
      <iframe
        title={subject}
        srcDoc={html}
        sandbox=""
        referrerPolicy="no-referrer"
        className="h-[28rem] w-full rounded-md border bg-white"
      />
      <p className="text-xs text-muted-foreground">{t('mail.inlineImages')}</p>
    </div>
  )
}
