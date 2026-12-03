import { useState } from 'react'

import { useQuery } from '@tanstack/react-query'
import { createFileRoute } from '@tanstack/react-router'

import { meQuery } from '@/api/queries'
import { SpamTabSection } from '@/components/spam-sections'
import { DEFAULT_SPAM_TAB, SPAM_TABS, parseSpamTab } from '@/components/spam-tabs'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { useI18n } from '@/i18n/provider'

export const Route = createFileRoute('/_app/spam')({
  validateSearch: (search: Record<string, unknown>) => ({ tab: parseSpamTab(search.tab) }),
  component: SpamPage,
})

function SpamPage() {
  const { t } = useI18n()
  const { tab } = Route.useSearch()
  const navigate = Route.useNavigate()
  const me = useQuery(meQuery)
  const canEdit = me.data?.can_manage_spam ?? false
  // Editable tabs acquire drafts only after their first visit, then retain them across history.
  const [mounted, setMounted] = useState(() => new Set<string>())
  if (!mounted.has(tab)) {
    setMounted((previous) => new Set(previous).add(tab))
  }
  const onTabChange = (value: string) => {
    const next = parseSpamTab(value)
    void navigate({ search: { tab: next } })
  }

  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div>
        <h1 className="text-lg font-semibold tracking-tight">{t('spam.title')}</h1>
        <p className="text-sm text-muted-foreground">{t('spam.subtitle')}</p>
      </div>

      {me.data && !canEdit && tab !== DEFAULT_SPAM_TAB ? (
        <p className="text-sm text-muted-foreground">{t('spam.readOnlyHint')}</p>
      ) : null}

      <details className="rounded-lg border px-4 py-3 text-sm">
        <summary className="cursor-pointer font-medium focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-ring">
          {t('spam.guide.title')}
        </summary>
        <ol className="mt-3 list-decimal space-y-2 pl-5 text-muted-foreground">
          <li>{t('spam.guide.signals')}</li>
          <li>{t('spam.guide.actions')}</li>
          <li>{t('spam.guide.diagnose')}</li>
        </ol>
      </details>

      <Tabs value={tab} onValueChange={onTabChange}>
        <div className="w-full min-w-0 overflow-x-auto overflow-y-hidden">
          <TabsList className="flex w-max">
            {SPAM_TABS.map((id) => (
              <TabsTrigger key={id} value={id}>
                {t(`spam.tabs.${id}`)}
              </TabsTrigger>
            ))}
          </TabsList>
        </div>
        {SPAM_TABS.map((id) => {
          const keep = mounted.has(id)
          const active = id === tab
          return (
            <TabsContent
              key={id}
              value={id}
              forceMount={keep ? true : undefined}
              hidden={!active}
              className="min-w-0"
            >
              {active || keep ? (
                <div className="flex min-w-0 flex-col gap-3">
                  <p className="text-sm text-muted-foreground">{t(`spam.guide.tabs.${id}`)}</p>
                  <SpamTabSection id={id} canEdit={canEdit} active={active} />
                </div>
              ) : null}
            </TabsContent>
          )
        })}
      </Tabs>
    </div>
  )
}
