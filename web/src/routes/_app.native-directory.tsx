import { useCallback, useId, useRef, useState } from 'react'

import { createFileRoute } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { toast } from 'sonner'

import type {
  BookingMode,
  GroupSummary,
  ResourceKind,
  ResourceSummary,
  TableQuery,
} from '@/api/endpoints'
import {
  meQuery,
  useDomains,
  useNativeDirectoryMutations,
  useNativeGroup,
  useNativeGroups,
  useNativeResources,
} from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
import { OAuthClientsTab, RolesTab } from '@/components/native-privileged'
import { Pagination } from '@/components/pagination'
import { RemoteTableBody, TableColumnHead, TableToolbar } from '@/components/table/controls'
import { TableScroll } from '@/components/table-scroll'
import { currentTablePage, useRemoteTable } from '@/components/table/remote-table'
import type { ColumnDef } from '@/components/table/types'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Table, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@piping-space/ui'
import { useI18n } from '@/i18n/provider'
import { tableSearch } from '@/lib/search-params'
import { pageSize } from '@/lib/pagination'

const TABS = ['groups', 'resources', 'roles', 'oauth'] as const

export const Route = createFileRoute('/_app/native-directory')({
  validateSearch: (search) => ({
    ...tableSearch(search),
    tab: TABS.find((tab) => tab === search.tab),
  }),
  component: NativeDirectoryPage,
})

type DirectoryTabProps = {
  canManage: boolean
  search: TableQuery
  onSearch: (next: TableQuery) => void
}
type GroupDialog = { kind: 'create' } | { kind: 'edit'; row: GroupSummary } | null
type ResourceDialog = { kind: 'create' } | { kind: 'edit'; row: ResourceSummary } | null
type DeleteTarget =
  { kind: 'group'; row: GroupSummary } | { kind: 'resource'; row: ResourceSummary }

function parseAliases(value: string): string[] {
  return value
    .split(',')
    .map((alias) => alias.trim())
    .filter(Boolean)
}

function sameAddresses(left: string[], right: string[]): boolean {
  const normalize = (values: string[]) =>
    values
      .map((value) => value.trim().toLowerCase())
      .filter(Boolean)
      .sort()
  return normalize(left).join('\n') === normalize(right).join('\n')
}

function NativeDirectoryPage() {
  const { t } = useI18n()
  const me = useQuery(meQuery)
  const { tab = 'groups', ...search } = Route.useSearch()
  const navigate = Route.useNavigate()
  const canManage = me.data?.can_manage ?? false
  const canManageMembers = canManage && me.data?.can_read_mail === true
  const canViewServer = me.data?.can_view_server ?? false
  const tabs = canViewServer ? TABS : (['groups', 'resources'] as const)
  const active = tabs.find((entry) => entry === tab) ?? 'groups'
  const visibleSearch: TableQuery = active === tab ? search : {}
  const onSearch = (next: TableQuery) =>
    void navigate({ search: { ...next, tab: active === 'groups' ? undefined : active } })
  const onTabChange = (value: string) => {
    const next = tabs.find((entry) => entry === value)
    if (!next || next === active) return
    void navigate({ search: { tab: next === 'groups' ? undefined : next } })
  }

  return (
    <div className="flex h-full min-h-0 min-w-0 flex-col gap-4">
      <h1 className="text-lg font-semibold tracking-tight">{t('nativeDirectory.title')}</h1>
      <Tabs
        activationMode="manual"
        value={active}
        onValueChange={onTabChange}
        className="min-h-0 flex-1"
      >
        <TabsList aria-label={t('nativeDirectory.title')}>
          {tabs.map((value) => (
            <TabsTrigger key={value} value={value}>
              {t(`nativeDirectory.${value}`)}
            </TabsTrigger>
          ))}
        </TabsList>
        {tabs.map((value) => (
          <TabsContent
            key={value}
            value={value}
            className="flex min-h-0 min-w-0 flex-col gap-4 data-[state=inactive]:hidden"
          >
            {value === 'groups' ? (
              <GroupsTab
                canManage={canManage}
                canManageMembers={canManageMembers}
                search={visibleSearch}
                onSearch={onSearch}
              />
            ) : value === 'resources' ? (
              <ResourcesTab
                canManage={canManage}
                canManageMembers={canManageMembers}
                search={visibleSearch}
                onSearch={onSearch}
              />
            ) : value === 'roles' ? (
              <RolesTab search={visibleSearch} onSearch={onSearch} />
            ) : (
              <OAuthClientsTab search={visibleSearch} onSearch={onSearch} />
            )}
          </TabsContent>
        ))}
      </Tabs>
    </div>
  )
}

function GroupsTab({
  canManage,
  canManageMembers,
  search,
  onSearch,
}: DirectoryTabProps & { canManageMembers: boolean }) {
  const { t } = useI18n()
  const page = search.page ?? 0
  const perPage = pageSize(search.per_page)
  const groups = useNativeGroups({ ...search, page, per_page: perPage })
  const data = currentTablePage(groups)
  const items = data?.items ?? []
  const [dialog, setDialog] = useState<GroupDialog>(null)
  const [deleting, setDeleting] = useState<GroupSummary | null>(null)
  const [memberGroup, setMemberGroup] = useState<GroupSummary | null>(null)
  const memberTrigger = useRef<HTMLButtonElement>(null)
  const columns: ColumnDef<GroupSummary>[] = [
    { id: 'email', header: t('nativeDirectory.email') },
    {
      id: 'description',
      header: t('nativeDirectory.description'),
      className: 'hidden md:table-cell',
    },
    { id: 'members', header: t('nativeDirectory.members'), dataType: 'number' },
    {
      id: 'aliases',
      header: t('nativeDirectory.aliases'),
      className: 'hidden lg:table-cell',
    },
    { id: 'domain', header: t('nativeDirectory.domain'), className: 'hidden xl:table-cell' },
  ]
  const controls = useRemoteTable<GroupSummary>('native-groups', columns, search, onSearch)

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <TableToolbar controls={controls} />
        <Button size="sm" disabled={!canManage} onClick={() => setDialog({ kind: 'create' })}>
          <Plus className="size-4" aria-hidden />
          {t('nativeDirectory.newGroup')}
        </Button>
      </div>
      <TableScroll label={t('nativeDirectory.groupTableRegion')}>
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-background [&_th]:bg-background">
            <TableRow>
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
              <TableHead className="w-24" />
            </TableRow>
          </TableHeader>
          <RemoteTableBody query={groups} columns={6} empty={!items.length}>
            {items.map((group) => (
              <TableRow key={group.id}>
                <TableCell className="font-medium">{group.email}</TableCell>
                <TableCell className="hidden max-w-64 truncate md:table-cell">
                  {group.description || <span className="text-muted-foreground">—</span>}
                </TableCell>
                <TableCell className="tabular-nums">
                  <Button
                    variant="link"
                    size="sm"
                    className="min-h-11 min-w-11 underline sm:min-h-0 sm:min-w-0"
                    aria-label={t('nativeDirectory.viewMembers', {
                      group: group.email,
                      count: group.member_count,
                    })}
                    onClick={(event) => {
                      memberTrigger.current = event.currentTarget
                      setMemberGroup(group)
                    }}
                  >
                    {group.member_count}
                  </Button>
                </TableCell>
                <TableCell className="hidden lg:table-cell">
                  {group.aliases.length > 0 ? (
                    <span className="tabular-nums">{group.aliases.length}</span>
                  ) : (
                    <span className="text-muted-foreground">—</span>
                  )}
                </TableCell>
                <TableCell className="hidden xl:table-cell">{group.domain}</TableCell>
                <TableCell className="text-right">
                  {canManage ? (
                    <>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`${t('common.edit')} ${group.email}`}
                        onClick={() => setDialog({ kind: 'edit', row: group })}
                      >
                        <Pencil className="size-4" aria-hidden />
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`${t('common.delete')} ${group.email}`}
                        onClick={() => setDeleting(group)}
                      >
                        <Trash2 className="size-4" aria-hidden />
                      </Button>
                    </>
                  ) : null}
                </TableCell>
              </TableRow>
            ))}
          </RemoteTableBody>
        </Table>
      </TableScroll>
      {data ? (
        <Pagination
          page={page}
          perPage={perPage}
          onPerPage={(size) => onSearch({ ...search, page: undefined, per_page: size })}
          total={data.total}
          onPage={(next) => onSearch({ ...search, page: next || undefined })}
        />
      ) : null}
      {dialog ? (
        <GroupDialogForm state={dialog} onOpenChange={(open) => !open && setDialog(null)} />
      ) : null}
      {memberGroup ? (
        <GroupMembersDialog
          group={memberGroup}
          canManage={canManageMembers}
          close={() => setMemberGroup(null)}
          restoreFocus={() => memberTrigger.current?.focus()}
        />
      ) : null}
      {deleting ? (
        <DeleteDialog
          target={{ kind: 'group', row: deleting }}
          onOpenChange={(open) => !open && setDeleting(null)}
        />
      ) : null}
    </>
  )
}

function GroupMembersDialog({
  group,
  canManage,
  close,
  restoreFocus,
}: {
  group: GroupSummary
  canManage: boolean
  close: () => void
  restoreFocus: () => void
}) {
  const { t, formatError } = useI18n()
  const detail = useNativeGroup(group.id)
  const { updateGroupMember } = useNativeDirectoryMutations()
  const [email, setEmail] = useState('')
  const [remove, setRemove] = useState<string | null>(null)
  const emailField = useId()
  const heading = useRef<HTMLHeadingElement>(null)
  const removeTrigger = useRef<HTMLButtonElement>(null)
  const groupEmail = detail.data?.email ?? group.email
  const members = detail.data?.members ?? []
  const busy = updateGroupMember.isPending || detail.isFetching
  const target = email.trim().toLowerCase()
  const cancelRemove = useCallback((button: HTMLButtonElement | null) => button?.focus(), [])

  function change(member: boolean, address: string) {
    if (
      !canManage ||
      !detail.isSuccess ||
      busy ||
      !address ||
      members.includes(address) === member
    ) {
      return
    }
    updateGroupMember.mutate(
      { id: group.id, body: { group_email: groupEmail, email: address, member } },
      {
        onSuccess: () => {
          setRemove(null)
          if (member) setEmail('')
          heading.current?.focus()
          toast.success(t('nativeDirectory.saved'))
        },
      },
    )
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !updateGroupMember.isPending && close()}>
      <DialogContent
        showCloseButton={false}
        className="max-h-[85dvh] overflow-y-auto sm:max-w-lg"
        onOpenAutoFocus={(event) => {
          event.preventDefault()
          heading.current?.focus()
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          restoreFocus()
        }}
      >
        <DialogHeader>
          <DialogTitle ref={heading} tabIndex={-1} className="break-all">
            {t('nativeDirectory.membersOf', { group: groupEmail })}
          </DialogTitle>
          <DialogDescription>{t('nativeDirectory.membersDescription')}</DialogDescription>
        </DialogHeader>
        {detail.isPending ? <LoadingState rows={2} /> : null}
        {detail.isError ? (
          <ErrorState
            error={detail.error}
            onRetry={() => void detail.refetch()}
            retrying={detail.isFetching}
          />
        ) : null}
        {detail.isSuccess && members.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t('nativeDirectory.noMembers')}</p>
        ) : null}
        {detail.isSuccess && members.length > 0 ? (
          <ul className="divide-y rounded-md border">
            {members.map((address) => (
              <li key={address} className="flex items-center justify-between gap-2 px-3 py-1.5">
                <span className="min-w-0 break-all text-sm">{address}</span>
                {canManage ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="min-h-11 sm:min-h-0"
                    aria-label={t('nativeDirectory.removeMemberName', { email: address })}
                    disabled={busy}
                    onClick={(event) => {
                      removeTrigger.current = event.currentTarget
                      updateGroupMember.reset()
                      setRemove(address)
                    }}
                  >
                    {t('nativeDirectory.removeMember')}
                  </Button>
                ) : null}
              </li>
            ))}
          </ul>
        ) : null}
        {canManage && detail.isSuccess ? (
          remove && members.includes(remove) ? (
            <div key={remove} className="space-y-2">
              <p className="break-all text-sm">
                {t('nativeDirectory.removeMemberConfirm', { email: remove })}
              </p>
              <div className="flex flex-wrap justify-end gap-2">
                <Button
                  ref={cancelRemove}
                  type="button"
                  variant="outline"
                  className="min-h-11 sm:min-h-0"
                  disabled={updateGroupMember.isPending}
                  onClick={() => {
                    updateGroupMember.reset()
                    setRemove(null)
                    removeTrigger.current?.focus()
                  }}
                >
                  {t('common.cancel')}
                </Button>
                <Button
                  variant="destructive"
                  className="min-h-11 sm:min-h-0"
                  disabled={busy}
                  onClick={() => change(false, remove)}
                >
                  {updateGroupMember.isPending
                    ? t('common.saving')
                    : t('nativeDirectory.removeMember')}
                </Button>
              </div>
            </div>
          ) : (
            <form
              className="space-y-2"
              onSubmit={(event) => {
                event.preventDefault()
                change(true, target)
              }}
            >
              <Label htmlFor={emailField}>{t('nativeDirectory.memberAddress')}</Label>
              <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
                <Input
                  id={emailField}
                  className="min-h-11 min-w-0 flex-1 sm:min-h-0"
                  type="email"
                  value={email}
                  required
                  disabled={updateGroupMember.isPending}
                  onChange={(event) => setEmail(event.target.value)}
                />
                <Button
                  type="submit"
                  className="min-h-11 sm:min-h-0"
                  disabled={busy || !target || members.includes(target)}
                >
                  {updateGroupMember.isPending
                    ? t('common.saving')
                    : t('nativeDirectory.addMember')}
                </Button>
              </div>
            </form>
          )
        ) : null}
        {updateGroupMember.isError ? (
          <p role="alert" className="text-sm text-destructive">
            {formatError(updateGroupMember.error)}
          </p>
        ) : null}
        <DialogFooter>
          <Button
            variant="outline"
            className="min-h-11 sm:min-h-0"
            disabled={updateGroupMember.isPending}
            onClick={close}
          >
            {t('common.close')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function ResourcesTab({
  canManage,
  canManageMembers,
  search,
  onSearch,
}: DirectoryTabProps & { canManageMembers: boolean }) {
  const { t } = useI18n()
  const page = search.page ?? 0
  const perPage = pageSize(search.per_page)
  const resources = useNativeResources({ ...search, page, per_page: perPage })
  const data = currentTablePage(resources)
  const items = data?.items ?? []
  const [dialog, setDialog] = useState<ResourceDialog>(null)
  const [deleting, setDeleting] = useState<ResourceSummary | null>(null)
  const kindLabel = (kind: string) =>
    t(kind === 'room' ? 'nativeDirectory.kindRoom' : 'nativeDirectory.kindEquipment')
  const bookingLabel = (booking: string) =>
    t(booking === 'manual' ? 'nativeDirectory.bookingManual' : 'nativeDirectory.bookingAutomatic')
  const columns: ColumnDef<ResourceSummary>[] = [
    { id: 'email', header: t('nativeDirectory.email') },
    {
      id: 'description',
      header: t('nativeDirectory.description'),
      className: 'hidden md:table-cell',
    },
    { id: 'kind', header: t('nativeDirectory.kind'), filterLabel: kindLabel },
    { id: 'capacity', header: t('nativeDirectory.capacity'), dataType: 'number' },
    {
      id: 'location',
      header: t('nativeDirectory.location'),
      className: 'hidden lg:table-cell',
    },
    { id: 'booking', header: t('nativeDirectory.booking'), filterLabel: bookingLabel },
    { id: 'domain', header: t('nativeDirectory.domain'), className: 'hidden xl:table-cell' },
  ]
  const controls = useRemoteTable<ResourceSummary>('native-resources', columns, search, onSearch)

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <TableToolbar controls={controls} />
        <Button size="sm" disabled={!canManage} onClick={() => setDialog({ kind: 'create' })}>
          <Plus className="size-4" aria-hidden />
          {t('nativeDirectory.newResource')}
        </Button>
      </div>
      <TableScroll label={t('nativeDirectory.resourceTableRegion')}>
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-background [&_th]:bg-background">
            <TableRow>
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
              <TableHead className="w-24" />
            </TableRow>
          </TableHeader>
          <RemoteTableBody query={resources} columns={8} empty={!items.length}>
            {items.map((resource) => (
              <TableRow key={resource.id}>
                <TableCell className="font-medium">{resource.email}</TableCell>
                <TableCell className="hidden max-w-64 truncate md:table-cell">
                  {resource.description || <span className="text-muted-foreground">—</span>}
                </TableCell>
                <TableCell>{kindLabel(resource.kind)}</TableCell>
                <TableCell className="tabular-nums">
                  {resource.capacity ?? <span className="text-muted-foreground">—</span>}
                </TableCell>
                <TableCell className="hidden lg:table-cell">
                  {resource.location || <span className="text-muted-foreground">—</span>}
                </TableCell>
                <TableCell>{bookingLabel(resource.booking)}</TableCell>
                <TableCell className="hidden xl:table-cell">{resource.domain}</TableCell>
                <TableCell className="text-right">
                  {canManage ? (
                    <>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`${t('common.edit')} ${resource.email}`}
                        onClick={() => setDialog({ kind: 'edit', row: resource })}
                      >
                        <Pencil className="size-4" aria-hidden />
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`${t('common.delete')} ${resource.email}`}
                        onClick={() => setDeleting(resource)}
                      >
                        <Trash2 className="size-4" aria-hidden />
                      </Button>
                    </>
                  ) : null}
                </TableCell>
              </TableRow>
            ))}
          </RemoteTableBody>
        </Table>
      </TableScroll>
      {data ? (
        <Pagination
          page={page}
          perPage={perPage}
          onPerPage={(size) => onSearch({ ...search, page: undefined, per_page: size })}
          total={data.total}
          onPage={(next) => onSearch({ ...search, page: next || undefined })}
        />
      ) : null}
      {dialog ? (
        <ResourceDialogForm
          state={dialog}
          canManageDelegates={canManageMembers}
          onOpenChange={(open) => !open && setDialog(null)}
        />
      ) : null}
      {deleting ? (
        <DeleteDialog
          target={{ kind: 'resource', row: deleting }}
          onOpenChange={(open) => !open && setDeleting(null)}
        />
      ) : null}
    </>
  )
}

function GroupDialogForm({
  state,
  onOpenChange,
}: {
  state: GroupDialog
  onOpenChange: (open: boolean) => void
}) {
  const { t, formatError } = useI18n()
  const domains = useDomains()
  const { createGroup, updateGroup } = useNativeDirectoryMutations()
  const editing = state?.kind === 'edit' ? state.row : null
  const [localPart, setLocalPart] = useState('')
  const [domain, setDomain] = useState('')
  const [description, setDescription] = useState(editing?.description ?? '')
  const [aliases, setAliases] = useState(editing?.aliases.join(', ') ?? '')
  const open = state !== null
  const pending = createGroup.isPending || updateGroup.isPending
  const error = createGroup.error ?? updateGroup.error

  function reset() {
    setLocalPart('')
    setDomain('')
    setDescription('')
    setAliases('')
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(value) => {
        onOpenChange(value)
        if (!value) reset()
      }}
    >
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>
            {editing ? t('nativeDirectory.editGroupTitle') : t('nativeDirectory.createGroupTitle')}
          </DialogTitle>
          <DialogDescription>{t('nativeDirectory.createGroupDescription')}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault()
            if (editing) {
              const nextAliases = parseAliases(aliases)
              const aliasesChanged = !sameAddresses(nextAliases, editing.aliases)
              updateGroup.mutate(
                {
                  id: editing.id,
                  body: {
                    description,
                    ...(aliasesChanged
                      ? { aliases: nextAliases, expected_aliases: editing.aliases }
                      : {}),
                  },
                },
                {
                  onSuccess: () => {
                    toast.success(t('nativeDirectory.saved'))
                    onOpenChange(false)
                  },
                },
              )
              return
            }
            const email = domain ? `${localPart}@${domain}` : localPart
            createGroup.mutate(
              { email, description: description || null },
              {
                onSuccess: () => {
                  toast.success(t('nativeDirectory.created'))
                  onOpenChange(false)
                  reset()
                },
              },
            )
          }}
        >
          {editing ? (
            <p className="text-sm">
              <span className="text-muted-foreground">{t('nativeDirectory.email')}: </span>
              {editing.email}
            </p>
          ) : (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-group-address">{t('nativeDirectory.email')}</Label>
              <div className="flex gap-2">
                <Input
                  id="native-group-address"
                  value={localPart}
                  onChange={(event) => setLocalPart(event.target.value)}
                  placeholder="support"
                  required
                />
                <Select value={domain} onValueChange={setDomain} required>
                  <SelectTrigger className="w-40" aria-label={t('nativeDirectory.domain')}>
                    <SelectValue placeholder={t('nativeDirectory.domain')} />
                  </SelectTrigger>
                  <SelectContent>
                    {(domains.data ?? []).map((item) => (
                      <SelectItem key={item.id} value={item.name}>
                        {item.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>
          )}
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="native-group-description">{t('nativeDirectory.description')}</Label>
            <Input
              id="native-group-description"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </div>
          {editing ? (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-group-aliases">{t('nativeDirectory.aliases')}</Label>
              <Input
                id="native-group-aliases"
                value={aliases}
                onChange={(event) => setAliases(event.target.value)}
                placeholder="help@example.org"
              />
              <p className="text-xs text-muted-foreground">
                {t('nativeDirectory.aliasesHint')}
              </p>
            </div>
          ) : null}
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(error)}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={pending || (!editing && (!domain || !localPart))}>
              {editing ? t('common.save') : t('common.create')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function ResourceDialogForm({
  state,
  canManageDelegates,
  onOpenChange,
}: {
  state: ResourceDialog
  canManageDelegates: boolean
  onOpenChange: (open: boolean) => void
}) {
  const { t, formatError } = useI18n()
  const domains = useDomains()
  const { createResource, updateResource } = useNativeDirectoryMutations()
  const editing = state?.kind === 'edit' ? state.row : null
  const [localPart, setLocalPart] = useState('')
  const [domain, setDomain] = useState('')
  const [description, setDescription] = useState(editing?.description ?? '')
  const [kind, setKind] = useState<ResourceKind>(editing?.kind ?? 'room')
  const [capacity, setCapacity] = useState(editing?.capacity?.toString() ?? '')
  const [location, setLocation] = useState(editing?.location ?? '')
  const [booking, setBooking] = useState<BookingMode>(editing?.booking ?? 'manual')
  const [aliases, setAliases] = useState(editing?.aliases.join(', ') ?? '')
  const [delegates, setDelegates] = useState<string[]>(editing?.delegates ?? [])
  const [delegateEmail, setDelegateEmail] = useState('')
  const open = state !== null
  const pending = createResource.isPending || updateResource.isPending
  const error = createResource.error ?? updateResource.error

  function reset() {
    setLocalPart('')
    setDomain('')
    setDescription('')
    setKind('room')
    setCapacity('')
    setLocation('')
    setBooking('manual')
    setAliases('')
    setDelegates([])
    setDelegateEmail('')
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(value) => {
        onOpenChange(value)
        if (!value) reset()
      }}
    >
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>
            {editing
              ? t('nativeDirectory.editResourceTitle')
              : t('nativeDirectory.createResourceTitle')}
          </DialogTitle>
          <DialogDescription>{t('nativeDirectory.createResourceDescription')}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault()
            const capacityValue = capacity ? Number(capacity) : null
            if (editing) {
              const nextAliases = parseAliases(aliases)
              const aliasesChanged = !sameAddresses(nextAliases, editing.aliases)
              const delegatesChanged =
                canManageDelegates && !sameAddresses(delegates, editing.delegates)
              updateResource.mutate(
                {
                  id: editing.id,
                  body: {
                    description,
                    kind,
                    capacity: capacityValue,
                    location,
                    booking,
                    ...(aliasesChanged
                      ? { aliases: nextAliases, expected_aliases: editing.aliases }
                      : {}),
                    ...(delegatesChanged
                      ? { delegates, expected_delegates: editing.delegates }
                      : {}),
                  },
                },
                {
                  onSuccess: () => {
                    toast.success(t('nativeDirectory.saved'))
                    onOpenChange(false)
                  },
                },
              )
              return
            }
            const email = domain ? `${localPart}@${domain}` : localPart
            createResource.mutate(
              {
                email,
                description: description || null,
                kind,
                capacity: capacityValue,
                location: location || null,
                booking,
              },
              {
                onSuccess: () => {
                  toast.success(t('nativeDirectory.created'))
                  onOpenChange(false)
                  reset()
                },
              },
            )
          }}
        >
          {editing ? (
            <p className="text-sm">
              <span className="text-muted-foreground">{t('nativeDirectory.email')}: </span>
              {editing.email}
            </p>
          ) : (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-resource-address">{t('nativeDirectory.email')}</Label>
              <div className="flex gap-2">
                <Input
                  id="native-resource-address"
                  value={localPart}
                  onChange={(event) => setLocalPart(event.target.value)}
                  placeholder="boardroom"
                  required
                />
                <Select value={domain} onValueChange={setDomain} required>
                  <SelectTrigger className="w-40" aria-label={t('nativeDirectory.domain')}>
                    <SelectValue placeholder={t('nativeDirectory.domain')} />
                  </SelectTrigger>
                  <SelectContent>
                    {(domains.data ?? []).map((item) => (
                      <SelectItem key={item.id} value={item.name}>
                        {item.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>
          )}
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="native-resource-description">{t('nativeDirectory.description')}</Label>
            <Input
              id="native-resource-description"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-resource-kind">{t('nativeDirectory.kind')}</Label>
              <Select value={kind} onValueChange={(value) => setKind(value as ResourceKind)}>
                <SelectTrigger id="native-resource-kind">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="room">{t('nativeDirectory.kindRoom')}</SelectItem>
                  <SelectItem value="equipment">{t('nativeDirectory.kindEquipment')}</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-resource-booking">{t('nativeDirectory.booking')}</Label>
              <Select value={booking} onValueChange={(value) => setBooking(value as BookingMode)}>
                <SelectTrigger id="native-resource-booking">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="manual">{t('nativeDirectory.bookingManual')}</SelectItem>
                  <SelectItem value="automatic">{t('nativeDirectory.bookingAutomatic')}</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-resource-capacity">{t('nativeDirectory.capacity')}</Label>
              <Input
                id="native-resource-capacity"
                type="number"
                min={0}
                value={capacity}
                onChange={(event) => setCapacity(event.target.value)}
              />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-resource-location">{t('nativeDirectory.location')}</Label>
              <Input
                id="native-resource-location"
                value={location}
                onChange={(event) => setLocation(event.target.value)}
              />
            </div>
          </div>
          {editing ? (
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="native-resource-aliases">{t('nativeDirectory.aliases')}</Label>
              <Input
                id="native-resource-aliases"
                value={aliases}
                onChange={(event) => setAliases(event.target.value)}
                placeholder="board@example.org"
              />
              <p className="text-xs text-muted-foreground">
                {t('nativeDirectory.aliasesHint')}
              </p>
            </div>
          ) : null}
          {editing && canManageDelegates ? (
            <div className="flex flex-col gap-2">
              <Label htmlFor="native-resource-delegate">{t('nativeDirectory.delegatesLabel')}</Label>
              <p className="text-xs text-muted-foreground">{t('nativeDirectory.delegatesHint')}</p>
              {delegates.length > 0 ? (
                <ul className="divide-y rounded-md border">
                  {delegates.map((address) => (
                    <li key={address} className="flex items-center justify-between gap-2 px-3 py-1.5">
                      <span className="min-w-0 break-all text-sm">{address}</span>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        onClick={() => setDelegates((current) => current.filter((item) => item !== address))}
                      >
                        {t('nativeDirectory.removeDelegate')}
                      </Button>
                    </li>
                  ))}
                </ul>
              ) : null}
              <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
                <Input
                  id="native-resource-delegate"
                  className="min-w-0 flex-1"
                  type="email"
                  value={delegateEmail}
                  onChange={(event) => setDelegateEmail(event.target.value)}
                  placeholder="alice@example.org"
                />
                <Button
                  type="button"
                  variant="outline"
                  disabled={!delegateEmail.trim() || delegates.includes(delegateEmail.trim().toLowerCase())}
                  onClick={() => {
                    const address = delegateEmail.trim().toLowerCase()
                    if (!address || delegates.includes(address)) return
                    setDelegates((current) => [...current, address])
                    setDelegateEmail('')
                  }}
                >
                  {t('nativeDirectory.addDelegate')}
                </Button>
              </div>
            </div>
          ) : null}
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(error)}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={pending || (!editing && (!domain || !localPart))}>
              {editing ? t('common.save') : t('common.create')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function DeleteDialog({
  target,
  onOpenChange,
}: {
  target: DeleteTarget | null
  onOpenChange: (open: boolean) => void
}) {
  const { t, formatError } = useI18n()
  const { removeGroup, removeResource } = useNativeDirectoryMutations()
  const [confirm, setConfirm] = useState('')
  const pending = removeGroup.isPending || removeResource.isPending
  const error = removeGroup.error ?? removeResource.error
  const email = target?.row.email ?? ''
  const matches = confirm.trim().toLowerCase() === email.toLowerCase()

  return (
    <Dialog
      open={target !== null}
      onOpenChange={(open) => {
        onOpenChange(open)
        if (!open) setConfirm('')
      }}
    >
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>
            {target?.kind === 'group'
              ? t('nativeDirectory.deleteGroupTitle')
              : t('nativeDirectory.deleteResourceTitle')}
          </DialogTitle>
          <DialogDescription>
            {t('nativeDirectory.deleteWarning')} {email}
          </DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="native-directory-confirm">{t('nativeDirectory.confirm')}</Label>
          <Input
            id="native-directory-confirm"
            value={confirm}
            onChange={(event) => setConfirm(event.target.value)}
            autoComplete="off"
          />
        </div>
        {error ? (
          <p role="alert" className="text-sm text-destructive">
            {formatError(error)}
          </p>
        ) : null}
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            {t('common.cancel')}
          </Button>
          <Button
            variant="destructive"
            disabled={pending || !matches || target === null}
            onClick={() => {
              if (!target) return
              const mutation = target.kind === 'group' ? removeGroup : removeResource
              mutation.mutate(
                { id: target.row.id, confirm },
                {
                  onSuccess: () => {
                    toast.success(t('nativeDirectory.deleted'))
                    onOpenChange(false)
                    setConfirm('')
                  },
                },
              )
            }}
          >
            {t('common.delete')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
