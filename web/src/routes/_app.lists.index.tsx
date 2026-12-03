import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { createFileRoute, Link } from '@tanstack/react-router'
import { Plus, Trash2 } from 'lucide-react'
import { toast } from 'sonner'

import { meQuery, useBulkListMutation, useDomains, useListMutations, useLists } from '@/api/queries'
import { Pagination } from '@/components/pagination'
import type { ListDetail } from '@/api/endpoints'
import {
  RemoteTableBody,
  TableColumnHead,
  TableSelectionHead,
  TableSelectionCell,
  TableToolbar,
} from '@/components/table/controls'
import { TableBulkActions } from '@/components/table-bulk-actions'
import { TableScroll } from '@/components/table-scroll'
import { currentTablePage, useRemoteTable } from '@/components/table/remote-table'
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
import { Table, TableCell, TableHeader, TableRow } from '@/components/ui/table'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { splitEntries } from '@/lib/format'
import { tableSearch, tableSelectionScope } from '@/lib/search-params'
import { useRowSelection } from '@/lib/row-selection'
import { pageSize } from '@/lib/pagination'
import { downloadCsv, generateCsv } from '@/lib/csv-export'

export const Route = createFileRoute('/_app/lists/')({
  validateSearch: tableSearch,
  component: ListsPage,
})

function CreateListDialog({
  open,
  onOpenChange,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const { t, formatError } = useI18n()
  const domains = useDomains()
  const { create } = useListMutations()
  const [localPart, setLocalPart] = useState('')
  const [domain, setDomain] = useState('')
  const [description, setDescription] = useState('')
  const [members, setMembers] = useState('')
  const [aliases, setAliases] = useState('')

  const email = domain ? `${localPart}@${domain}` : localPart

  function reset() {
    setLocalPart('')
    setDomain('')
    setDescription('')
    setMembers('')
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
          <DialogTitle>{t('lists.createTitle')}</DialogTitle>
          <DialogDescription>{t('mailboxes.createDescription')}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault()
            create.mutate(
              {
                email,
                description: description || null,
                members: splitEntries(members),
                aliases: splitEntries(aliases),
              },
              {
                onSuccess: () => {
                  toast.success(t('lists.saved'))
                  onOpenChange(false)
                  reset()
                },
              },
            )
          }}
        >
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="list-address">{t('lists.email')}</Label>
            <div className="flex gap-2">
              <Input
                id="list-address"
                value={localPart}
                onChange={(event) => setLocalPart(event.target.value)}
                placeholder="team"
                required
              />
              <Select value={domain} onValueChange={setDomain} required>
                <SelectTrigger className="w-40" aria-label={t('mailboxes.domain')}>
                  <SelectValue placeholder={t('mailboxes.domain')} />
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
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="list-description">{t('lists.description')}</Label>
            <Input
              id="list-description"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="list-members">{t('lists.membersLabel')}</Label>
            <Textarea
              id="list-members"
              rows={4}
              value={members}
              onChange={(event) => setMembers(event.target.value)}
            />
            <p className="text-xs text-muted-foreground">{t('lists.membersHint')}</p>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="list-aliases">{t('lists.aliasesLabel')}</Label>
            <Textarea
              id="list-aliases"
              rows={2}
              value={aliases}
              onChange={(event) => setAliases(event.target.value)}
            />
          </div>
          {create.isError ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(create.error)}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={create.isPending || !domain || !localPart}>
              {create.isPending ? t('common.creating') : t('common.create')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function ListsPage() {
  const { t } = useI18n()
  const search = Route.useSearch()
  const navigate = Route.useNavigate()
  const [createOpen, setCreateOpen] = useState(false)

  const page = search.page ?? 0
  const perPage = pageSize(search.per_page)
  const lists = useLists({ ...search, page, per_page: perPage })
  const me = useQuery(meQuery)
  const canManage = me.data?.can_manage ?? false
  const bulk = useBulkListMutation()
  const data = currentTablePage(lists)
  const items = data?.items ?? []
  const selection = useRowSelection(tableSelectionScope(search), items, (item) => item.id)
  const targets = selection.selectedRows.map((item) => ({
    id: item.id,
    email: item.email,
    label: item.email,
  }))
  const exportSelected = () =>
    downloadCsv(
      generateCsv(selection.selectedRows, [
        { id: 'email', header: t('lists.email') },
        { id: 'description', header: t('lists.description') },
        { id: 'member_count', header: t('lists.members') },
        { id: 'aliases', header: t('lists.aliasesLabel') },
        { id: 'domain', header: t('mailboxes.domain') },
      ]),
      'mailing-lists',
    )
  const controls = useRemoteTable<ListDetail>(
    'lists',
    [
      { id: 'email', header: t('lists.email') },
      { id: 'description', header: t('lists.description'), className: 'hidden md:table-cell' },
      { id: 'member_count', header: t('lists.members'), dataType: 'number' },
      { id: 'aliases', header: t('lists.aliasesLabel'), className: 'hidden lg:table-cell' },
      { id: 'domain', header: t('mailboxes.domain'), className: 'hidden xl:table-cell' },
    ],
    search,
    (next) => void navigate({ search: next }),
  )

  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-lg font-semibold tracking-tight">{t('lists.title')}</h1>
        <Button size="sm" disabled={!canManage} onClick={() => setCreateOpen(true)}>
          <Plus className="size-4" aria-hidden />
          {t('lists.new')}
        </Button>
      </div>

      <TableToolbar controls={controls} />
      <TableBulkActions
        targets={targets}
        pending={bulk.isPending}
        result={bulk.data ?? null}
        error={bulk.error}
        onClearSelection={selection.clear}
        onClearResult={bulk.reset}
        onExportCsv={exportSelected}
        exportLabel={t('common.exportCsv')}
        scopeHint={t('common.selectionScopeHint')}
        actions={
          canManage
            ? [
                {
                  id: 'delete',
                  label: t('common.delete'),
                  icon: Trash2,
                  variant: 'destructive',
                  confirmTitle: (count) => t('lists.bulk.deleteTitle', { count }),
                  confirmDescription: () => t('lists.bulk.deleteWarning'),
                  onExecute: (batch) => bulk.mutate(batch),
                },
              ]
            : []
        }
      />

      <TableScroll label={t('lists.tableRegion')}>
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-background [&_th]:bg-background">
            <TableRow>
              <TableSelectionHead
                selection={selection}
                disabled={bulk.isPending}
                empty={!items.length}
              />
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
            </TableRow>
          </TableHeader>
          <RemoteTableBody query={lists} columns={6} empty={!items.length}>
            {items.map((list) => (
              <TableRow key={list.id}>
                <TableSelectionCell
                  selection={selection}
                  id={list.id}
                  label={list.email}
                  disabled={bulk.isPending}
                />
                <TableCell className="font-medium">
                  <Link
                    to="/lists/$id"
                    params={{ id: list.id }}
                    className="text-primary underline-offset-4 hover:underline"
                  >
                    {list.email}
                  </Link>
                </TableCell>
                <TableCell className="hidden max-w-64 truncate md:table-cell">
                  {list.description || <span className="text-muted-foreground">—</span>}
                </TableCell>
                <TableCell className="tabular-nums">{list.member_count}</TableCell>
                <TableCell className="hidden lg:table-cell">
                  {list.aliases.length > 0 ? (
                    <span className="tabular-nums">{list.aliases.length}</span>
                  ) : (
                    <span className="text-muted-foreground">—</span>
                  )}
                </TableCell>
                <TableCell className="hidden xl:table-cell">{list.domain}</TableCell>
              </TableRow>
            ))}
          </RemoteTableBody>
        </Table>
      </TableScroll>
      {data ? (
        <Pagination
          page={page}
          perPage={perPage}
          disabled={bulk.isPending}
          onPerPage={(size) =>
            void navigate({ search: (prev) => ({ ...prev, page: undefined, per_page: size }) })
          }
          total={data.total}
          onPage={(next) =>
            void navigate({ search: (prev) => ({ ...prev, page: next || undefined }) })
          }
        />
      ) : null}

      <CreateListDialog open={createOpen} onOpenChange={setCreateOpen} />
    </div>
  )
}
