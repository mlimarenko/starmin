import { useState } from 'react'
import { createFileRoute, getRouteApi, redirect } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { toast } from 'sonner'

import type { Role, User, Users } from '@/api/endpoints'
import { usersQuery, useUserMutation } from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
import { LocalDataTable } from '@/components/table/controls'
import type { ColumnDef } from '@/components/table/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { useI18n } from '@/i18n/provider'

export const Route = createFileRoute('/_app/access')({
  beforeLoad: ({ context }) => {
    if (!context.me.can_manage_users) throw redirect({ to: '/mailboxes' })
  },
  component: AccessPage,
})

const appRoute = getRouteApi('/_app')

function GrantDialog({
  user,
  roles,
  onClose,
}: {
  user: User
  roles: Users['roles']
  onClose: () => void
}) {
  const { t, formatError } = useI18n()
  const [role, setRole] = useState(user.role)
  const [disabled, setDisabled] = useState(user.disabled)
  const update = useUserMutation()
  const capabilities = roles.find((definition) => definition.role === role)?.capabilities ?? []
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !update.isPending) onClose()
      }}
    >
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{t('access.editTitle', { login: user.login })}</DialogTitle>
          <DialogDescription>{t('access.immediateEffect')}</DialogDescription>
        </DialogHeader>
        <details className="break-all text-xs text-muted-foreground">
          <summary className="cursor-pointer">{t('access.identity')}</summary>
          <p>
            {user.issuer} · {user.subject}
          </p>
        </details>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            update.mutate(
              { id: user.id, body: { role, disabled } },
              {
                onSuccess: () => {
                  toast.success(t('access.saved'))
                  onClose()
                },
              },
            )
          }}
        >
          <div className="flex flex-col gap-2">
            <Label htmlFor="operator-role">{t('access.role')}</Label>
            <Select
              value={role}
              onValueChange={(value) => setRole(value as Role)}
              disabled={update.isPending}
            >
              <SelectTrigger id="operator-role" aria-describedby="operator-role-hint">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {roles.map((definition) => (
                  <SelectItem key={definition.role} value={definition.role}>
                    {t(`user.roles.${definition.role}`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <p id="operator-role-hint" className="text-sm text-muted-foreground">
              {t(`access.roleHints.${role}`)}
            </p>
          </div>
          <section aria-labelledby="role-permissions-title" className="flex flex-col gap-2">
            <h3 id="role-permissions-title" className="text-sm font-medium">
              {t('access.permissions')}
            </h3>
            <ul className="grid gap-1 text-sm text-muted-foreground sm:grid-cols-2">
              {capabilities.map((capability) => (
                <li key={capability}>{t(`tokens.capabilities.${capability}`)}</li>
              ))}
            </ul>
          </section>
          <div className="flex items-center gap-2">
            <Switch
              id="operator-disabled"
              checked={disabled}
              onCheckedChange={setDisabled}
              disabled={update.isPending}
            />
            <Label htmlFor="operator-disabled">{t('access.disabled')}</Label>
          </div>
          {update.isError ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(update.error)}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose} disabled={update.isPending}>
              {t('common.cancel')}
            </Button>
            <Button
              type="submit"
              disabled={update.isPending || (role === user.role && disabled === user.disabled)}
            >
              {t(update.isPending ? 'common.saving' : 'common.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function AccessPage() {
  const { t } = useI18n()
  const { me } = appRoute.useRouteContext()
  const users = useQuery(usersQuery)
  const [selected, setSelected] = useState<User | null>(null)
  const columns: ColumnDef<User>[] = [
    { id: 'login', header: t('auth.username') },
    { id: 'name', header: t('access.name') },
    {
      id: 'sign_in',
      header: t('access.signIn'),
      accessor: (user) => (user.recovery ? 'local' : 'sso'),
      filterLabel: (value) => t(`access.signInMethods.${value}`),
      cell: (user) => (
        <Badge variant="outline">
          {t(`access.signInMethods.${user.recovery ? 'local' : 'sso'}`)}
        </Badge>
      ),
    },
    {
      id: 'role',
      header: t('access.role'),
      className: 'whitespace-normal',
      filterLabel: (value) => t(`user.roles.${value}`),
      cell: (user) => t(`user.roles.${user.role}`),
    },
    {
      id: 'disabled',
      header: t('access.status'),
      dataType: 'boolean',
      filterLabel: (value) => t(value === 'true' ? 'access.disabled' : 'access.enabled'),
      cell: (user) => (
        <Badge variant={user.disabled ? 'destructive' : 'secondary'}>
          {t(user.disabled ? 'access.disabled' : 'access.enabled')}
        </Badge>
      ),
    },
  ]
  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-lg font-semibold tracking-tight">{t('access.title')}</h1>
        <Button variant="outline" disabled={users.isFetching} onClick={() => void users.refetch()}>
          {t('common.refresh')}
        </Button>
      </div>
      <p className="max-w-3xl text-sm text-muted-foreground">{t('access.admissionHint')}</p>
      {users.isError ? (
        <ErrorState error={users.error} onRetry={() => void users.refetch()} />
      ) : users.isPending ? (
        <LoadingState rows={6} />
      ) : (
        <LocalDataTable
          data={users.data.items}
          columns={columns}
          rowKey={(user) => String(user.id)}
          renderActions={(user) =>
            user.recovery || user.id === me.user_id ? (
              <span className="inline-block max-w-48 text-xs whitespace-normal text-muted-foreground">
                {t(user.recovery ? 'access.recoveryProtected' : 'access.selfProtected')}
              </span>
            ) : (
              <Button
                size="sm"
                variant="outline"
                aria-label={t('access.editTitle', { login: user.login })}
                onClick={() => setSelected(user)}
              >
                {t('access.edit')}
              </Button>
            )
          }
        />
      )}
      {selected && users.data ? (
        <GrantDialog
          key={selected.id}
          user={selected}
          roles={users.data.roles}
          onClose={() => setSelected(null)}
        />
      ) : null}
    </div>
  )
}
