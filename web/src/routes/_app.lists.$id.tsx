import { useState } from 'react'
import { useIsMutating, useQuery, useQueryClient } from '@tanstack/react-query'

import { createFileRoute, Link, useNavigate } from '@tanstack/react-router'
import { ArrowLeft, Plus, Trash2, X } from 'lucide-react'
import { toast } from 'sonner'

import type { MemberKind } from '@/api/endpoints'
import { meQuery, queryKeys, useList, useListMutations, useListUpdateState } from '@/api/queries'
import { EmptyState, ErrorState, LoadingState } from '@/components/data-state'
import { FieldHelp } from '@/components/field-help'
import { ListAdmission } from '@/components/list-admission'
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
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { splitEntries } from '@/lib/format'

export const Route = createFileRoute('/_app/lists/$id')({
  remountDeps: ({ params }) => params.id,
  component: ListPage,
})

const KIND_VARIANT: Record<MemberKind, 'default' | 'secondary' | 'outline'> = {
  mailbox: 'default',
  list: 'secondary',
  external: 'outline',
}

function ListPage() {
  const { t, formatError } = useI18n()
  const { id } = Route.useParams()
  const navigate = useNavigate()
  const list = useList(id)
  const me = useQuery(meQuery)
  const canManage = me.data?.can_manage ?? false
  const { update, remove } = useListMutations(id)
  const updateState = useListUpdateState(id)
  const client = useQueryClient()
  const updateFilter = { mutationKey: queryKeys.listUpdate(id), exact: true }
  const updatingList = useIsMutating(updateFilter) > 0
  const updatingAdmission = useIsMutating({ mutationKey: ['list-admission-update'] }) > 0
  const updating = updatingList || updatingAdmission

  const [newMembers, setNewMembers] = useState('')
  const [addingMembers, setAddingMembers] = useState(false)
  const [memberSearch, setMemberSearch] = useState('')
  const [newAlias, setNewAlias] = useState('')
  const [description, setDescription] = useState('')
  const [descriptionLoaded, setDescriptionLoaded] = useState(false)
  const [deleteOpen, setDeleteOpen] = useState(false)
  const [deleteConfirm, setDeleteConfirm] = useState('')

  if (list.isLoading) return <LoadingState rows={6} />
  if (list.isError) {
    return <ErrorState error={list.error} onRetry={() => void list.refetch()} />
  }
  if (!list.data) return <EmptyState message={t('lists.notFound')} />

  const data = list.data
  if (!descriptionLoaded) {
    setDescription(data.description ?? '')
    setDescriptionLoaded(true)
  }

  const members = data.members.map((member) => member.address)
  const aliases = data.aliases
  const memberFilter = memberSearch.trim().toLowerCase()
  const visibleMembers = memberFilter
    ? data.members.filter((member) => member.address.toLowerCase().includes(memberFilter))
    : data.members

  function patch(
    body: Parameters<typeof update.mutate>[0]['body'],
    message: string,
    onSaved?: () => void,
  ) {
    // The mutation cache guards both same-frame submissions and route remounts.
    if (
      !canManage ||
      client.isMutating(updateFilter) > 0 ||
      client.isMutating({ mutationKey: ['list-admission-update'] }) > 0 ||
      remove.isPending
    )
      return
    update.mutate(
      { id, body },
      {
        onSuccess: (fresh) => {
          if (fresh.reload_warning_count) {
            toast.warning(t('lists.admission.savedWarning', { count: fresh.reload_warning_count }))
          } else {
            toast.success(message)
          }
          onSaved?.()
        },
      },
    )
  }

  function addMembers() {
    const submitted = newMembers
    const incoming = splitEntries(submitted).filter((address) => !members.includes(address))
    if (incoming.length === 0) return
    // Send only the new addresses: a concurrent change to another member
    // survives instead of being replaced by a full set read earlier.
    patch({ add_members: incoming }, t('lists.saved'), () => {
      setNewMembers((current) => (current === submitted ? '' : current))
    })
  }

  function addAlias() {
    const submitted = newAlias
    const alias = submitted.trim()
    if (!alias || aliases.includes(alias)) return
    patch({ aliases: [...aliases, alias] }, t('lists.saved'), () => {
      setNewAlias((current) => (current === submitted ? '' : current))
    })
  }

  return (
    <div className="mx-auto flex w-full max-w-6xl min-w-0 flex-col gap-6">
      <div className="flex flex-col gap-2">
        <Link
          to="/lists"
          className="flex w-fit items-center gap-1 text-sm text-muted-foreground hover:text-foreground"
        >
          <ArrowLeft className="size-4" aria-hidden />
          {t('lists.title')}
        </Link>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h1 className="min-w-0 break-all text-xl font-semibold tracking-tight">{data.email}</h1>
          {canManage ? (
            <Button
              variant="outline"
              size="sm"
              className="text-destructive hover:bg-destructive/10 hover:text-destructive"
              disabled={updating || remove.isPending}
              onClick={() => {
                if (client.isMutating(updateFilter) === 0) setDeleteOpen(true)
              }}
            >
              <Trash2 className="size-4" aria-hidden />
              {t('lists.delete')}
            </Button>
          ) : null}
        </div>
      </div>

      <section
        className="flex min-w-0 flex-col gap-4 rounded-xl border bg-card p-4 sm:p-6"
        aria-labelledby="list-settings-heading"
      >
        <h2 id="list-settings-heading" className="text-base font-semibold">
          {t('lists.settings')}
        </h2>
        <div className="grid min-w-0 gap-6 lg:grid-cols-2">
          <section className="flex min-w-0 flex-col gap-2">
            <Label htmlFor="list-description">{t('lists.description')}</Label>
            <Textarea
              id="list-description"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              readOnly={!canManage}
              placeholder={t('lists.descriptionPlaceholder')}
              rows={3}
            />
            <div>
              <Button
                size="sm"
                onClick={() => patch({ description }, t('lists.saved'))}
                disabled={!canManage || updating || description === (data.description ?? '')}
              >
                {t('common.save')}
              </Button>
            </div>
          </section>

          <section className="flex min-w-0 flex-col gap-2">
            <div className="flex items-center gap-1">
              <Label htmlFor="list-alias">{t('lists.aliasesLabel')}</Label>
              <FieldHelp label={t('lists.aliasesLabel')}>{t('lists.aliasesHelp')}</FieldHelp>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {aliases.length === 0 ? (
                <span className="text-sm text-muted-foreground">{t('lists.noAliases')}</span>
              ) : (
                aliases.map((alias) => (
                  <Badge key={alias} variant="secondary" className="max-w-full gap-1 font-normal">
                    <span className="truncate" title={alias}>
                      {alias}
                    </span>
                    <button
                      type="button"
                      disabled={!canManage || updating}
                      onClick={() =>
                        patch(
                          { aliases: aliases.filter((item) => item !== alias) },
                          t('lists.saved'),
                        )
                      }
                      aria-label={`${t('common.delete')} ${alias}`}
                      className="inline-flex size-6 shrink-0 items-center justify-center rounded-full hover:text-destructive"
                    >
                      <X className="size-3" aria-hidden />
                    </button>
                  </Badge>
                ))
              )}
            </div>
            <form
              className="flex flex-col gap-2 sm:flex-row"
              onSubmit={(event) => {
                event.preventDefault()
                addAlias()
              }}
            >
              <Input
                type="email"
                id="list-alias"
                readOnly={!canManage}
                value={newAlias}
                onChange={(event) => setNewAlias(event.target.value)}
                className="min-w-0 flex-1"
                placeholder={t('lists.aliasPlaceholder')}
                aria-label={t('lists.aliasesLabel')}
              />
              <Button
                type="submit"
                variant="outline"
                size="sm"
                disabled={!canManage || !newAlias.trim() || updating}
              >
                <Plus className="size-4" aria-hidden />
                {t('lists.addAlias')}
              </Button>
            </form>
          </section>
        </div>
      </section>

      <ListAdmission
        key={id}
        id={id}
        canEdit={canManage && !!me.data?.can_manage_server && !!me.data?.can_run_server_actions}
        blocked={updatingList || remove.isPending}
      />

      <section className="flex min-w-0 flex-col gap-4 rounded-xl border bg-card p-4 sm:p-6">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="flex items-center gap-2 text-base font-semibold">
            {t('lists.members')} <Badge variant="secondary">{members.length}</Badge>
          </h2>
          <div className="flex w-full flex-wrap items-center gap-2 sm:w-auto">
            <div className="relative flex flex-col gap-1">
              <Label htmlFor="member-search" className="sr-only">
                {t('lists.memberSearch')}
              </Label>
              <Input
                id="member-search"
                type="search"
                value={memberSearch}
                onChange={(event) => setMemberSearch(event.target.value)}
                className="w-full sm:w-56"
                placeholder={t('lists.memberSearch')}
              />
            </div>
            {canManage ? (
              <Button
                type="button"
                size="sm"
                variant="outline"
                aria-expanded={addingMembers}
                aria-controls="member-add-form"
                onClick={() => setAddingMembers(!addingMembers)}
              >
                <Plus className="size-4" aria-hidden />
                {t('lists.addMembersToggle')}
              </Button>
            ) : null}
          </div>
        </div>
        <form
          id="member-add-form"
          hidden={!addingMembers}
          className={addingMembers ? 'flex flex-col gap-2 rounded-lg bg-muted/50 p-4' : 'hidden'}
          onSubmit={(event) => {
            event.preventDefault()
            addMembers()
          }}
        >
          <div className="flex flex-col gap-1">
            <Label htmlFor="add-members" className="text-xs text-muted-foreground">
              {t('lists.addMembers')}
            </Label>
            <Textarea
              id="add-members"
              disabled={!canManage}
              rows={3}
              value={newMembers}
              onChange={(event) => setNewMembers(event.target.value)}
              placeholder={t('lists.addMembersPlaceholder')}
              className="min-h-0"
              aria-describedby="member-add-hint"
            />
          </div>
          <p id="member-add-hint" className="text-xs text-muted-foreground">
            {t('lists.membersHint')}
          </p>
          <div>
            <Button type="submit" size="sm" disabled={!canManage || !newMembers.trim() || updating}>
              <Plus className="size-4" aria-hidden />
              {t('lists.addMembers')}
            </Button>
          </div>
        </form>
        {visibleMembers.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            {members.length === 0 ? t('lists.noMembers') : t('lists.noMemberMatch')}
          </p>
        ) : (
          <ul className="flex max-h-[50dvh] flex-col divide-y overflow-y-auto rounded-md border">
            {visibleMembers.map((member) => (
              <li
                key={member.address}
                className="flex items-center justify-between gap-2 px-3 py-2"
              >
                <span className="truncate text-sm">{member.address}</span>
                <div className="flex items-center gap-2">
                  <Badge variant={KIND_VARIANT[member.kind]} className="font-normal">
                    {t(`lists.kind.${member.kind}`)}
                  </Badge>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    disabled={!canManage || updating}
                    aria-label={`${t('lists.removeMember')} ${member.address}`}
                    onClick={() => patch({ remove_members: [member.address] }, t('lists.saved'))}
                  >
                    <X className="size-3.5" aria-hidden />
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        )}

        {updateState?.status === 'error' ? (
          <p role="alert" className="text-sm text-destructive">
            {formatError(updateState.error)}
          </p>
        ) : null}
        {updateState?.status === 'success' && (updateState.data?.reload_warning_count ?? 0) > 0 ? (
          <p role="status" className="text-sm text-muted-foreground">
            {t('lists.admission.savedWarning', {
              count: updateState.data?.reload_warning_count ?? 0,
            })}
          </p>
        ) : null}
      </section>

      <AlertDialog
        open={deleteOpen}
        onOpenChange={(open) => {
          setDeleteOpen(open)
          if (!open) setDeleteConfirm('')
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('lists.deleteTitle', { email: data.email })}</AlertDialogTitle>
            <AlertDialogDescription>{t('lists.deleteWarning')}</AlertDialogDescription>
          </AlertDialogHeader>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="list-delete-confirm">
              {t('mailbox.deleteConfirmLabel', { email: data.email })}
            </Label>
            <Input
              id="list-delete-confirm"
              value={deleteConfirm}
              onChange={(event) => setDeleteConfirm(event.target.value)}
              autoComplete="off"
            />
          </div>
          {remove.isError ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(remove.error)}
            </p>
          ) : null}
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              disabled={deleteConfirm !== data.email || remove.isPending}
              onClick={(event) => {
                event.preventDefault()
                remove.mutate(
                  { id, confirm: deleteConfirm },
                  {
                    onSuccess: () => {
                      toast.success(t('lists.saved'))
                      void navigate({ to: '/lists' })
                    },
                  },
                )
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
