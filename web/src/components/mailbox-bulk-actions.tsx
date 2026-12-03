import { useState } from 'react'

import { Gauge, ListPlus, Lock, LockOpen, Trash2 } from 'lucide-react'

import type { BulkRequest, BulkResponse } from '@/api/endpoints'
import type { AddAccountsToListResult } from '@/api/queries'
import type { BulkRunSummary } from '@/lib/bulk-runner'
import { ActionGroup } from '@/components/ui/action-group'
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
import { Button } from '@/components/ui/button'
import { TableBulkResult } from '@/components/table-bulk-actions'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'
import { parseBulkQuota } from '@/lib/bulk-quota'
import type { QuotaUnit } from '@/lib/format'

export type { BulkRequest, BulkResponse } from '@/api/endpoints'

export interface BulkTarget {
  id: string
  email: string
}

/** One mailing list offered by the add-to-list action. */
export interface ListOption {
  id: string
  email: string
}

/**
 * The add-to-list action runs through the per-list update path (the bulk
 * endpoint does not carry membership), so its state is kept apart from the
 * lock/unlock/quota state.
 */
export interface AddToListState {
  lists: readonly ListOption[]
  listsLoading: boolean
  /** The lists query failed; the dialog must not claim no list exists. */
  listsFailed: boolean
  pending: boolean
  result: AddAccountsToListResult | null
  error: unknown
  /** Add the selected accounts to one list by id. */
  onAdd: (listId: string) => void
  onClearResult: () => void
}

/**
 * The destructive bulk-delete state; omit it to hide the action. Deletion runs
 * through the single-mailbox route for every selected mailbox, so it keeps its
 * own per-mailbox request, results and errors, apart from the bulk endpoint.
 */
export interface DeleteSelectedState {
  pending: boolean
  result: BulkRunSummary | null
  error: unknown
  /** Delete the given selected mailboxes, one request per mailbox. */
  onDelete: (targets: readonly BulkTarget[]) => void
  onClearResult: () => void
}

export interface MailboxBulkActionsProps {
  /** Selected mailboxes of the current page, in display order. */
  targets: BulkTarget[]
  /** A submit is in flight; every action and the confirm button stay disabled. */
  pending: boolean
  /** Last response, shown as a per-target summary until dismissed. */
  result: BulkResponse | null
  /** Failure of the whole request (validation, transport). */
  error: unknown
  /** Run the action for the selected ids. */
  onSubmit: (request: BulkRequest) => void
  /** Dismiss the result summary. */
  onClearResult: () => void
  /** Clear the page selection; the toolbar itself keeps it while an action runs. */
  onClearSelection: () => void
  /** Add-to-list action; omit it to hide the action. */
  addToList?: AddToListState
  /** Bulk-delete action; omit it to hide the action. */
  deleteSelected?: DeleteSelectedState
  onExportCsv?: () => void
}

type ActionDialog = 'lock' | 'unlock' | 'quota' | 'addToList' | 'delete' | null

/**
 * Cohesive bulk toolbar for the selected mailboxes. It sticks to the top of the
 * table, so the actions and the selection count stay reachable without scrolling
 * to a footer. The panel owns the selection and the mutations; this component
 * only presents the actions, confirms them and reports the per-target outcome.
 * It never calls the API itself. The selection is preserved while an action
 * runs; the user clears it explicitly.
 */
export function MailboxBulkActions({
  targets,
  pending,
  result,
  error,
  onSubmit,
  onClearResult,
  onClearSelection,
  addToList,
  deleteSelected,
  onExportCsv,
}: MailboxBulkActionsProps) {
  const { t, formatError } = useI18n()
  const [dialog, setDialog] = useState<ActionDialog>(null)
  const [quotaValue, setQuotaValue] = useState('')
  const [quotaUnit, setQuotaUnit] = useState<QuotaUnit>('GiB')
  const [listId, setListId] = useState('')
  const [deleteTypedCount, setDeleteTypedCount] = useState('')

  if (
    targets.length === 0 &&
    result === null &&
    error === null &&
    !addToList?.result &&
    !addToList?.error &&
    !deleteSelected?.result &&
    !deleteSelected?.error
  )
    return null

  const ids = targets.map((target) => target.id)
  const count = targets.length
  const lockDialog = dialog === 'lock' || dialog === 'unlock'
  const quotaBytes = parseBulkQuota(quotaValue, quotaUnit)
  const hasLists = (addToList?.lists.length ?? 0) > 0

  function applyLock(locked: boolean) {
    onSubmit({ action: { type: 'lock', locked }, ids })
  }

  function applyQuota() {
    if (quotaBytes !== null) {
      onSubmit({ action: { type: 'quota', quota_bytes: quotaBytes }, ids })
    }
  }

  function applyAddToList() {
    if (listId) addToList?.onAdd(listId)
  }

  return (
    <>
      {targets.length > 0 ? (
        <ActionGroup
          role="group"
          aria-label={t('mailboxes.bulk.actions')}
          className="shrink-0 rounded-md border bg-background px-2 py-1.5"
        >
          <span className="text-sm font-medium">{t('common.selectedCount', { count })}</span>
          <span className="text-xs text-muted-foreground">{t('common.selectionScopeHint')}</span>
          <Button size="xs" variant="ghost" disabled={pending} onClick={onClearSelection}>
            {t('mailboxes.bulk.clear')}
          </Button>
          <ActionGroup align="end" className="ml-auto">
            <Button
              size="sm"
              variant="outline"
              disabled={pending}
              onClick={() => setDialog('lock')}
            >
              <Lock className="size-4" aria-hidden />
              {t('mailboxes.bulk.lock')}
            </Button>
            <Button
              size="sm"
              variant="outline"
              disabled={pending}
              onClick={() => setDialog('unlock')}
            >
              <LockOpen className="size-4" aria-hidden />
              {t('mailboxes.bulk.unlock')}
            </Button>
            <Button
              size="sm"
              variant="outline"
              disabled={pending}
              onClick={() => setDialog('quota')}
            >
              <Gauge className="size-4" aria-hidden />
              {t('mailboxes.bulk.quota')}
            </Button>
            {addToList ? (
              <Button
                size="sm"
                variant="outline"
                disabled={pending}
                onClick={() => setDialog('addToList')}
              >
                <ListPlus className="size-4" aria-hidden />
                {t('mailboxes.bulk.addToList')}
              </Button>
            ) : null}
            {deleteSelected ? (
              <Button
                size="sm"
                variant="destructive"
                disabled={pending || deleteSelected.pending}
                onClick={() => {
                  setDeleteTypedCount('')
                  setDialog('delete')
                }}
              >
                <Trash2 className="size-4" aria-hidden />
                {t('mailboxes.bulk.delete')}
              </Button>
            ) : null}
            {pending ? (
              <span role="status" className="text-sm text-muted-foreground">
                {t('mailboxes.bulk.applying')}
              </span>
            ) : null}
            {onExportCsv ? (
              <Button size="sm" variant="outline" disabled={pending} onClick={onExportCsv}>
                {t('common.exportCsv')}
              </Button>
            ) : null}
          </ActionGroup>
        </ActionGroup>
      ) : null}

      {error ? (
        <p role="alert" className="text-sm text-destructive">
          {formatError(error)}
        </p>
      ) : null}

      {result ? <TableBulkResult result={result} onClear={onClearResult} /> : null}

      {addToList?.error ? (
        <div
          role="alert"
          className="flex items-center justify-between gap-2 rounded-md border border-destructive/50 px-3 py-2 text-sm text-destructive"
        >
          <span>{formatError(addToList.error)}</span>
          <Button size="xs" variant="ghost" onClick={addToList.onClearResult}>
            {t('mailboxes.bulk.dismiss')}
          </Button>
        </div>
      ) : null}

      {addToList?.result ? (
        <AddToListSummary outcome={addToList.result} onClear={addToList.onClearResult} />
      ) : null}

      {deleteSelected?.error ? (
        <div
          role="alert"
          className="flex items-center justify-between gap-2 rounded-md border border-destructive/50 px-3 py-2 text-sm text-destructive"
        >
          <span>{formatError(deleteSelected.error)}</span>
          <Button size="xs" variant="ghost" onClick={deleteSelected.onClearResult}>
            {t('mailboxes.bulk.dismiss')}
          </Button>
        </div>
      ) : null}

      {deleteSelected?.result ? (
        <TableBulkResult result={deleteSelected.result} onClear={deleteSelected.onClearResult} />
      ) : null}

      <AlertDialog
        open={lockDialog}
        onOpenChange={(open) => {
          if (!open) setDialog(null)
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {dialog === 'unlock'
                ? t('mailboxes.bulk.unlockTitle', { count })
                : t('mailboxes.bulk.lockTitle', { count })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {dialog === 'unlock'
                ? t('mailboxes.bulk.unlockWarning')
                : t('mailboxes.bulk.lockWarning')}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <TargetList targets={targets} />
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction disabled={pending} onClick={() => applyLock(dialog === 'lock')}>
              {t('common.confirm')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={dialog === 'quota'}
        onOpenChange={(open) => {
          if (!open) setDialog(null)
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('mailboxes.bulk.quotaTitle', { count })}</AlertDialogTitle>
            <AlertDialogDescription>{t('mailboxes.bulk.quotaWarning')}</AlertDialogDescription>
          </AlertDialogHeader>
          <TargetList targets={targets} />
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="bulk-quota">{t('mailboxes.bulk.quotaLabel')}</Label>
            <div className="flex gap-2">
              <Input
                id="bulk-quota"
                inputMode="decimal"
                value={quotaValue}
                onChange={(event) => setQuotaValue(event.target.value)}
                placeholder={t('mailboxes.bulk.quotaPlaceholder')}
                aria-invalid={quotaBytes === null}
                aria-describedby={quotaBytes === null ? 'bulk-quota-error' : undefined}
              />
              <Select value={quotaUnit} onValueChange={(value) => setQuotaUnit(value as QuotaUnit)}>
                <SelectTrigger className="w-24" aria-label={t('mailboxes.bulk.quotaLabel')}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="MiB">MiB</SelectItem>
                  <SelectItem value="GiB">GiB</SelectItem>
                </SelectContent>
              </Select>
            </div>
            {quotaBytes === null ? (
              <p id="bulk-quota-error" role="alert" className="text-sm text-destructive">
                {t('mailboxes.bulk.quotaInvalid')}
              </p>
            ) : null}
          </div>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction disabled={pending || quotaBytes === null} onClick={applyQuota}>
              {t('common.confirm')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      {addToList ? (
        <AlertDialog
          open={dialog === 'addToList'}
          onOpenChange={(open) => {
            if (!open) setDialog(null)
          }}
        >
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{t('mailboxes.bulk.addToListTitle', { count })}</AlertDialogTitle>
              <AlertDialogDescription>
                {t('mailboxes.bulk.addToListWarning')}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <TargetList targets={targets} />
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="bulk-list">{t('mailboxes.bulk.addToListList')}</Label>
              {hasLists ? (
                <Select value={listId} onValueChange={setListId}>
                  <SelectTrigger id="bulk-list" className="w-full">
                    <SelectValue placeholder={t('mailboxes.bulk.addToListPlaceholder')} />
                  </SelectTrigger>
                  <SelectContent>
                    {addToList.lists.map((list) => (
                      <SelectItem key={list.id} value={list.id}>
                        {list.email}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              ) : addToList.listsLoading ? (
                <p className="text-sm text-muted-foreground">{t('common.loading')}</p>
              ) : addToList.listsFailed ? (
                <p role="alert" className="text-sm text-destructive">
                  {t('mailboxes.bulk.addToListLoadFailed')}
                </p>
              ) : (
                <p className="text-sm text-muted-foreground">
                  {t('mailboxes.bulk.addToListNoLists')}
                </p>
              )}
            </div>
            <AlertDialogFooter>
              <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
              <AlertDialogAction
                disabled={addToList.pending || !hasLists || !listId}
                onClick={applyAddToList}
              >
                {t('common.confirm')}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      ) : null}

      {deleteSelected ? (
        <AlertDialog
          open={dialog === 'delete'}
          onOpenChange={(open) => {
            if (!open) setDialog(null)
          }}
        >
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{t('mailboxes.bulk.deleteTitle', { count })}</AlertDialogTitle>
              <AlertDialogDescription>{t('mailboxes.bulk.deleteWarning')}</AlertDialogDescription>
            </AlertDialogHeader>
            <TargetList targets={targets} />
            <div className="grid gap-2">
              <Label htmlFor="bulk-delete-confirm">{t('common.confirmCount', { count })}</Label>
              <Input
                id="bulk-delete-confirm"
                inputMode="numeric"
                autoComplete="off"
                value={deleteTypedCount}
                disabled={pending || deleteSelected.pending}
                onChange={(event) => setDeleteTypedCount(event.target.value)}
              />
            </div>
            <AlertDialogFooter>
              <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
              <AlertDialogAction
                disabled={pending || deleteSelected.pending || deleteTypedCount !== String(count)}
                onClick={() => deleteSelected.onDelete(targets)}
              >
                {t('common.confirm')}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      ) : null}
    </>
  )
}

function AddToListSummary({
  outcome,
  onClear,
}: {
  outcome: AddAccountsToListResult
  onClear: () => void
}) {
  const { t } = useI18n()
  const { added, alreadyMembers } = outcome
  const addedText = t('mailboxes.bulk.addToListAdded', { count: added.length })
  const alreadyText = t('mailboxes.bulk.addToListAlready', { count: alreadyMembers.length })
  const summary =
    added.length > 0
      ? alreadyMembers.length > 0
        ? `${addedText}, ${alreadyText}`
        : addedText
      : alreadyText
  return (
    <div role="status" className="flex flex-col gap-2 rounded-md border px-3 py-2 text-sm">
      <div className="flex items-center justify-between gap-2">
        <span className="font-medium">{summary}</span>
        <Button size="xs" variant="ghost" onClick={onClear}>
          {t('mailboxes.bulk.dismiss')}
        </Button>
      </div>
      <ul className="flex max-h-56 flex-col gap-1 overflow-y-auto">
        {[
          ...added.map((address) => ({ address, added: true })),
          ...alreadyMembers.map((address) => ({ address, added: false })),
        ].map((item) => (
          <li key={item.address} className="flex items-start justify-between gap-3">
            <span className="truncate">{item.address}</span>
            <span className="shrink-0 text-muted-foreground">
              {item.added ? t('mailboxes.bulk.addToListNew') : t('mailboxes.bulk.addToListMember')}
            </span>
          </li>
        ))}
      </ul>
    </div>
  )
}

function TargetList({ targets }: { targets: BulkTarget[] }) {
  return (
    <ul className="max-h-40 overflow-y-auto rounded-md border p-2 text-sm">
      {targets.map((target) => (
        <li key={target.id} className="truncate">
          {target.email}
        </li>
      ))}
    </ul>
  )
}
