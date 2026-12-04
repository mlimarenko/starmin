import { useQuery } from '@tanstack/react-query'
import { useCallback, useState } from 'react'
import { createFileRoute, redirect, useBlocker } from '@tanstack/react-router'

import { serverSettings } from '@/api/endpoints'
import { ServerSettingsEditor } from '@/components/server-settings'
import { ServerActions } from '@/components/server-actions'
import { ServerListeners } from '@/components/server-listeners'
import { ServerDiagnostics } from '@/components/server-diagnostics'
import { ServerLogs } from '@/components/server-logs'
import { ServerBlockedIps } from '@/components/server-blocked-ips'
import { ServerDomains } from '@/components/server-domains'
import { ServerTelemetry } from '@/components/server-telemetry'
import { ServerTls } from '@/components/server-tls'
import { ServerCluster } from '@/components/server-cluster'
import { LoadingState } from '@/components/data-state'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@piping-space/ui'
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
import { useI18n } from '@/i18n/provider'

const TABS = [
  'settings',
  'telemetry',
  'tls',
  'cluster',
  'actions',
  'diagnostics',
  'logs',
  'connections',
  'blocked-ips',
  'domains',
] as const
function parseTab(value: unknown): (typeof TABS)[number] {
  return TABS.find((tab) => tab === value) ?? 'settings'
}

export const Route = createFileRoute('/_app/server')({
  beforeLoad: ({ context }) => {
    if (!context.me.can_view_server) throw redirect({ to: '/' })
  },
  validateSearch: (search: Record<string, unknown>) => ({ tab: parseTab(search.tab) }),
  component: ServerPage,
})

function ServerPage() {
  const { t } = useI18n()
  const { me } = Route.useRouteContext()
  const { tab } = Route.useSearch()
  const navigate = Route.useNavigate()
  const [group, setGroup] = useState('jmap')
  const [reloadVersion, setReloadVersion] = useState(0)
  const [dirtySections, setDirtySections] = useState<Record<string, boolean>>({})
  const onDirtyChange = useCallback((section: string, dirty: boolean) => {
    setDirtySections((previous) =>
      previous[section] === dirty ? previous : { ...previous, [section]: dirty },
    )
  }, [])
  const dirty = Object.values(dirtySections).some(Boolean)
  const blocker = useBlocker({
    shouldBlockFn: ({ next }) => dirty && next.pathname !== '/server',
    enableBeforeUnload: dirty,
    withResolver: true,
  })
  const settings = useQuery({
    queryKey: ['server', 'settings'],
    queryFn: serverSettings,
    retry: false,
    enabled: me.can_view_server && (tab === 'settings' || tab === 'connections' || dirty),
  })
  const selectedGroup = settings.data?.settings.some((section) => section.section === group)
    ? group
    : (settings.data?.settings[0]?.section ?? group)
  const readSettings = () => {
    void settings.refetch()
  }
  return (
    <div className="flex h-full min-w-0 flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h1 className="text-lg font-semibold tracking-tight">{t('server.title')}</h1>
        <p className="text-sm text-muted-foreground">{t('server.subtitle')}</p>
      </div>
      <Tabs
        value={tab}
        onValueChange={(value) => {
          void navigate({ search: { tab: parseTab(value) } })
        }}
        className="min-h-0 flex-1"
      >
        <TabsList aria-label={t('server.title')}>
          {TABS.map((name) => (
            <TabsTrigger key={name} value={name}>
              {t('server.tabs.' + name)}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabsContent value="settings" forceMount className="min-w-0 data-[state=inactive]:hidden">
          <div className="flex min-w-0 flex-col gap-4">
            <p className="text-sm text-muted-foreground">{t('server.activationHint')}</p>
            <div className="flex flex-col gap-2 sm:flex-row sm:items-end sm:justify-between sm:gap-4">
              <div className="flex min-w-0 flex-col gap-1.5 sm:w-80">
                <Label htmlFor="server-section">{t('server.sectionLabel')}</Label>
                <Select value={selectedGroup} onValueChange={setGroup}>
                  <SelectTrigger id="server-section" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {settings.data?.settings.map((section) => (
                      <SelectItem key={section.section} value={section.section}>
                        {t('server.sections.' + section.section)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              <Button
                variant="outline"
                className="h-auto self-start whitespace-normal py-2 sm:self-end"
                disabled={settings.isFetching}
                onClick={readSettings}
              >
                {t('server.reread')}
              </Button>
            </div>
            {settings.isPending ? <LoadingState /> : null}
            {settings.isError ? (
              <p role="alert" className="text-sm text-destructive">
                {t('server.readError')}
              </p>
            ) : null}
            {settings.data?.settings.map((section) => (
              <div key={section.section} hidden={section.section !== selectedGroup}>
                <ServerSettingsEditor
                  initial={section}
                  canEdit={me.can_manage_server}
                  reloadVersion={reloadVersion}
                  onSaved={readSettings}
                  onDirtyChange={onDirtyChange}
                />
              </div>
            ))}
          </div>
        </TabsContent>
        <TabsContent value="telemetry" className="min-w-0">
          <ServerTelemetry canEdit={me.can_manage_server} reloadVersion={reloadVersion} />
        </TabsContent>
        <TabsContent value="tls" className="min-w-0">
          <ServerTls />
        </TabsContent>
        <TabsContent value="cluster" className="min-w-0">
          <ServerCluster />
        </TabsContent>
        <TabsContent value="actions" forceMount className="min-w-0 data-[state=inactive]:hidden">
          <ServerActions
            canRun={me.can_run_server_actions}
            onSettingsReloaded={() => {
              setReloadVersion((current) => current + 1)
              readSettings()
            }}
          />
        </TabsContent>
        <TabsContent
          value="diagnostics"
          forceMount
          className="min-w-0 data-[state=inactive]:hidden"
        >
          <ServerDiagnostics canRun={me.can_run_diagnostics} />
        </TabsContent>
        <TabsContent
          value="logs"
          forceMount
          className="flex min-h-0 min-w-0 flex-col data-[state=inactive]:hidden"
        >
          <ServerLogs active={tab === 'logs'} />
        </TabsContent>
        <TabsContent value="blocked-ips" className="flex min-h-0 min-w-0 flex-col">
          <ServerBlockedIps canUnblock={me.can_manage_server && me.can_run_server_actions} />
        </TabsContent>
        <TabsContent value="domains" className="min-w-0">
          <ServerDomains canEdit={me.can_manage_server} />
        </TabsContent>
        <TabsContent value="connections" className="min-w-0">
          <div className="flex min-w-0 flex-col gap-4">
            <Button
              variant="outline"
              className="self-start"
              disabled={settings.isFetching}
              onClick={readSettings}
            >
              {t('common.refresh')}
            </Button>
            {settings.isPending ? <LoadingState /> : null}
            {settings.isError ? (
              <p role="alert" className="text-sm text-destructive">
                {t('server.readError')}
              </p>
            ) : null}
            {settings.data ? <ServerListeners data={settings.data} /> : null}
          </div>
        </TabsContent>
      </Tabs>
      <AlertDialog
        open={blocker.status === 'blocked'}
        onOpenChange={(open) => {
          if (!open) blocker.reset?.()
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('server.unsavedTitle')}</AlertDialogTitle>
            <AlertDialogDescription>{t('server.unsavedBody')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel onClick={() => blocker.reset?.()}>
              {t('server.stay')}
            </AlertDialogCancel>
            <AlertDialogAction onClick={() => blocker.proceed?.()}>
              {t('server.leave')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
}
