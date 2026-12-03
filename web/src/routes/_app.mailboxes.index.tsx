import { createFileRoute, Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { Lock, Plus } from 'lucide-react'

import type { AccountSummary, PageAccountSummary } from '@/api/endpoints'
import type { AddAccountsToListResult } from '@/api/queries'
import {
  meQuery,
  useAccounts,
  useAddAccountsToList,
  useBulkAccountDeleteMutation,
  useBulkAccountMutation,
  useLists,
} from '@/api/queries'
import { MailboxBulkActions } from '@/components/mailbox-bulk-actions'
import type { DeleteSelectedState, ListOption } from '@/components/mailbox-bulk-actions'
import { MailboxCreateDialog } from '@/components/mailbox-create-dialog'
import { MailboxCleanupDialog } from '@/components/mailbox-cleanup-dialog'
import { Pagination } from '@/components/pagination'
import { QuotaBar } from '@/components/quota-bar'
import {
  RemoteTableBody,
  TableColumnHead,
  TableSelectionHead,
  TableSelectionCell,
  TableToolbar,
} from '@/components/table/controls'
import { TableBulkActions } from '@/components/table-bulk-actions'
import type { TableControls } from '@/components/table/types'
import { currentTablePage, useRemoteTable } from '@/components/table/remote-table'
import { TableScroll } from '@/components/table-scroll'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Table, TableCell, TableHeader, TableRow } from '@/components/ui/table'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { useI18n } from '@/i18n/provider'
import { useRowSelection, type RowSelection } from '@/lib/row-selection'
import { downloadCsv, generateCsv } from '@/lib/csv-export'
import { tableSearch, tableSelectionScope } from '@/lib/search-params'
import { pageSize } from '@/lib/pagination'
import { formatBytes } from '@/lib/format'
import { useState } from 'react'

export const Route = createFileRoute('/_app/mailboxes/')({
  validateSearch: tableSearch,
  component: MailboxesPage,
})

function AliasesCell({ account }: { account: AccountSummary }) {
  const { t } = useI18n()
  if (account.aliases.length === 0) {
    return <span className="text-muted-foreground">{t('mailboxes.noAliases')}</span>
  }
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span className="cursor-default tabular-nums">{account.aliases.length}</span>
      </TooltipTrigger>
      <TooltipContent>
        <ul className="flex flex-col gap-0.5">
          {account.aliases.map((alias) => (
            <li key={alias}>{alias}</li>
          ))}
        </ul>
      </TooltipContent>
    </Tooltip>
  )
}

interface MailboxesTableProps {
  controls: TableControls<AccountSummary>
  data: PageAccountSummary | undefined
  query: ReturnType<typeof useAccounts>
  page: number
  onPage: (page: number) => void
  perPage: number
  onPerPage: (size: number) => void
  selection: RowSelection & { selectedRows: AccountSummary[] }
  canManage: boolean
  canManageMail: boolean
  bulk: ReturnType<typeof useBulkAccountMutation>
  deleteSelected: DeleteSelectedState
  addToList: ReturnType<typeof useAddAccountsToList>
  listOptions: ListOption[]
  listsLoading: boolean
  listsFailed: boolean
}

function MailboxesTable({
  controls,
  data,
  query,
  page,
  onPage,
  perPage,
  onPerPage,
  selection,
  canManage,
  canManageMail,
  bulk,
  deleteSelected,
  addToList,
  listOptions,
  listsLoading,
  listsFailed,
}: MailboxesTableProps) {
  const { t } = useI18n()
  const [addResult, setAddResult] = useState<AddAccountsToListResult | null>(null)
  const [cleanupTarget, setCleanupTarget] = useState<AccountSummary | null>(null)

  const items = data?.items ?? []
  const pending = bulk.isPending || addToList.isPending || deleteSelected.pending
  const exportSelected = () =>
    downloadCsv(
      generateCsv(selection.selectedRows, [
        { id: 'email', header: t('mailboxes.address') },
        { id: 'description', header: t('mailboxes.description') },
        { id: 'used_bytes', header: t('mailboxes.usage') },
        { id: 'quota_bytes', header: t('mailboxes.quota') },
        { id: 'aliases', header: t('mailboxes.aliases') },
        { id: 'domain', header: t('mailboxes.domain') },
        { id: 'locked', header: t('mailboxes.locked') },
      ]),
      'mailboxes',
    )

  const selectedTargets = selection.selectedRows.map((account) => ({
    id: account.id,
    email: account.email,
  }))

  function addSelectedToList(listId: string) {
    const targets = [...selectedTargets]
    if (targets.length === 0) return
    setAddResult(null)
    addToList.mutate(
      { listId, addresses: targets.map((target) => target.email) },
      { onSuccess: (result) => setAddResult(result) },
    )
  }

  return (
    <>
      {canManage ? (
        <MailboxBulkActions
          targets={selectedTargets}
          pending={pending}
          result={bulk.data ?? null}
          error={bulk.error}
          onSubmit={(request) => bulk.mutate(request)}
          onClearResult={() => bulk.reset()}
          onClearSelection={selection.clear}
          onExportCsv={exportSelected}
          addToList={{
            lists: listOptions,
            listsLoading,
            listsFailed,
            pending: addToList.isPending,
            result: addResult,
            error: addToList.error,
            onAdd: addSelectedToList,
            onClearResult: () => {
              setAddResult(null)
              addToList.reset()
            },
          }}
          deleteSelected={deleteSelected}
        />
      ) : (
        <TableBulkActions
          targets={selectedTargets.map((target) => ({ id: target.id, label: target.email }))}
          actions={[]}
          pending={false}
          result={null}
          error={null}
          onClearResult={() => {}}
          onClearSelection={selection.clear}
          onExportCsv={exportSelected}
          exportLabel={t('common.exportCsv')}
          scopeHint={t('common.selectionScopeHint')}
        />
      )}

      <TableScroll label={t('mailboxes.tableRegion')}>
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-background [&_th]:bg-background">
            <TableRow>
              <TableSelectionHead
                selection={selection}
                disabled={pending}
                empty={!items.length}
              />
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
              {canManageMail ? (
                <th className="px-2 text-left text-sm">{t('common.actions')}</th>
              ) : null}
            </TableRow>
          </TableHeader>
          <RemoteTableBody
            query={query}
            columns={controls.columns.length + 1 + Number(canManageMail)}
            empty={!items.length}
          >
            {items.map((account) => (
              <TableRow key={account.id}>
                <TableSelectionCell
                  selection={selection}
                  id={account.id}
                  label={account.email}
                  disabled={pending}
                />
                <TableCell className="min-w-32 max-w-56 whitespace-normal font-medium">
                  <div className="flex items-center gap-2">
                    <Link
                      to="/mailboxes/$id"
                      params={{ id: account.id }}
                      className="min-w-0 break-all text-primary underline-offset-4 hover:underline"
                    >
                      {account.email}
                    </Link>
                    {account.locked ? (
                      <Badge variant="destructive" className="gap-1">
                        <Lock className="size-3" aria-hidden />
                        {t('mailboxes.locked')}
                      </Badge>
                    ) : null}
                    {account.kind === 'Group' ? (
                      <Badge variant="secondary">{t('mailboxes.kinds.Group')}</Badge>
                    ) : null}
                  </div>
                </TableCell>
                <TableCell className="min-w-40 max-w-64 whitespace-normal break-words">
                  {account.description || <span className="text-muted-foreground">—</span>}
                </TableCell>
                <TableCell>
                  <QuotaBar used={account.used_bytes} quota={account.quota_bytes} />
                </TableCell>
                <TableCell className="hidden lg:table-cell">
                  <AliasesCell account={account} />
                </TableCell>
                <TableCell className="hidden xl:table-cell">{account.domain}</TableCell>
                <TableCell className="hidden lg:table-cell">
                  {t(account.locked ? 'common.yes' : 'common.no')}
                </TableCell>
                {canManageMail ? (
                  <TableCell>
                    <Button variant="outline" size="sm" onClick={() => setCleanupTarget(account)}>
                      {t('cleanup.title')}
                    </Button>
                  </TableCell>
                ) : null}
              </TableRow>
            ))}
          </RemoteTableBody>
        </Table>
      </TableScroll>
      {canManageMail && cleanupTarget ? (
        <MailboxCleanupDialog
          accountId={cleanupTarget.id}
          email={cleanupTarget.email}
          open
          onClose={() => setCleanupTarget(null)}
        />
      ) : null}
      {data ? (
        <Pagination
          page={page}
          perPage={perPage}
          onPerPage={onPerPage}
          disabled={pending}
          total={data.total}
          onPage={(next) => {
            if (!bulk.isPending) onPage(next)
          }}
        />
      ) : null}
    </>
  )
}

function MailboxesPage() {
  const { t } = useI18n()
  const search = Route.useSearch()
  const navigate = Route.useNavigate()
  const me = useQuery(meQuery)
  const bulk = useBulkAccountMutation()
  const bulkDelete = useBulkAccountDeleteMutation()
  const addToList = useAddAccountsToList()
  const deleteSelected: DeleteSelectedState = {
    pending: bulkDelete.isPending,
    result: bulkDelete.data ?? null,
    error: bulkDelete.error,
    onDelete: (targets) => bulkDelete.mutate(targets),
    onClearResult: () => bulkDelete.reset(),
  }
  const lists = useLists({ page: 0, per_page: 500 })
  const [createOpen, setCreateOpen] = useState(false)

  const listOptions: ListOption[] = (lists.data?.items ?? []).map((list) => ({
    id: list.id,
    email: list.email,
  }))

  const page = search.page ?? 0
  const perPage = pageSize(search.per_page)
  const accounts = useAccounts({ ...search, page, per_page: perPage })
  const data = currentTablePage(accounts)
  const selection = useRowSelection(
    tableSelectionScope(search),
    data?.items ?? [],
    (account) => account.id,
  )
  const controls = useRemoteTable<AccountSummary>(
    'accounts',
    [
      { id: 'email', header: t('mailboxes.address') },
      { id: 'description', header: t('mailboxes.description'), className: 'min-w-40' },
      {
        id: 'used_bytes',
        header: t('mailboxes.usage'),
        dataType: 'number',
        filterLabel: (value) => formatBytes(Number(value)),
      },
      { id: 'aliases', header: t('mailboxes.aliases'), className: 'hidden lg:table-cell' },
      { id: 'domain', header: t('mailboxes.domain'), className: 'hidden xl:table-cell' },
      {
        id: 'locked',
        header: t('mailboxes.locked'),
        dataType: 'boolean',
        className: 'hidden lg:table-cell',
      },
    ],
    search,
    (next) => void navigate({ search: next }),
  )
  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-lg font-semibold tracking-tight">{t('mailboxes.title')}</h1>
        {me.data?.can_manage ? (
          <Button size="sm" onClick={() => setCreateOpen(true)}>
            <Plus className="size-4" aria-hidden />
            {t('mailboxes.new')}
          </Button>
        ) : null}
      </div>

      <TableToolbar controls={controls} />

      <MailboxesTable
        controls={controls}
        data={data}
        query={accounts}
        page={page}
        perPage={perPage}
        selection={selection}
        onPerPage={(size) =>
          void navigate({ search: (prev) => ({ ...prev, page: undefined, per_page: size }) })
        }
        canManage={me.data?.can_manage ?? false}
        canManageMail={me.data?.can_manage_mail ?? false}
        bulk={bulk}
        deleteSelected={deleteSelected}
        addToList={addToList}
        listOptions={listOptions}
        listsLoading={lists.isLoading}
        listsFailed={lists.isError}
        onPage={(next) =>
          void navigate({ search: (prev) => ({ ...prev, page: next || undefined }) })
        }
      />

      {createOpen ? <MailboxCreateDialog onClose={() => setCreateOpen(false)} /> : null}
    </div>
  )
}
