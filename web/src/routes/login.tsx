import { useState } from 'react'

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { createFileRoute, useRouter } from '@tanstack/react-router'

import { authLogin } from '@/api/endpoints'
import { authConfigQuery } from '@/api/queries'
import { ErrorState } from '@/components/data-state'
import { SignInLayout } from '@/components/sign-in-layout'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useI18n } from '@/i18n/provider'
import { adminPath } from '@/lib/admin-path'

interface LoginSearch {
  error?: string
  return_to?: string
}

export const Route = createFileRoute('/login')({
  validateSearch: (search: Record<string, unknown>): LoginSearch => ({
    error: typeof search.error === 'string' ? search.error : undefined,
    return_to: typeof search.return_to === 'string' ? search.return_to : undefined,
  }),
  component: LoginPage,
})

function LoginPage() {
  const { t, translateCode, formatError } = useI18n()
  const router = useRouter()
  const queryClient = useQueryClient()
  const search = Route.useSearch()
  const config = useQuery(authConfigQuery)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')

  const login = useMutation({
    mutationFn: () => authLogin(username, password),
    onSuccess: async () => {
      queryClient.clear()
      await router.invalidate()
      window.location.assign(adminPath('/mailboxes'))
    },
  })

  const ssoError = search.error
    ? (translateCode(search.error) ?? t('auth.ssoFailed', { code: search.error }))
    : null

  const target = search.return_to ?? adminPath('/mailboxes')
  const ssoHref = adminPath(`/api/v1/auth/sso/start?return_to=${encodeURIComponent(target)}`)

  return (
    <SignInLayout title={t('auth.signInTitle')} description={t('auth.signInSubtitle')}>
      {ssoError ? (
        <Alert variant="destructive">
          <AlertDescription>{ssoError}</AlertDescription>
        </Alert>
      ) : null}

      {config.isLoading ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t('common.loading')}
        </p>
      ) : config.isError ? (
        <ErrorState
          error={config.error}
          onRetry={() => void config.refetch()}
          retrying={config.isFetching}
        />
      ) : (
        <>
          {config.data?.local ? (
            <form
              className="flex flex-col gap-3"
              aria-describedby={login.isError ? 'login-error' : undefined}
              onSubmit={(event) => {
                event.preventDefault()
                if (!login.isPending) login.mutate()
              }}
            >
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="username">{t('auth.username')}</Label>
                <Input
                  id="username"
                  name="username"
                  className="min-h-11"
                  autoComplete="username"
                  autoFocus
                  required
                  value={username}
                  onChange={(event) => setUsername(event.target.value)}
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="password">{t('auth.password')}</Label>
                <Input
                  id="password"
                  name="password"
                  className="min-h-11"
                  type="password"
                  autoComplete="current-password"
                  required
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                />
              </div>
              {login.isError ? (
                <Alert id="login-error" variant="destructive">
                  <AlertDescription>{formatError(login.error)}</AlertDescription>
                </Alert>
              ) : null}
              <Button className="min-h-11" type="submit" disabled={login.isPending}>
                {login.isPending ? t('auth.signingIn') : t('auth.signIn')}
              </Button>
            </form>
          ) : (
            <p className="text-sm text-muted-foreground">{t('auth.localDisabled')}</p>
          )}

          {config.data?.sso ? (
            <Button className="min-h-11" variant="outline" asChild>
              <a href={ssoHref}>{config.data.sso}</a>
            </Button>
          ) : null}

          {!config.data?.local && !config.data?.sso ? (
            <p className="text-sm text-muted-foreground">{t('auth.noMethods')}</p>
          ) : null}
        </>
      )}
    </SignInLayout>
  )
}
