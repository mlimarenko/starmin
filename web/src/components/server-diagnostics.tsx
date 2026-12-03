import { useState } from 'react'
import { useMutation } from '@tanstack/react-query'

import { runServerDiagnostic } from '@/api/endpoints'
import type { DiagnosticsResult } from '@/api/endpoints'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from '@/components/ui/alert-dialog'
import { useI18n } from '@/i18n/provider'

type Fixture = Parameters<typeof runServerDiagnostic>[0]
const FIXTURES = ['spam-basic', 'spam-gtube', 'dmarc-basic'] as const satisfies readonly Fixture[]

function DiagnosticResult({ result }: { result: DiagnosticsResult }) {
  const { t } = useI18n()
  const auth = (value: string) => t('server.diagnostics.auth.' + value)
  const values: [string, string | number][] =
    result.kind === 'spam'
      ? [
          ['result', t('server.diagnostics.verdicts.' + result.result)],
          ['score', result.score],
          ['tags', result.tag_count],
        ]
      : [
          ['spfEhlo', auth(result.spf_ehlo_result)],
          ['spfFrom', auth(result.spf_mail_from_result)],
          ['reverseIp', auth(result.ip_rev_result)],
          ['dkim', result.dkim_results.map(auth).join(', ') || t('common.none')],
          ['dkimPass', t(result.dkim_pass ? 'common.yes' : 'common.no')],
          ['dkim2', auth(result.dkim2_result)],
          ['dkim2Pass', t(result.dkim2_pass ? 'common.yes' : 'common.no')],
          ['arc', auth(result.arc_result)],
          ['dmarc', auth(result.dmarc_result)],
          ['dmarcPass', t(result.dmarc_pass ? 'common.yes' : 'common.no')],
          ['policy', t('server.diagnostics.policies.' + result.dmarc_policy)],
          ['elapsed', result.elapsed],
        ]
  return (
    <section className="flex flex-col gap-2" aria-label={t('server.diagnostics.result')}>
      <h3 className="text-sm font-medium">{t('server.diagnostics.names.' + result.fixture)}</h3>
      <dl className="grid min-w-0 gap-x-4 gap-y-2 sm:grid-cols-2">
        {values.map(([key, value]) => (
          <div key={key} className="flex min-w-0 flex-col gap-1 rounded-md bg-muted p-2 text-sm">
            <dt className="text-muted-foreground">{t('server.diagnostics.' + key)}</dt>
            <dd className="break-words">{value}</dd>
          </div>
        ))}
      </dl>
    </section>
  )
}

export function ServerDiagnostics({ canRun }: { canRun: boolean }) {
  const { t } = useI18n()
  const [fixture, setFixture] = useState<Fixture>('spam-basic')
  const diagnostic = useMutation({ mutationFn: runServerDiagnostic, retry: false })
  return (
    <section className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 className="text-base font-semibold">{t('server.diagnostics.title')}</h2>
        <p className="text-sm text-muted-foreground">{t('server.diagnostics.hint')}</p>
      </div>
      <div className="flex flex-col gap-2 sm:flex-row sm:items-end sm:gap-4">
        <div className="flex min-w-0 flex-col gap-1.5 sm:w-80">
          <Label htmlFor="server-diagnostic">{t('server.diagnostics.probe')}</Label>
          <Select
            value={fixture}
            disabled={!canRun || diagnostic.isPending}
            onValueChange={(value) => {
              const selected = FIXTURES.find((item) => item === value)
              if (selected) {
                setFixture(selected)
                diagnostic.reset()
              }
            }}
          >
            <SelectTrigger id="server-diagnostic" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {FIXTURES.map((name) => (
                <SelectItem key={name} value={name}>
                  {t('server.diagnostics.names.' + name)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <AlertDialog>
          <AlertDialogTrigger asChild>
            <Button disabled={!canRun || diagnostic.isPending} className="self-start sm:self-end">
              {t('server.diagnostics.run')}
            </Button>
          </AlertDialogTrigger>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>
                {t('server.diagnostics.confirm', {
                  probe: t('server.diagnostics.names.' + fixture),
                })}
              </AlertDialogTitle>
              <AlertDialogDescription>{t('server.diagnostics.hint')}</AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
              <AlertDialogAction
                disabled={!canRun || diagnostic.isPending}
                onClick={() => {
                  if (canRun && !diagnostic.isPending) diagnostic.mutate(fixture)
                }}
              >
                {t('common.confirm')}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
      {!canRun ? <p className="text-sm text-muted-foreground">{t('server.readOnly')}</p> : null}
      {diagnostic.isPending ? (
        <p role="status" className="text-sm">
          {t('server.diagnostics.pending')}
        </p>
      ) : null}
      {diagnostic.isError ? (
        <p role="alert" className="text-sm text-destructive">
          {t('server.diagnostics.error')}
        </p>
      ) : null}
      {diagnostic.isSuccess ? <DiagnosticResult result={diagnostic.data} /> : null}
    </section>
  )
}
