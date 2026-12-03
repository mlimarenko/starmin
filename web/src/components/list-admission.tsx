import { useState } from 'react'
import { useIsMutating, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'

import type { ListAdmissionView, SenderPolicy } from '@/api/endpoints'
import {
  queryKeys,
  useListAdmission,
  useListAdmissionState,
  useSetListAdmission,
} from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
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
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { splitEntries } from '@/lib/format'

type Draft = {
  revision: string
  mode: SenderPolicy['mode']
  allow: string
  deny: string
}

function draftFrom(view: ListAdmissionView): Draft {
  return {
    revision: view.revision,
    mode: view.policy.mode,
    allow: view.policy.allow.join('\n'),
    deny: view.policy.deny.join('\n'),
  }
}

/** A draft keeps its original revision when another administrator changes the policy. */
export function ListAdmission({
  id,
  canEdit,
  blocked = false,
}: {
  id: string
  canEdit: boolean
  blocked?: boolean
}) {
  const { t, formatError } = useI18n()
  const query = useListAdmission(id)
  const save = useSetListAdmission(id)
  const feedback = useListAdmissionState(id)
  const warningCount =
    feedback?.status === 'success' ? (feedback.data?.reload_warning_count ?? 0) : 0
  const client = useQueryClient()
  const pending = useIsMutating({ mutationKey: ['list-admission-update'] }) > 0
  const [draft, setDraft] = useState<Draft | null>(null)
  const [dialog, setDialog] = useState<'save' | 'reload' | null>(null)

  const view = query.data
  const value = draft ?? (view ? draftFrom(view) : null)
  const dirty =
    !!view &&
    !!value &&
    (value.mode !== view.policy.mode ||
      value.allow !== view.policy.allow.join('\n') ||
      value.deny !== view.policy.deny.join('\n'))
  const busy = blocked || pending || query.isFetching
  const canSubmit = canEdit && !busy && !!view && !!value && (dirty || !view.configured)

  function edit(patch: Partial<Draft>) {
    if (!value || !canEdit || busy) return
    setDraft({ ...value, ...patch })
  }

  async function reload() {
    if (pending) return
    const result = await query.refetch()
    if (result.isSuccess) setDraft(null)
  }

  function submit() {
    if (!canSubmit || !value || client.isMutating({ mutationKey: ['list-admission-update'] }) > 0)
      return
    if (client.isMutating({ mutationKey: queryKeys.listUpdate(id), exact: true }) > 0) return
    save.mutate(
      {
        revision: value.revision,
        confirm: true,
        policy: {
          mode: value.mode,
          allow: value.mode === 'authenticated' ? splitEntries(value.allow) : [],
          deny: value.mode === 'authenticated' ? splitEntries(value.deny) : [],
        },
      },
      {
        onSuccess: (fresh) => {
          setDraft(null)
          if (fresh.reload_warning_count) {
            toast.warning(t('lists.admission.savedWarning', { count: fresh.reload_warning_count }))
          } else {
            toast.success(t('lists.admission.saved'))
          }
        },
      },
    )
  }

  return (
    <section
      className="flex min-w-0 flex-col gap-4 rounded-xl border bg-card p-4 sm:p-6"
      aria-labelledby="list-admission-heading"
    >
      <h2 id="list-admission-heading" className="text-base font-semibold">
        {t('lists.admission.title')}
      </h2>
      <p className="text-sm text-muted-foreground">{t('lists.admission.scope')}</p>
      {query.isLoading ? <LoadingState rows={3} /> : null}
      {query.isError ? <ErrorState error={query.error} onRetry={() => void reload()} /> : null}
      {view && value && !query.isError ? (
        <form
          className="flex min-w-0 flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            if (canSubmit) setDialog('save')
          }}
        >
          <div className="flex flex-col gap-2">
            <Label htmlFor="list-admission-mode">{t('lists.admission.mode')}</Label>
            <Select
              value={value.mode}
              disabled={!canEdit || busy}
              onValueChange={(mode) => {
                if (mode === 'open' || mode === 'authenticated') edit({ mode })
              }}
            >
              <SelectTrigger id="list-admission-mode" className="w-full sm:max-w-sm">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="open">{t('lists.admission.open')}</SelectItem>
                <SelectItem value="authenticated">{t('lists.admission.authenticated')}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          {value.mode === 'authenticated' ? (
            <>
              <p id="list-admission-address-help" className="text-sm text-muted-foreground">
                {t('lists.admission.addressHelp')}
              </p>
              <div className="grid min-w-0 gap-4 lg:grid-cols-2">
                <div className="flex min-w-0 flex-col gap-2">
                  <Label htmlFor="list-admission-allow">{t('lists.admission.allow')}</Label>
                  <Textarea
                    id="list-admission-allow"
                    rows={4}
                    maxLength={32800}
                    value={value.allow}
                    readOnly={!canEdit || busy}
                    onChange={(event) => edit({ allow: event.target.value })}
                    placeholder="sender@example.com"
                    spellCheck={false}
                    aria-describedby="list-admission-address-help list-admission-empty"
                  />
                  <p id="list-admission-empty" className="text-xs text-muted-foreground">
                    {t('lists.admission.emptyAllow')}
                  </p>
                </div>
                <div className="flex min-w-0 flex-col gap-2">
                  <Label htmlFor="list-admission-deny">{t('lists.admission.deny')}</Label>
                  <Textarea
                    id="list-admission-deny"
                    rows={4}
                    maxLength={32800}
                    value={value.deny}
                    readOnly={!canEdit || busy}
                    onChange={(event) => edit({ deny: event.target.value })}
                    placeholder="sender@example.com"
                    spellCheck={false}
                    aria-describedby="list-admission-address-help list-admission-deny-help"
                  />
                  <p id="list-admission-deny-help" className="text-xs text-muted-foreground">
                    {t('lists.admission.denyHelp')}
                  </p>
                </div>
              </div>
            </>
          ) : null}
          {view.inherited_from.length > 0 ? (
            <p className="text-sm break-words text-muted-foreground">
              {t('lists.admission.inherited', { lists: view.inherited_from.join(', ') })}
            </p>
          ) : null}
          {!canEdit ? (
            <p className="text-sm text-muted-foreground">{t('lists.admission.readOnly')}</p>
          ) : null}
          {feedback?.status === 'error' ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(feedback.error)}
            </p>
          ) : null}
          {warningCount > 0 ? (
            <p role="status" className="text-sm text-muted-foreground">
              {t('lists.admission.savedWarning', { count: warningCount })}
            </p>
          ) : null}
          <div className="flex flex-wrap gap-2">
            {canEdit ? (
              <Button type="submit" size="sm" disabled={!canSubmit}>
                {pending ? t('common.saving') : t('lists.admission.save')}
              </Button>
            ) : null}
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => (dirty ? setDialog('reload') : void reload())}
            >
              {t('common.refresh')}
            </Button>
          </div>
        </form>
      ) : null}
      <AlertDialog
        open={dialog !== null}
        onOpenChange={(open) => {
          if (!open) setDialog(null)
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t(dialog === 'reload' ? 'lists.admission.reloadTitle' : 'lists.admission.saveTitle')}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t(dialog === 'reload' ? 'lists.admission.reloadHelp' : 'lists.admission.saveHelp')}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (dialog === 'reload') void reload()
                else submit()
              }}
            >
              {t(dialog === 'reload' ? 'common.refresh' : 'lists.admission.save')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  )
}
