import {
  useCallback,
  useDeferredValue,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentProps,
} from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import {
  Archive,
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  Ellipsis,
  FolderInput,
  Forward,
  Mail,
  MailOpen,
  MessageSquare,
  Plus,
  Reply,
  ReplyAll,
  ShieldAlert,
  Star,
  Trash2,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/data-state'
import { SearchInput } from '@/components/search-input'
import { Pagination } from '@/components/pagination'
import { useI18n } from '@/i18n/provider'
import { formatAddressList, formatBytes, formatDateTime } from '@/lib/format'
import { Compose as MailComposer } from './compose'
import {
  changeMessage,
  createFolder,
  deleteFolder,
  forwardMessage,
  getDraft,
  getMessage,
  getThread,
  listFolders,
  listIdentities,
  listMessages,
  partUrl,
  rawUrl,
  renameFolder,
  replyMessage,
} from './mail-api'
import type { Compose, Folder, MessageChange, PersonalMessage } from './mail-api'
import { buildFolderForest, folderPathLabel, localizedFolders } from './mail-folder-tree'
import type { FolderNode } from './mail-folder-tree'
import { useUserPreferences } from './preferences-api'
import { CalendarInvitationImport } from './calendar-invitation-import'
import { MailLayout } from './mail-layout'

/** Radix Select needs a non-empty item value; the root choice is mapped to null before any request. */
const ROOT_PARENT = '__starmin-root__'

function MailAction({
  label,
  children,
  ...props
}: ComponentProps<typeof Button> & { label: string }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button variant="ghost" size="icon-sm" aria-label={label} {...props}>
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

function MailBody({ message, remote }: { message: PersonalMessage; remote: boolean }) {
  const { t } = useI18n()
  const policy = `default-src 'none'; img-src 'self' ${remote ? 'https:' : ''}; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'`
  return (
    <article className="flex min-w-0 flex-col gap-4">
      <header className="flex flex-col gap-2">
        <h2 className="break-words text-lg font-semibold">
          {message.subject ?? t('mail.noSubject')}
        </h2>
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-2 gap-y-1 text-sm">
          <dt className="text-muted-foreground">{t('mail.from')}</dt>
          <dd className="break-words">{formatAddressList(message.from)}</dd>
          <dt className="text-muted-foreground">{t('mail.to')}</dt>
          <dd className="break-words">{formatAddressList(message.to)}</dd>
          {message.cc.length ? (
            <>
              <dt className="text-muted-foreground">{t('mail.cc')}</dt>
              <dd className="break-words">{formatAddressList(message.cc)}</dd>
            </>
          ) : null}
          <dt className="text-muted-foreground">{t('mail.received')}</dt>
          <dd>{formatDateTime(message.received_at)}</dd>
        </dl>
      </header>
      {message.html_body ? (
        <iframe
          title={t('mail.htmlBody')}
          sandbox="allow-same-origin allow-popups"
          referrerPolicy="no-referrer"
          className="min-h-80 w-full rounded-md border bg-background"
          srcDoc={`<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${policy}"><meta name="referrer" content="no-referrer"></head><body>${message.html_body}</body></html>`}
        />
      ) : (
        <pre className="whitespace-pre-wrap break-words font-sans text-sm">
          {message.text_body ?? t('mail.noBody')}
        </pre>
      )}
      {message.attachments.length ? (
        <section className="flex flex-col gap-2">
          <h3 className="text-sm font-medium">{t('mail.attachments')}</h3>
          <ul className="flex flex-col gap-2">
            {message.attachments.map((part) => (
              <li key={part.blob_id} className="flex flex-wrap items-center gap-2">
                <a
                  className="break-words text-sm text-primary underline underline-offset-4"
                  href={partUrl(message.id, part.blob_id)}
                  download
                >
                  {part.name ?? t('mail.attachment')} ({formatBytes(part.size)})
                </a>
                {part.type === 'text/calendar' ? (
                  <CalendarInvitationImport
                    key={`${message.id}:${part.blob_id}`}
                    messageId={message.id}
                    blobId={part.blob_id}
                    name={part.name ?? t('mail.attachment')}
                  />
                ) : null}
              </li>
            ))}
          </ul>
        </section>
      ) : null}
      <a
        className="text-sm text-primary underline underline-offset-4"
        href={rawUrl(message.id)}
        download
      >
        <Download aria-hidden className="mr-1 inline size-3.5" />
        {t('personalMail.downloadMessage')}
      </a>
    </article>
  )
}

function FolderDialog({
  folder,
  parents,
  defaultParentId,
  onClose,
  onSaved,
}: {
  folder: Folder | null
  parents: FolderNode[]
  defaultParentId: string | null
  onClose: () => void
  onSaved: () => void
}) {
  const { t, formatError } = useI18n()
  const [name, setName] = useState(folder?.name ?? '')
  // Renaming keeps the native parent; creating starts from the visible parent choice.
  const [parentId, setParentId] = useState<string | null>(
    folder ? (folder.parent_id ?? null) : defaultParentId,
  )
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [unknown, setUnknown] = useState(false)
  async function submit() {
    setBusy(true)
    try {
      const body = folder
        ? { name, parent_id: folder.parent_id ?? null }
        : { name, parent_id: parentId }
      if (folder) await renameFolder(folder.id, body)
      else await createFolder(body)
      onSaved()
      onClose()
    } catch (cause) {
      setError(formatError(cause))
      setUnknown(true)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose()
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {t(folder ? 'personalMail.renameFolder' : 'personalMail.createFolder')}
          </DialogTitle>
          <DialogDescription>{t('personalMail.folderDescription')}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            void submit()
          }}
        >
          <div className="flex flex-col gap-2">
            <Label htmlFor="mail-folder-name">{t('personalMail.folderName')}</Label>
            <Input
              id="mail-folder-name"
              autoFocus
              value={name}
              maxLength={256}
              disabled={busy || unknown}
              onChange={(event) => setName(event.target.value)}
            />
          </div>
          {!folder ? (
            <div className="flex min-w-0 flex-col gap-2">
              <Label htmlFor="mail-folder-parent">{t('personalMail.folderParent')}</Label>
              <Select
                value={parentId ?? ROOT_PARENT}
                onValueChange={(value) => setParentId(value === ROOT_PARENT ? null : value)}
              >
                <SelectTrigger
                  id="mail-folder-parent"
                  aria-label={t('personalMail.folderParent')}
                  className="w-full min-w-0"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={ROOT_PARENT}>{t('personalMail.folderParentRoot')}</SelectItem>
                  {parents.map((node) => (
                    <SelectItem key={node.folder.id} value={node.folder.id}>
                      {folderPathLabel(node)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          ) : null}
          {error ? <p role="alert">{error}</p> : null}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={busy} onClick={onClose}>
              {t('common.close')}
            </Button>
            <Button disabled={busy || unknown || !name.trim()}>{t('common.save')}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/**
 * One desktop folder branch. Plain nested lists and buttons keep standard Tab
 * order; no `role="tree"` is claimed without roving-key navigation behind it.
 */
function FolderBranch({
  node,
  selectedId,
  collapsedIds,
  onToggle,
  onSelect,
}: {
  node: FolderNode
  selectedId: string | undefined
  collapsedIds: ReadonlySet<string>
  onToggle: (id: string) => void
  onSelect: (id: string) => void
}) {
  const { t } = useI18n()
  const collapsed = collapsedIds.has(node.folder.id)
  const selected = node.folder.id === selectedId
  return (
    <li>
      <div className="flex min-w-0 items-center gap-1">
        {node.children.length > 0 ? (
          <button
            type="button"
            aria-expanded={!collapsed}
            aria-label={t(collapsed ? 'personalMail.expandFolder' : 'personalMail.collapseFolder')}
            className="flex size-7 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-accent-foreground"
            onClick={() => onToggle(node.folder.id)}
          >
            {collapsed ? (
              <ChevronRight aria-hidden className="size-4" />
            ) : (
              <ChevronDown aria-hidden className="size-4" />
            )}
          </button>
        ) : (
          <span aria-hidden className="size-7 shrink-0" />
        )}
        <Button
          variant={selected ? 'secondary' : 'ghost'}
          className="min-w-0 flex-1 justify-between"
          aria-current={selected ? 'page' : undefined}
          onClick={() => onSelect(node.folder.id)}
        >
          <span className="min-w-0 truncate">{node.folder.name}</span>
          <span className="shrink-0 text-xs tabular-nums">{node.folder.unread}</span>
        </Button>
      </div>
      {node.children.length > 0 && !collapsed ? (
        <ul className="ml-3 flex min-w-0 flex-col gap-1 border-l pl-1">
          {node.children.map((child) => (
            <FolderBranch
              key={child.folder.id}
              node={child}
              selectedId={selectedId}
              collapsedIds={collapsedIds}
              onToggle={onToggle}
              onSelect={onSelect}
            />
          ))}
        </ul>
      ) : null}
    </li>
  )
}

export function MailPage() {
  const { t, formatError } = useI18n()
  const preferences = useUserPreferences()
  const perPage = preferences.messages_per_page
  const defaultFolder = preferences.default_folder ?? null
  const [appliedDefaults, setAppliedDefaults] = useState({ perPage, defaultFolder })
  const client = useQueryClient()
  const folders = useQuery({ queryKey: ['mail-user', 'mail', 'folders'], queryFn: listFolders })
  const identities = useQuery({
    queryKey: ['mail-user', 'mail', 'identities'],
    queryFn: listIdentities,
  })
  const [chosenFolder, setChosenFolder] = useState<string | null>(null)
  const [search, setSearch] = useState('')
  const query = useDeferredValue(search)
  const [page, setPage] = useState(0)
  const [selected, setSelected] = useState<string | null>(null)
  const [remoteFor, setRemoteFor] = useState<string | null>(null)
  const [showThread, setShowThread] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [composer, setComposer] = useState<{ initial: Compose; draftId?: string } | null>(null)
  const [editingFolder, setEditingFolder] = useState<Folder | null | undefined>(undefined)
  const [confirm, setConfirm] = useState<'message' | 'folder' | null>(null)
  const [destination, setDestination] = useState('')
  const [filing, setFiling] = useState<'move' | 'copy' | null>(null)
  const [collapsedFolders, setCollapsedFolders] = useState<ReadonlySet<string>>(new Set())
  // A changed default applies once; later manual folder choices remain authoritative.
  // Page-size changes reset pagination without overriding the chosen folder.
  if (appliedDefaults.perPage !== perPage || appliedDefaults.defaultFolder !== defaultFolder) {
    setAppliedDefaults({ perPage, defaultFolder })
    setPage(0)
    setSelected(null)
    setShowThread(false)
    setRemoteFor(null)
    if (appliedDefaults.defaultFolder !== defaultFolder) setChosenFolder(null)
  }
  const folderId =
    chosenFolder ??
    (
      folders.data?.find((folder) => folder.id === defaultFolder) ??
      folders.data?.find((folder) => folder.role === 'inbox') ??
      folders.data?.[0]
    )?.id
  // Folder navigation stays available while a deletion is pending; only a completed
  // removal of the folder that is still active may clear the reader state.
  const activeFolder = useRef(folderId)
  useEffect(() => {
    activeFolder.current = folderId
  }, [folderId])
  const folder = folders.data?.find((folder) => folder.id === folderId)
  const forest = useMemo(
    () => buildFolderForest(localizedFolders(folders.data ?? [], t)),
    [folders.data, t],
  )
  // A collapsed branch stays collapsed across a refetch, but the chosen folder and
  // its ancestors are always kept open so the anchor and its children stay visible.
  const collapsedIds = useMemo(() => {
    if (collapsedFolders.size === 0) return collapsedFolders
    const anchor = folderId ? forest.byId.get(folderId) : undefined
    const keepVisible = new Set<string>(anchor ? [...anchor.ancestors, anchor.folder.id] : [])
    if (![...collapsedFolders].some((id) => keepVisible.has(id))) return collapsedFolders
    const next = new Set<string>()
    for (const id of collapsedFolders) if (!keepVisible.has(id)) next.add(id)
    return next
  }, [collapsedFolders, forest, folderId])
  const messages = useQuery({
    queryKey: ['mail-user', 'mail', 'messages', folderId, query, page, perPage],
    queryFn: () =>
      listMessages({ folder: folderId, q: query || undefined, page, per_page: perPage }),
    enabled: !!folderId,
  })
  const message = useQuery({
    queryKey: ['mail-user', 'mail', 'message', selected, remoteFor === selected],
    queryFn: () => getMessage(selected!, remoteFor === selected),
    enabled: selected !== null,
  })
  const thread = useQuery({
    queryKey: ['mail-user', 'mail', 'thread', message.data?.thread_id],
    queryFn: () => getThread(message.data!.thread_id),
    enabled: showThread && !!message.data?.thread_id,
  })
  const refresh = useCallback(() => {
    void client.invalidateQueries({
      queryKey: ['mail-user', 'mail'],
      predicate: (query) => query.queryKey[2] !== 'identities',
    })
  }, [client])

  function selectFolder(id: string) {
    setChosenFolder(id)
    setSelected(null)
    setPage(0)
    setShowThread(false)
    setRemoteFor(null)
    setDestination('')
    setError(null)
  }
  function toggleFolder(id: string) {
    setCollapsedFolders((current) => {
      const next = new Set(current)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }
  function selectMessage(id: string) {
    setSelected(id)
    setRemoteFor(null)
    setShowThread(false)
    setError(null)
    setDestination('')
    setFiling(null)
  }

  async function mutate(body: MessageChange) {
    if (!selected || busy) return false
    setBusy(true)
    setError(null)
    try {
      await changeMessage(selected, body)
      refresh()
      if (['move', 'archive', 'junk', 'trash', 'delete'].includes(body.action))
        setSelected((current) => (current === selected ? null : current))
      return true
    } catch (cause) {
      setError(formatError(cause))
      return false
    } finally {
      setBusy(false)
      setConfirm(null)
    }
  }

  async function startCompose(mode: 'new' | 'reply' | 'all' | 'forward' | 'draft') {
    if (busy) return
    const identity = identities.data?.[0]
    if (!identity) {
      setError(t('personalMail.noIdentity'))
      return
    }
    setBusy(true)
    setError(null)
    try {
      let initial: Compose = {
        identity_id: identity.id,
        to: [],
        cc: [],
        bcc: [],
        subject: '',
        text: '',
        html: null,
        attachments: [],
        reply_to_message: null,
      }
      if (selected && (mode === 'reply' || mode === 'all'))
        initial = await replyMessage(selected, mode === 'all')
      if (selected && mode === 'draft') initial = await getDraft(selected)
      // Forward through the native API so the raw HTML and every attachment survive;
      // the server starts the message with blank recipients and its own identity.
      if (selected && mode === 'forward') initial = await forwardMessage(selected)
      setComposer({ initial, draftId: mode === 'draft' ? (selected ?? undefined) : undefined })
    } catch (cause) {
      setError(formatError(cause))
    } finally {
      setBusy(false)
    }
  }

  async function removeFolder() {
    if (!folderId || busy) return
    const removing = folderId
    setBusy(true)
    try {
      await deleteFolder(removing)
      if (activeFolder.current === removing) {
        setChosenFolder(null)
        setSelected(null)
        setPage(0)
        setSearch('')
        setDestination('')
        setShowThread(false)
        setRemoteFor(null)
      }
      refresh()
    } catch (cause) {
      setError(formatError(cause))
    } finally {
      setBusy(false)
      setConfirm(null)
    }
  }

  const current = message.data
  return (
    <div className="flex flex-col gap-4">
      <header className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold">{t('personalMail.title')}</h1>
        <Button
          disabled={busy || !identities.data?.length}
          onClick={() => void startCompose('new')}
        >
          <Plus aria-hidden className="size-4" />
          {t('personalMail.compose')}
        </Button>
      </header>
      {error && !filing && confirm === null ? (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      ) : null}
      <MailLayout
        folders={
          <nav aria-label={t('mail.folders')} className="flex min-w-0 flex-col gap-2">
            {folders.isLoading ? (
              <LoadingState rows={4} />
            ) : folders.isError ? (
              <ErrorState error={folders.error} onRetry={() => void folders.refetch()} />
            ) : (
              <>
                <div className="lg:hidden">
                  <Select value={folderId} onValueChange={selectFolder}>
                    <SelectTrigger aria-label={t('mail.folders')} className="w-full min-w-0">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {forest.nodes.map((node) => (
                        <SelectItem key={node.folder.id} value={node.folder.id}>
                          {folderPathLabel(node)} ({node.folder.unread})
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <ul className="hidden min-w-0 flex-col gap-1 overflow-x-auto lg:flex">
                  {forest.roots.map((node) => (
                    <FolderBranch
                      key={node.folder.id}
                      node={node}
                      selectedId={folderId}
                      collapsedIds={collapsedIds}
                      onToggle={toggleFolder}
                      onSelect={selectFolder}
                    />
                  ))}
                </ul>
              </>
            )}
            <Button variant="outline" size="sm" onClick={() => setEditingFolder(null)}>
              <Plus aria-hidden className="size-4" />
              {t('personalMail.createFolder')}
            </Button>
            {folder ? (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="ghost" size="sm" disabled={busy}>
                    <Ellipsis aria-hidden className="size-4" />
                    {t('personalMail.folderActions')}
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start">
                  <DropdownMenuItem onSelect={() => setEditingFolder(folder)}>
                    {t('personalMail.renameFolder')}
                  </DropdownMenuItem>
                  {!folder.role ? (
                    <DropdownMenuItem variant="destructive" onSelect={() => setConfirm('folder')}>
                      {t('personalMail.deleteFolder')}
                    </DropdownMenuItem>
                  ) : null}
                </DropdownMenuContent>
              </DropdownMenu>
            ) : null}
          </nav>
        }
        messages={
          <section
            aria-label={t('personalMail.messageList')}
            data-density={preferences.density}
            className={`min-w-0 flex-col gap-2 ${selected ? 'hidden lg:flex' : 'flex'}`}
          >
            <SearchInput
              value={search}
              placeholder={t('mail.search')}
              onChange={(value) => {
                setSearch(value)
                setPage(0)
                setSelected(null)
              }}
            />
            {messages.isLoading ? (
              <LoadingState rows={6} />
            ) : messages.isError ? (
              <ErrorState error={messages.error} onRetry={() => void messages.refetch()} />
            ) : messages.data?.items.length ? (
              <>
                <ul className="max-h-[65dvh] overflow-y-auto rounded-md border">
                  {messages.data.items.map((item) => (
                    <li key={item.id}>
                      <button
                        type="button"
                        aria-current={selected === item.id ? 'true' : undefined}
                        onClick={() => selectMessage(item.id)}
                        className={`flex w-full flex-col border-b border-l-2 text-left text-sm transition-colors hover:bg-muted focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring ${preferences.density === 'compact' ? 'gap-0.5 px-2 py-1' : 'gap-2 p-4'} ${selected === item.id ? 'border-l-primary bg-primary/10' : 'border-l-transparent'}`}
                      >
                        <span
                          className={`flex items-center gap-2 ${item.seen ? '' : 'font-semibold'}`}
                        >
                          {item.starred ? (
                            <Star aria-hidden className="size-3 shrink-0 fill-current" />
                          ) : null}
                          <span className="truncate">{formatAddressList(item.from)}</span>
                        </span>
                        <span className="truncate">{item.subject ?? t('mail.noSubject')}</span>
                        <span className="truncate text-foreground/80">{item.preview}</span>
                        <time className="text-xs text-foreground/80">
                          {formatDateTime(item.received_at)}
                        </time>
                      </button>
                    </li>
                  ))}
                </ul>
                <Pagination
                  page={page}
                  perPage={perPage}
                  total={messages.data.total}
                  onPage={(next) => {
                    setPage(next)
                    setSelected(null)
                  }}
                />
              </>
            ) : messages.isSuccess ? (
              <EmptyState message={t('mail.noMessages')} />
            ) : null}
          </section>
        }
        reader={
          <section
            aria-label={t('personalMail.reader')}
            className={`min-w-0 flex-col gap-4 ${selected ? 'flex' : 'hidden lg:flex'}`}
          >
            {!selected ? (
              <EmptyState message={t('mail.selectMessage')} />
            ) : (
              <>
                <Button
                  variant="ghost"
                  className="self-start lg:hidden"
                  onClick={() => setSelected(null)}
                >
                  <ArrowLeft className="size-4" aria-hidden />
                  {t('common.back')}
                </Button>
                {message.isLoading ? (
                  <LoadingState rows={6} />
                ) : message.isError ? (
                  <ErrorState error={message.error} onRetry={() => void message.refetch()} />
                ) : current ? (
                  <>
                    <TooltipProvider>
                      <div
                        role="group"
                        className="flex flex-wrap items-center gap-1 rounded-md border bg-muted/30 p-1"
                        aria-label={t('personalMail.messageActions')}
                      >
                        <Button
                          size="sm"
                          variant="outline"
                          disabled={busy}
                          onClick={() =>
                            void startCompose(folder?.role === 'drafts' ? 'draft' : 'reply')
                          }
                        >
                          <Reply aria-hidden className="size-4" />
                          {t(
                            folder?.role === 'drafts'
                              ? 'personalMail.editDraft'
                              : 'personalMail.reply',
                          )}
                        </Button>
                        <MailAction
                          label={t('personalMail.all')}
                          disabled={busy}
                          onClick={() => void startCompose('all')}
                        >
                          <ReplyAll aria-hidden className="size-4" />
                        </MailAction>
                        <MailAction
                          label={t('personalMail.forward')}
                          disabled={busy}
                          onClick={() => void startCompose('forward')}
                        >
                          <Forward aria-hidden className="size-4" />
                        </MailAction>
                        <span aria-hidden className="mx-1 h-5 w-px bg-border" />
                        <MailAction
                          label={t(
                            current.seen ? 'personalMail.markUnread' : 'personalMail.markRead',
                          )}
                          disabled={busy}
                          onClick={() => void mutate({ action: current.seen ? 'unseen' : 'seen' })}
                        >
                          {current.seen ? (
                            <Mail aria-hidden className="size-4" />
                          ) : (
                            <MailOpen aria-hidden className="size-4" />
                          )}
                        </MailAction>
                        <MailAction
                          label={t(current.starred ? 'personalMail.unstar' : 'personalMail.star')}
                          aria-pressed={current.starred}
                          disabled={busy}
                          onClick={() =>
                            void mutate({ action: current.starred ? 'unstar' : 'star' })
                          }
                        >
                          <Star
                            aria-hidden
                            className={`size-4 ${current.starred ? 'fill-current' : ''}`}
                          />
                        </MailAction>
                        <MailAction
                          label={t('personalMail.archive')}
                          disabled={busy || !folders.data?.some((item) => item.role === 'archive')}
                          onClick={() => void mutate({ action: 'archive' })}
                        >
                          <Archive aria-hidden className="size-4" />
                        </MailAction>
                        <MailAction
                          label={t('personalMail.trash')}
                          disabled={busy || !folders.data?.some((item) => item.role === 'trash')}
                          onClick={() => void mutate({ action: 'trash' })}
                        >
                          <Trash2 aria-hidden className="size-4" />
                        </MailAction>
                        <DropdownMenu>
                          <DropdownMenuTrigger asChild>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              disabled={busy}
                              aria-label={t('personalMail.moreActions')}
                              title={t('personalMail.moreActions')}
                            >
                              <Ellipsis aria-hidden className="size-4" />
                            </Button>
                          </DropdownMenuTrigger>
                          <DropdownMenuContent align="end">
                            <DropdownMenuItem
                              onSelect={() => {
                                setDestination('')
                                setFiling('move')
                              }}
                            >
                              <FolderInput aria-hidden />
                              {t('personalMail.move')}
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              onSelect={() => {
                                setDestination('')
                                setFiling('copy')
                              }}
                            >
                              <Copy aria-hidden />
                              {t('personalMail.copy')}
                            </DropdownMenuItem>
                            <DropdownMenuItem onSelect={() => setShowThread(!showThread)}>
                              <MessageSquare aria-hidden />
                              {t(
                                showThread ? 'personalMail.hideThread' : 'personalMail.showThread',
                              )}
                            </DropdownMenuItem>
                            <DropdownMenuSeparator />
                            <DropdownMenuItem
                              disabled={!folders.data?.some((item) => item.role === 'junk')}
                              onSelect={() => void mutate({ action: 'junk' })}
                            >
                              <ShieldAlert aria-hidden />
                              {t('personalMail.junk')}
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              variant="destructive"
                              onSelect={() => setConfirm('message')}
                            >
                              <Trash2 aria-hidden />
                              {t('personalMail.deleteForever')}
                            </DropdownMenuItem>
                          </DropdownMenuContent>
                        </DropdownMenu>
                      </div>
                    </TooltipProvider>
                    {!showThread && current.html_body && remoteFor !== selected ? (
                      <div className="flex flex-wrap items-center gap-2 rounded-md bg-muted px-3 py-2 text-xs text-muted-foreground">
                        <span className="min-w-0 flex-1">{t('personalMail.remoteImagesHint')}</span>
                        <Button variant="outline" size="sm" onClick={() => setRemoteFor(selected)}>
                          {t('personalMail.loadRemote')}
                        </Button>
                      </div>
                    ) : null}
                    {showThread ? (
                      thread.isLoading ? (
                        <LoadingState rows={6} />
                      ) : thread.isError ? (
                        <ErrorState error={thread.error} onRetry={() => void thread.refetch()} />
                      ) : (
                        <div className="flex flex-col gap-6">
                          {thread.data?.map((item) => (
                            <MailBody key={item.id} message={item} remote={false} />
                          ))}
                        </div>
                      )
                    ) : (
                      <MailBody message={current} remote={remoteFor === selected} />
                    )}
                  </>
                ) : null}
              </>
            )}
          </section>
        }
      />
      <Dialog
        open={filing !== null && selected !== null}
        onOpenChange={(open) => {
          if (!open && !busy) setFiling(null)
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              {t(filing === 'copy' ? 'personalMail.copy' : 'personalMail.move')}
            </DialogTitle>
            <DialogDescription>{t('personalMail.chooseFolder')}</DialogDescription>
          </DialogHeader>
          <Select value={destination || undefined} onValueChange={setDestination} disabled={busy}>
            <SelectTrigger className="w-full" aria-label={t('personalMail.destination')}>
              <SelectValue placeholder={t('personalMail.destination')} />
            </SelectTrigger>
            <SelectContent>
              {forest.nodes.map((node) => (
                <SelectItem key={node.folder.id} value={node.folder.id}>
                  {folderPathLabel(node)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          ) : null}
          <DialogFooter>
            <Button variant="outline" disabled={busy} onClick={() => setFiling(null)}>
              {t('common.cancel')}
            </Button>
            <Button
              disabled={busy || !destination}
              onClick={() => {
                if (filing)
                  void mutate({ action: filing, folder_id: destination }).then((saved) => {
                    if (saved) setFiling(null)
                  })
              }}
            >
              {t(filing === 'copy' ? 'personalMail.copy' : 'personalMail.move')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      {composer ? (
        <MailComposer
          initial={composer.initial}
          draftId={composer.draftId}
          onClose={() => setComposer(null)}
          onSaved={refresh}
        />
      ) : null}
      {editingFolder !== undefined ? (
        <FolderDialog
          folder={editingFolder}
          parents={forest.nodes}
          defaultParentId={folderId ?? null}
          onClose={() => setEditingFolder(undefined)}
          onSaved={refresh}
        />
      ) : null}
      <AlertDialog
        open={confirm !== null}
        onOpenChange={(open) => {
          if (!open && !busy) setConfirm(null)
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t(confirm === 'folder' ? 'personalMail.deleteFolder' : 'personalMail.deleteForever')}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t(
                confirm === 'folder'
                  ? 'personalMail.deleteFolderWarning'
                  : 'personalMail.deleteWarning',
              )}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={busy}
              onClick={(event) => {
                event.preventDefault()
                if (confirm === 'folder') void removeFolder()
                else void mutate({ action: 'delete' })
              }}
            >
              {t('common.delete')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
}
