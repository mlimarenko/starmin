import type { ReactNode } from 'react'

import type { OAuthClientSummary, RoleSummary, TableQuery } from '@/api/endpoints'
import {
  useNativeOAuthClient,
  useNativeOAuthClients,
  useNativeRole,
  useNativeRoles,
} from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
import { Pagination } from '@/components/pagination'
import { RemoteTableBody, TableColumnHead, TableToolbar } from '@/components/table/controls'
import { TableScroll } from '@/components/table-scroll'
import { currentTablePage, useRemoteTable } from '@/components/table/remote-table'
import type { ColumnDef } from '@/components/table/types'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'
import { Table, TableCell, TableHeader, TableRow } from '@/components/ui/table'
import { useI18n } from '@/i18n/provider'
import { pageSize } from '@/lib/pagination'

type DirectoryTabProps = {
  search: TableQuery
  onSearch: (next: TableQuery) => void
}

function DirectoryDetails({
  title,
  description,
  children,
}: {
  title: string
  description: string
  children: ReactNode
}) {
  const { t } = useI18n()
  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button
          variant="link"
          className="min-h-11 max-w-64 whitespace-normal px-0 text-left [overflow-wrap:anywhere]"
        >
          {title}
        </Button>
      </DialogTrigger>
      <DialogContent
        showCloseButton={false}
        className="max-h-[calc(100dvh-2rem)] grid-rows-[minmax(0,1fr)_auto]"
      >
        <div
          role="region"
          aria-label={t('common.details')}
          tabIndex={0}
          className="min-h-0 space-y-4 overflow-y-auto rounded-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
        >
          <DialogHeader className="text-left [overflow-wrap:anywhere]">
            <DialogTitle>{title}</DialogTitle>
            <DialogDescription>{description}</DialogDescription>
          </DialogHeader>
          {children}
        </div>
        <DialogFooter>
          <DialogClose asChild>
            <Button className="min-h-11" variant="outline">
              {t('common.close')}
            </Button>
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function DetailsField({ label, values }: { label: string; values: readonly string[] }) {
  const { t } = useI18n()
  return (
    <div>
      <dt className="text-sm font-medium">{label}</dt>
      <dd className="text-sm text-muted-foreground [overflow-wrap:anywhere]">
        {values.length ? (
          <ul>
            {values.map((value) => (
              <li key={value}>{value}</li>
            ))}
          </ul>
        ) : (
          t('common.none')
        )}
      </dd>
    </div>
  )
}

function RoleDetails({ id }: { id: string }) {
  const { t } = useI18n()
  const detail = useNativeRole(id)
  if (detail.isPending) return <LoadingState rows={3} />
  if (detail.isError) {
    return <ErrorState error={detail.error} onRetry={() => void detail.refetch()} />
  }
  const role = detail.data
  return (
    <dl className="space-y-3">
      <DetailsField label={t('nativeDirectory.roleEnabled')} values={role.enabled_permissions} />
      <DetailsField label={t('nativeDirectory.roleDisabled')} values={role.disabled_permissions} />
      <DetailsField label={t('nativeDirectory.roleInherited')} values={role.role_ids} />
    </dl>
  )
}

function OAuthDetails({ id }: { id: string }) {
  const { t } = useI18n()
  const detail = useNativeOAuthClient(id)
  if (detail.isPending) return <LoadingState rows={3} />
  if (detail.isError) {
    return <ErrorState error={detail.error} onRetry={() => void detail.refetch()} />
  }
  const client = detail.data
  return (
    <dl className="space-y-3">
      <DetailsField
        label={t('nativeDirectory.description')}
        values={client.description ? [client.description] : []}
      />
      <DetailsField label={t('nativeDirectory.scopes')} values={client.scopes} />
      <DetailsField label={t('nativeDirectory.grantTypes')} values={client.grant_types} />
      <DetailsField label={t('nativeDirectory.redirectUris')} values={client.redirect_uris} />
      <DetailsField
        label={t('nativeDirectory.postLogoutRedirectUris')}
        values={client.post_logout_redirect_uris}
      />
      <DetailsField label={t('nativeDirectory.contacts')} values={client.contacts} />
    </dl>
  )
}

export function RolesTab({ search, onSearch }: DirectoryTabProps) {
  const { t } = useI18n()
  const page = search.page ?? 0
  const perPage = pageSize(search.per_page)
  const roles = useNativeRoles({ ...search, page, per_page: perPage })
  const data = currentTablePage(roles)
  const items = data?.items ?? []
  const columns: ColumnDef<RoleSummary>[] = [
    { id: 'description', header: t('nativeDirectory.roleDescription') },
    { id: 'permissions', header: t('nativeDirectory.rolePermissions'), dataType: 'number' },
  ]
  const controls = useRemoteTable<RoleSummary>('native-roles', columns, search, onSearch)

  return (
    <>
      <TableToolbar controls={controls} />
      <TableScroll label={t('nativeDirectory.roleTableRegion')}>
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-background [&_th]:bg-background">
            <TableRow>
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
            </TableRow>
          </TableHeader>
          <RemoteTableBody query={roles} columns={columns.length} empty={!items.length}>
            {items.map((role) => (
              <TableRow key={role.id}>
                <TableCell className="font-medium">
                  <DirectoryDetails
                    title={role.description}
                    description={t('nativeDirectory.roleHint')}
                  >
                    <RoleDetails id={role.id} />
                  </DirectoryDetails>
                </TableCell>
                <TableCell className="tabular-nums">{role.permission_count}</TableCell>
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
    </>
  )
}

export function OAuthClientsTab({ search, onSearch }: DirectoryTabProps) {
  const { t } = useI18n()
  const page = search.page ?? 0
  const perPage = pageSize(search.per_page)
  const clients = useNativeOAuthClients({ ...search, page, per_page: perPage })
  const data = currentTablePage(clients)
  const items = data?.items ?? []
  const columns: ColumnDef<OAuthClientSummary>[] = [
    { id: 'client_id', header: t('nativeDirectory.clientId') },
    {
      id: 'description',
      header: t('nativeDirectory.description'),
      className: 'hidden md:table-cell',
    },
    { id: 'scopes', header: t('nativeDirectory.scopes') },
    { id: 'grant_types', header: t('nativeDirectory.grantTypes') },
    { id: 'redirect_uris', header: t('nativeDirectory.redirectUris'), dataType: 'number' },
  ]
  const controls = useRemoteTable<OAuthClientSummary>(
    'native-oauth-clients',
    columns,
    search,
    onSearch,
  )

  return (
    <>
      <TableToolbar controls={controls} />
      <TableScroll label={t('nativeDirectory.oauthTableRegion')}>
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-background [&_th]:bg-background">
            <TableRow>
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
            </TableRow>
          </TableHeader>
          <RemoteTableBody query={clients} columns={columns.length} empty={!items.length}>
            {items.map((client) => (
              <TableRow key={client.id}>
                <TableCell className="font-medium">
                  <DirectoryDetails
                    title={client.client_id}
                    description={t('nativeDirectory.oauthHint')}
                  >
                    <OAuthDetails id={client.id} />
                  </DirectoryDetails>
                </TableCell>
                <TableCell className="hidden max-w-64 truncate md:table-cell">
                  {client.description || (
                    <span className="text-muted-foreground">{t('common.none')}</span>
                  )}
                </TableCell>
                <TableCell>{client.scopes.join(', ')}</TableCell>
                <TableCell>{client.grant_types.join(', ')}</TableCell>
                <TableCell className="tabular-nums">{client.redirect_uri_count}</TableCell>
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
    </>
  )
}
