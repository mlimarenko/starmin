import { useRef, useState } from 'react'
import { createFileRoute } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'

import type { ApiToken, CreatedToken } from '@/api/endpoints'
import { queryKeys, tokensQuery, useRevokeToken } from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
import { TokenCreateDialog } from '@/components/token-create-dialog'
import { LocalDataTable } from '@/components/table/controls'
import type { ColumnDef } from '@/components/table/types'
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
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
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useI18n } from '@/i18n/provider'

export const Route = createFileRoute('/_app/tokens')({ component: TokensPage })

function TokenSecretDialog({ token, onClose }: { token: CreatedToken; onClose: () => void }) {
  const { t } = useI18n()
  const [revealed, setRevealed] = useState(false)
  const acknowledge = useRef<HTMLButtonElement>(null)
  return (
    // The one-time secret is only dismissed by an explicit acknowledgement: no
    // icon, Escape key or outside click may close the dialog and lose the token.
    <Dialog open>
      <DialogContent
        showCloseButton={false}
        onEscapeKeyDown={(event) => event.preventDefault()}
        onInteractOutside={(event) => event.preventDefault()}
        onOpenAutoFocus={(event) => {
          event.preventDefault()
          acknowledge.current?.focus()
        }}
      >
        <DialogHeader>
          <DialogTitle>{t('tokens.created')}</DialogTitle>
          <DialogDescription>{t('tokens.oneTime')}</DialogDescription>
        </DialogHeader>
        <Label htmlFor="new-token-secret">{t('tokens.secret')}</Label>
        <Input
          id="new-token-secret"
          type={revealed ? 'text' : 'password'}
          value={token.secret}
          readOnly
          autoComplete="off"
          spellCheck={false}
          className="font-mono"
        />
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" onClick={() => setRevealed((current) => !current)}>
            {t(revealed ? 'tokens.hide' : 'tokens.reveal')}
          </Button>
          <Button
            variant="outline"
            onClick={() => {
              void navigator.clipboard.writeText(token.secret).then(
                () => toast.success(t('tokens.copied')),
                () => toast.error(t('tokens.copyFailed')),
              )
            }}
          >
            {t('common.copy')}
          </Button>
        </div>
        <p className="text-sm text-muted-foreground">{t('tokens.authorizationHint')}</p>
        <DialogFooter>
          <Button ref={acknowledge} onClick={onClose}>
            {t('tokens.secretSaved')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function TokensPage() {
  const { t, lang, formatError } = useI18n()
  const tokens = useQuery(tokensQuery)
  const queryClient = useQueryClient()
  const revoke = useRevokeToken()
  const [creating, setCreating] = useState(false)
  const [secret, setSecret] = useState<CreatedToken | null>(null)
  const [revoking, setRevoking] = useState<ApiToken | null>(null)
  const now = tokens.dataUpdatedAt
  const status = (token: ApiToken) =>
    token.revoked_at ? 'revoked' : Date.parse(token.expires_at) <= now ? 'expired' : 'active'
  const formatDate = (value: string) =>
    new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeStyle: 'short' }).format(
      new Date(value),
    )
  const columns: ColumnDef<ApiToken>[] = [
    { id: 'name', header: t('tokens.name'), className: 'max-w-48 whitespace-normal break-words' },
    {
      id: 'capabilities',
      header: t('tokens.permissions'),
      dataType: 'string-array',
      filterLabel: (value) => t(`tokens.capabilities.${value}`),
      className: 'max-w-96 whitespace-normal',
      cell: (token) => token.capabilities.map((id) => t(`tokens.capabilities.${id}`)).join(', '),
    },
    {
      id: 'created_at',
      header: t('tokens.createdAt'),
      dataType: 'date',
      cell: (token) => formatDate(token.created_at),
    },
    {
      id: 'expires_at',
      header: t('tokens.expiresAt'),
      dataType: 'date',
      cell: (token) => formatDate(token.expires_at),
    },
    {
      id: 'status',
      header: t('tokens.status'),
      accessor: status,
      filterLabel: (value) => t(`tokens.statuses.${value}`),
      cell: (token) => (
        <Badge variant={status(token) === 'active' ? 'secondary' : 'outline'}>
          {t(`tokens.statuses.${status(token)}`)}
        </Badge>
      ),
    },
  ]
  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-lg font-semibold tracking-tight">{t('tokens.title')}</h1>
        <Button
          disabled={!tokens.data || tokens.isFetching}
          onClick={() => {
            void tokens.refetch().then(({ isError }) => {
              if (!isError) setCreating(true)
            })
          }}
        >
          {t('tokens.create')}
        </Button>
      </div>
      <p className="max-w-3xl text-sm text-muted-foreground">{t('tokens.intro')}</p>
      {tokens.isError ? (
        <ErrorState error={tokens.error} onRetry={() => void tokens.refetch()} />
      ) : tokens.isPending ? (
        <LoadingState />
      ) : (
        <>
          <div className="grid min-w-0 gap-4 lg:grid-cols-2">
            <section
              className="flex min-w-0 flex-col gap-2 rounded-md border p-4"
              aria-labelledby="rest-api-title"
            >
              <h2 id="rest-api-title" className="font-semibold">
                {t('tokens.restTitle')}
              </h2>
              <p className="text-sm text-muted-foreground">{t('tokens.authorizationHint')}</p>
              <div className="flex flex-wrap gap-2">
                <Button asChild variant="outline" size="sm">
                  <a href={tokens.data.swagger_url} target="_blank" rel="noopener noreferrer">
                    {t('tokens.swagger')}
                  </a>
                </Button>
                <Button asChild variant="outline" size="sm">
                  <a href={tokens.data.openapi_url} target="_blank" rel="noopener noreferrer">
                    {t('tokens.openapi')}
                  </a>
                </Button>
              </div>
              <pre
                className="overflow-x-auto rounded-md bg-muted p-2 text-xs"
                aria-label={t('tokens.restExample')}
              >
                {`curl --fail --show-error \\\n  --header "Authorization: Bearer \${STARMIN_TOKEN}" \\\n  "${tokens.data.api_url}/accounts?per_page=25"`}
              </pre>
              <p className="text-sm text-muted-foreground">{t('tokens.docsHint')}</p>
            </section>
            <section
              className="flex min-w-0 flex-col gap-2 rounded-md border p-4"
              aria-labelledby="mcp-title"
            >
              <h2 id="mcp-title" className="font-semibold">
                {t('tokens.mcpTitle')}
              </h2>
              <Label htmlFor="mcp-endpoint">{t('tokens.endpoint')}</Label>
              <Input
                id="mcp-endpoint"
                value={tokens.data.mcp_url}
                readOnly
                className="min-w-0 font-mono text-xs"
              />
              <p className="text-sm text-muted-foreground">{t('tokens.connectionHint')}</p>
              <pre
                className="overflow-x-auto rounded-md bg-muted p-2 text-xs"
                aria-label={t('tokens.config')}
              >
                {JSON.stringify(
                  {
                    mcpServers: {
                      starmin: {
                        url: tokens.data.mcp_url,
                        headers: { Authorization: 'Bearer ${STARMIN_TOKEN}' },
                      },
                    },
                  },
                  null,
                  2,
                )}
              </pre>
            </section>
          </div>
          <LocalDataTable
            data={tokens.data.items}
            columns={columns}
            rowKey={(token) => String(token.id)}
            renderActions={(token) =>
              status(token) === 'active' ? (
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => {
                    revoke.reset()
                    setRevoking(token)
                  }}
                >
                  {t('tokens.revoke')}
                </Button>
              ) : null
            }
          />
          {creating ? (
            <TokenCreateDialog
              capabilities={tokens.data.capabilities}
              onClose={() => setCreating(false)}
              onCreated={(created) => {
                setCreating(false)
                setSecret(created)
                void queryClient.invalidateQueries({ queryKey: queryKeys.tokens })
                void queryClient.invalidateQueries({ queryKey: ['audit'] })
              }}
            />
          ) : null}
        </>
      )}
      {secret ? <TokenSecretDialog token={secret} onClose={() => setSecret(null)} /> : null}
      {revoking ? (
        <AlertDialog
          open
          onOpenChange={(open) => {
            if (!open && !revoke.isPending) setRevoking(null)
          }}
        >
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>
                {t('tokens.revokeTitle', { name: revoking.name })}
              </AlertDialogTitle>
              <AlertDialogDescription>{t('tokens.revokeHint')}</AlertDialogDescription>
            </AlertDialogHeader>
            {revoke.isError ? (
              <p role="alert" className="text-sm text-destructive">
                {formatError(revoke.error)}
              </p>
            ) : null}
            <AlertDialogFooter>
              <AlertDialogCancel disabled={revoke.isPending}>
                {t('common.cancel')}
              </AlertDialogCancel>
              <Button
                variant="destructive"
                disabled={revoke.isPending}
                onClick={() =>
                  revoke.mutate(revoking.id, {
                    onSuccess: () => {
                      setRevoking(null)
                      toast.success(t('tokens.revoked'))
                    },
                  })
                }
              >
                {t('tokens.revoke')}
              </Button>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      ) : null}
    </div>
  )
}
