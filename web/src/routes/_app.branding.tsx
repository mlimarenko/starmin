import { createFileRoute, redirect } from '@tanstack/react-router'

import { meQuery, useBrandingSettings } from '@/api/queries'
import { BrandingSettingsForm } from '@/components/branding-settings'
import { ErrorState, LoadingState } from '@/components/data-state'
import { useI18n } from '@/i18n/provider'

export const Route = createFileRoute('/_app/branding')({
  beforeLoad: async ({ context }) => {
    const me = await context.queryClient.ensureQueryData(meQuery)
    if (!me.can_manage_branding) throw redirect({ to: '/mailboxes' })
  },
  component: BrandingPage,
})

function BrandingPage() {
  const { t } = useI18n()
  const query = useBrandingSettings()
  return (
    <div className="flex min-w-0 max-w-4xl flex-col gap-4">
      <div>
        <h1 className="text-lg font-semibold tracking-tight">{t('branding.title')}</h1>
        <p className="text-sm text-muted-foreground">{t('branding.subtitle')}</p>
      </div>
      {query.isError ? (
        <ErrorState error={query.error} onRetry={() => void query.refetch()} />
      ) : query.isLoading || !query.data ? (
        <LoadingState />
      ) : (
        <BrandingSettingsForm key={JSON.stringify(query.data.settings)} view={query.data} />
      )}
    </div>
  )
}
