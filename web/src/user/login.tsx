import { useQuery } from '@tanstack/react-query'

import { ErrorState } from '@/components/data-state'
import { SignInLayout } from '@/components/sign-in-layout'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { useI18n } from '@/i18n/provider'
import { userAuthConfigQuery } from './session'

/** Mounted at /sign-in; /login belongs to the native mail-server authorization UI. */
export function LoginPage() {
  const { t, translateCode } = useI18n()
  const config = useQuery(userAuthConfigQuery)
  const failed = new URLSearchParams(window.location.search).has('error')

  return (
    <SignInLayout title={t('auth.signInTitle')} description={t('auth.mailSubtitle')}>
      {failed ? (
        <Alert variant="destructive">
          <AlertDescription>{translateCode('auth.required') ?? t('auth.signIn')}</AlertDescription>
        </Alert>
      ) : null}
      {config.isPending ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t('common.loading')}
        </p>
      ) : config.isError ? (
        <ErrorState
          error={config.error}
          onRetry={() => void config.refetch()}
          retrying={config.isFetching}
        />
      ) : config.data?.configured ? (
        <Button className="min-h-11" asChild>
          <a href="/api/v1/auth/sso/start">{t('auth.signIn')}</a>
        </Button>
      ) : (
        <p className="text-sm text-muted-foreground">{t('auth.noMethods')}</p>
      )}
    </SignInLayout>
  )
}
