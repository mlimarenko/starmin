import { useState } from 'react'
import type { ReactNode } from 'react'

import type { UseQueryResult } from '@tanstack/react-query'

import type {
  ClassifierView,
  DnsblView,
  FileExtension,
  LlmView,
  PyzorView,
  SpamExpression,
  SpamRule,
  SpamTag,
} from '@/api/endpoints'
import * as api from '@/api/endpoints'
import {
  useSpamClassifier,
  useSpamDnsbl,
  useSpamFileExtensions,
  useSpamLlm,
  useSpamPyzor,
  useSpamRules,
  useSpamSettings,
  useSpamTags,
  useSpamMutation,
} from '@/api/queries'
import { EmptyState, ErrorState, LoadingState } from '@/components/data-state'
import { SpamRuleForm, SpamSettingsForm } from '@/components/spam-settings'
import { SpamCreateSheet, SpamDeleteButton } from '@/components/spam-entry-controls'
import {
  SpamRuleCreateForm,
  SpamTagForm,
  SpamDnsblServerForm,
  SpamFileExtensionForm,
} from '@/components/spam-entry-forms'
import {
  SpamDnsblSettingsForm,
  SpamClassifierForm,
  SpamPyzorForm,
} from '@/components/spam-service-forms'
import { LocalDataTable } from '@/components/table/controls'
import type { ColumnDef } from '@/components/table/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import { useI18n } from '@/i18n/provider'
import type { RuleDraft } from '@/lib/spam'
import { useSpamDrafts } from '@/lib/use-spam-drafts'

import type { SpamTab } from './spam-tabs'

/** Render one confirmed expression as readable branches plus its otherwise action. */
function ExpressionView({ expression }: { expression: SpamExpression | null }) {
  const { t } = useI18n()
  if (!expression) return <span className="text-muted-foreground">{t('spam.notSet')}</span>
  return (
    <div className="flex flex-col gap-2">
      {expression.branches.length ? (
        <div className="flex flex-col gap-1">
          <span className="text-xs font-medium text-muted-foreground">
            {t('spam.expression.branches')}
          </span>
          <ul className="flex flex-col gap-1">
            {expression.branches.map((branch, index) => (
              <li key={index} className="flex min-w-0 flex-wrap items-baseline gap-2 text-sm">
                <code className="min-w-0 max-w-full rounded bg-muted px-1.5 py-0.5 break-all whitespace-pre-wrap">
                  {branch.condition}
                </code>
                <span aria-hidden>→</span>
                <code className="min-w-0 max-w-full rounded bg-muted px-1.5 py-0.5 break-all whitespace-pre-wrap">
                  {branch.value}
                </code>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      <div className="flex flex-col gap-1">
        <span className="text-xs font-medium text-muted-foreground">
          {t('spam.expression.otherwise')}
        </span>
        <code className="min-w-0 rounded bg-muted px-1.5 py-0.5 text-sm break-all whitespace-pre-wrap">
          {expression.otherwise}
        </code>
      </div>
    </div>
  )
}

/** Native expressions remain exact; explain their structure without inventing semantics. */
function ExpressionDetails({ expression }: { expression: SpamExpression | null }) {
  const { t } = useI18n()
  return (
    <details className="rounded-md border p-3">
      <summary className="cursor-pointer text-sm font-medium focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-ring">
        {t('spam.guide.expressionTitle')}
      </summary>
      <p className="my-2 text-xs text-muted-foreground">{t('spam.guide.expressionHint')}</p>
      <ExpressionView expression={expression} />
    </details>
  )
}

function Section<T>({
  title,
  query,
  children,
}: {
  title: string
  query: UseQueryResult<T>
  children: (data: T) => ReactNode
}) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
      </CardHeader>
      <CardContent>
        {query.isError ? (
          <ErrorState error={query.error} onRetry={() => void query.refetch()} />
        ) : null}
        {query.data !== undefined ? (
          children(query.data)
        ) : !query.isError ? (
          <LoadingState rows={3} />
        ) : null}
      </CardContent>
    </Card>
  )
}
function YesNo({ value }: { value: boolean }) {
  const { t } = useI18n()
  return (
    <Badge variant={value ? 'secondary' : 'outline'}>{t(value ? 'common.yes' : 'common.no')}</Badge>
  )
}
function NotConfigured() {
  const { t } = useI18n()
  return <EmptyState message={t('spam.notConfigured')} />
}
function DefinitionList({ rows }: { rows: Array<[string, ReactNode]> }) {
  return (
    <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-2">
      {rows.map(([label, value]) => (
        <div key={label} className="flex items-baseline justify-between gap-3">
          <dt className="text-muted-foreground">{label}</dt>
          <dd className="text-right font-medium tabular-nums">{value}</dd>
        </div>
      ))}
    </dl>
  )
}
/** Vertical detail rows for the narrow side sheet. */
function DetailList({ rows }: { rows: Array<[string, ReactNode]> }) {
  return (
    <dl className="flex flex-col gap-3 text-sm">
      {rows.map(([label, value]) => (
        <div key={label} className="flex min-w-0 flex-col gap-1">
          <dt className="text-xs font-medium text-muted-foreground">{label}</dt>
          <dd className="min-w-0 break-words">{value}</dd>
        </div>
      ))}
    </dl>
  )
}
function Missing() {
  return <span className="text-muted-foreground">—</span>
}
/** The native rule variants the UI ships a translation for; anything else stays verbatim. */
const RULE_KINDS = new Set(['Any', 'Url', 'Domain', 'Email', 'Ip', 'Header', 'Body'])

export function SpamRulesSection({
  query,
  canEdit = false,
  active = true,
}: {
  query: UseQueryResult<SpamRule[]>
  canEdit?: boolean
  active?: boolean
}) {
  const { t } = useI18n()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [drafts, setDrafts] = useState<Record<string, Partial<RuleDraft>>>({})
  const remove = useSpamMutation(api.deleteSpamRule)
  const createDraft = useSpamDrafts()
  const kindLabel = (value: string) =>
    RULE_KINDS.has(value) ? t(`spam.rules.kinds.${value}`) : value
  return (
    <Section title={t('spam.rules.title')} query={query}>
      {(data) => {
        const rules = data
        const selected = rules.find((rule) => rule.id === selectedId) ?? null
        const columns: ColumnDef<SpamRule>[] = [
          {
            id: 'name',
            header: t('spam.rules.name'),
            cell: (row) => (
              <Button
                variant="link"
                size="sm"
                className="h-auto max-w-64 justify-start p-0 text-left font-medium whitespace-normal"
                aria-label={`${t('spam.details.open')}: ${row.name}`}
                onClick={() => setSelectedId(row.id)}
              >
                {row.name}
              </Button>
            ),
          },
          {
            id: 'description',
            header: t('spam.rules.description'),
            className: 'max-w-80 whitespace-normal',
            cell: (row) =>
              row.description ? (
                <span className="break-words">{row.description}</span>
              ) : (
                <Missing />
              ),
          },
          {
            id: 'kind',
            header: t('spam.rules.kind'),
            filterLabel: kindLabel,
            cell: (row) => kindLabel(row.kind),
          },
          { id: 'priority', header: t('spam.rules.priority'), dataType: 'number' },
          {
            id: 'enable',
            header: t('spam.rules.enabled'),
            dataType: 'boolean',
            cell: (row) => <YesNo value={row.enable} />,
          },
        ]
        return (
          <>
            {canEdit ? (
              <SpamCreateSheet title={t('spam.rules.title')} active={active}>
                {(close) => (
                  <SpamRuleCreateForm onSaved={close} draftState={createDraft('create')} />
                )}
              </SpamCreateSheet>
            ) : null}
            <LocalDataTable
              data={rules}
              emptyMessage={t('spam.rules.empty')}
              rowKey={(row) => row.id}
              columns={columns}
              selectable
              exportFilename="spam-rules"
            />
            <Sheet
              open={active && selected !== null}
              onOpenChange={(open) => {
                if (!open) setSelectedId(null)
              }}
            >
              <SheetContent className="w-full overflow-y-auto sm:max-w-xl">
                {selected ? (
                  <>
                    <SheetHeader>
                      <SheetTitle className="break-all pr-6">{selected.name}</SheetTitle>
                      <SheetDescription>
                        {RULE_KINDS.has(selected.kind)
                          ? t(`spam.guide.kinds.${selected.kind}`)
                          : t('spam.guide.unknownKind')}
                      </SheetDescription>
                    </SheetHeader>
                    <div className="flex flex-col gap-4 px-4 pb-4">
                      {canEdit ? (
                        <SpamRuleForm
                          key={selected.id}
                          rule={selected}
                          draft={drafts[selected.id] ?? {}}
                          onDraft={(draft) =>
                            setDrafts((current) => {
                              const next = { ...current }
                              if (Object.keys(draft).length) next[selected.id] = draft
                              else delete next[selected.id]
                              return next
                            })
                          }
                          onSaved={(fresh) => setSelectedId(fresh.id)}
                        />
                      ) : null}
                      <DetailList
                        rows={[
                          [
                            t('spam.rules.description'),
                            selected.description ? (
                              <span className="break-words">{selected.description}</span>
                            ) : (
                              <span className="text-muted-foreground">
                                {t('spam.guide.noDescription')}
                              </span>
                            ),
                          ],
                          [
                            t('spam.rules.condition'),
                            <ExpressionDetails expression={selected.condition ?? null} />,
                          ],
                          [t('spam.rules.priority'), String(selected.priority)],
                          [t('spam.rules.enabled'), <YesNo value={selected.enable} />],
                          [t('spam.details.variant'), <code>{selected.kind}</code>],
                          [
                            t('spam.details.identifier'),
                            <code className="break-all">{selected.id}</code>,
                          ],
                        ]}
                      />
                      {canEdit ? (
                        <SpamDeleteButton
                          name={selected.name}
                          onDelete={() => remove.mutateAsync(selected.id)}
                          onDeleted={() => setSelectedId(null)}
                        />
                      ) : null}
                    </div>
                  </>
                ) : null}
              </SheetContent>
            </Sheet>
          </>
        )
      }}
    </Section>
  )
}

/** The native tag actions the UI ships a translation for; anything else stays verbatim. */
const TAG_ACTIONS = new Set(['Score', 'Discard', 'Reject'])

export function SpamTagsSection({
  query,
  canEdit = false,
  active = true,
}: {
  query: UseQueryResult<SpamTag[]>
  canEdit?: boolean
  active?: boolean
}) {
  const { t } = useI18n()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const remove = useSpamMutation(api.deleteSpamTag)
  const draftFor = useSpamDrafts()
  const kindLabel = (value: string) =>
    TAG_ACTIONS.has(value) ? t('spam.tags.kinds.' + value) : value
  return (
    <Section title={t('spam.tags.title')} query={query}>
      {(tags) => {
        const selected = tags.find((tag) => tag.id === selectedId)
        return (
          <div className="flex flex-col gap-4">
            {canEdit ? (
              <SpamCreateSheet title={t('spam.tags.title')} active={active}>
                {(close) => <SpamTagForm onSaved={close} draftState={draftFor('create')} />}
              </SpamCreateSheet>
            ) : null}
            <LocalDataTable
              data={tags}
              emptyMessage={t('spam.tags.empty')}
              rowKey={(row) => row.id}
              selectable
              exportFilename="spam-tags"
              columns={[
                {
                  id: 'tag',
                  header: t('spam.tags.tag'),
                  cell: (row) =>
                    canEdit ? (
                      <Button
                        variant="link"
                        size="sm"
                        className="h-auto max-w-64 p-0 text-left break-all whitespace-normal"
                        aria-label={t('spam.editor.edit') + ': ' + row.tag}
                        onClick={() => setSelectedId(row.id)}
                      >
                        {row.tag}
                      </Button>
                    ) : (
                      row.tag
                    ),
                },
                {
                  id: 'kind',
                  header: t('spam.tags.kind'),
                  filterLabel: kindLabel,
                  cell: (row) => kindLabel(row.kind),
                },
                {
                  id: 'score',
                  header: t('spam.tags.score'),
                  dataType: 'number',
                  cell: (row) => (row.score == null ? <Missing /> : String(row.score)),
                },
              ]}
            />
            <p className="text-xs text-muted-foreground">{t('spam.tags.hint')}</p>
            <Sheet
              open={active && canEdit && selected !== undefined}
              onOpenChange={(open) => {
                if (!open) setSelectedId(null)
              }}
            >
              <SheetContent className="w-full overflow-y-auto sm:max-w-xl">
                {selected ? (
                  <>
                    <SheetHeader>
                      <SheetTitle className="break-all pr-6">{selected.tag}</SheetTitle>
                      <SheetDescription>{t('spam.editor.changeHint')}</SheetDescription>
                    </SheetHeader>
                    <div className="flex min-w-0 flex-col gap-4 px-4 pb-4">
                      <SpamTagForm
                        key={selected.id}
                        entry={selected}
                        draftState={draftFor(selected.id)}
                      />
                      <SpamDeleteButton
                        name={selected.tag}
                        onDelete={() => remove.mutateAsync(selected.id)}
                        onDeleted={() => setSelectedId(null)}
                      />
                    </div>
                  </>
                ) : null}
              </SheetContent>
            </Sheet>
          </div>
        )
      }}
    </Section>
  )
}

export function SpamDnsblSection({
  query,
  canEdit = false,
  active = true,
}: {
  query: UseQueryResult<DnsblView>
  canEdit?: boolean
  active?: boolean
}) {
  const { t } = useI18n()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const remove = useSpamMutation(api.deleteSpamDnsblServer)
  const draftFor = useSpamDrafts()
  return (
    <Section title={t('spam.dnsbl.title')} query={query}>
      {(view) => {
        const servers = view.servers
        const selected = servers.find((entry) => entry.id === selectedId) ?? null
        return (
          <div className="flex flex-col gap-4">
            {canEdit ? (
              <SpamDnsblSettingsForm view={view} />
            ) : view.settings ? (
              <div>
                <h3 className="mb-2 text-sm font-medium">{t('spam.dnsbl.limits')}</h3>
                <DefinitionList
                  rows={[
                    [t('spam.dnsbl.ipLimit'), view.settings.ip],
                    [t('spam.dnsbl.domainLimit'), view.settings.domain],
                    [t('spam.dnsbl.emailLimit'), view.settings.email],
                    [t('spam.dnsbl.urlLimit'), view.settings.url],
                  ]}
                />
              </div>
            ) : (
              <NotConfigured />
            )}
            {canEdit ? (
              <SpamCreateSheet title={t('spam.dnsbl.title')} active={active}>
                {(close) => <SpamDnsblServerForm onSaved={close} draftState={draftFor('create')} />}
              </SpamCreateSheet>
            ) : null}
            <LocalDataTable
              data={servers}
              emptyMessage={t('spam.dnsbl.empty')}
              rowKey={(row) => row.id}
              selectable
              exportFilename="spam-dnsbl"
              columns={[
                {
                  id: 'name',
                  header: t('spam.dnsbl.server'),
                  cell: (row) => (
                    <Button
                      variant="link"
                      size="sm"
                      className="h-auto max-w-64 justify-start p-0 text-left font-medium whitespace-normal"
                      aria-label={`${t('spam.details.open')}: ${row.name}`}
                      onClick={() => setSelectedId(row.id)}
                    >
                      {row.name}
                    </Button>
                  ),
                },
                {
                  id: 'description',
                  header: t('spam.dnsbl.description'),
                  className: 'max-w-80 whitespace-normal',
                  cell: (row) =>
                    row.description ? (
                      <span className="break-words">{row.description}</span>
                    ) : (
                      <Missing />
                    ),
                },
                { id: 'kind', header: t('spam.dnsbl.kind') },
                {
                  id: 'enable',
                  header: t('spam.dnsbl.enabled'),
                  dataType: 'boolean',
                  cell: (row) => <YesNo value={row.enable} />,
                },
              ]}
            />
            <Sheet
              open={active && selected !== null}
              onOpenChange={(open) => {
                if (!open) setSelectedId(null)
              }}
            >
              <SheetContent className="w-full overflow-y-auto sm:max-w-xl">
                {selected ? (
                  <>
                    <SheetHeader>
                      <SheetTitle className="break-all pr-6">{selected.name}</SheetTitle>
                      <SheetDescription>{selected.kind}</SheetDescription>
                    </SheetHeader>
                    <div className="flex min-w-0 flex-col gap-4 px-4 pb-4">
                      {canEdit ? (
                        <SpamDnsblServerForm
                          key={selected.id}
                          entry={selected}
                          draftState={draftFor(selected.id)}
                        />
                      ) : null}
                      <DetailList
                        rows={[
                          [
                            t('spam.dnsbl.description'),
                            selected.description ? (
                              <span className="break-words">{selected.description}</span>
                            ) : (
                              <span className="text-muted-foreground">{t('spam.notSet')}</span>
                            ),
                          ],
                          [
                            t('spam.details.zone'),
                            <ExpressionDetails expression={selected.zone ?? null} />,
                          ],
                          [
                            t('spam.details.tag'),
                            <ExpressionDetails expression={selected.tag ?? null} />,
                          ],
                          [t('spam.details.variant'), <code>{selected.kind}</code>],
                          [
                            t('spam.details.identifier'),
                            <code className="break-all">{selected.id}</code>,
                          ],
                        ]}
                      />
                      {canEdit ? (
                        <SpamDeleteButton
                          name={selected.name}
                          onDelete={() => remove.mutateAsync(selected.id)}
                          onDeleted={() => setSelectedId(null)}
                        />
                      ) : null}
                    </div>
                  </>
                ) : null}
              </SheetContent>
            </Sheet>
          </div>
        )
      }}
    </Section>
  )
}

export function SpamFileExtensionsSection({
  query,
  canEdit = false,
  active = true,
}: {
  query: UseQueryResult<FileExtension[]>
  canEdit?: boolean
  active?: boolean
}) {
  const { t } = useI18n()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const remove = useSpamMutation(api.deleteSpamFileExtension)
  const draftFor = useSpamDrafts()
  return (
    <Section title={t('spam.fileExtensions.title')} query={query}>
      {(extensions) => {
        const selected = extensions.find((entry) => entry.id === selectedId)
        return (
          <div className="flex flex-col gap-4">
            {canEdit ? (
              <SpamCreateSheet title={t('spam.fileExtensions.title')} active={active}>
                {(close) => (
                  <SpamFileExtensionForm onSaved={close} draftState={draftFor('create')} />
                )}
              </SpamCreateSheet>
            ) : null}
            <LocalDataTable
              data={extensions}
              emptyMessage={t('spam.fileExtensions.empty')}
              rowKey={(row) => row.id}
              selectable
              exportFilename="spam-file-extensions"
              columns={[
                {
                  id: 'extension',
                  header: t('spam.fileExtensions.extension'),
                  cell: (row) =>
                    canEdit ? (
                      <Button
                        variant="link"
                        size="sm"
                        className="h-auto max-w-64 p-0 text-left break-all whitespace-normal"
                        aria-label={t('spam.editor.edit') + ': ' + row.extension}
                        onClick={() => setSelectedId(row.id)}
                      >
                        {'.' + row.extension}
                      </Button>
                    ) : (
                      '.' + row.extension
                    ),
                },
                {
                  id: 'content_types',
                  header: t('spam.fileExtensions.contentTypes'),
                  dataType: 'string-array',
                  className: 'max-w-80 whitespace-normal',
                  cell: (row) =>
                    row.content_types.length ? (
                      <span className="break-words">{row.content_types.join(', ')}</span>
                    ) : (
                      <Missing />
                    ),
                },
                {
                  id: 'is_bad',
                  header: t('spam.fileExtensions.bad'),
                  dataType: 'boolean',
                  cell: (row) => <YesNo value={row.is_bad} />,
                },
                {
                  id: 'is_archive',
                  header: t('spam.fileExtensions.archive'),
                  dataType: 'boolean',
                  cell: (row) => <YesNo value={row.is_archive} />,
                },
                {
                  id: 'is_nz',
                  header: t('spam.fileExtensions.nz'),
                  dataType: 'boolean',
                  cell: (row) => <YesNo value={row.is_nz} />,
                },
              ]}
            />
            <p className="text-xs text-muted-foreground">{t('spam.fileExtensions.hint')}</p>
            <Sheet
              open={active && canEdit && selected !== undefined}
              onOpenChange={(open) => {
                if (!open) setSelectedId(null)
              }}
            >
              <SheetContent className="w-full overflow-y-auto sm:max-w-xl">
                {selected ? (
                  <>
                    <SheetHeader>
                      <SheetTitle className="break-all pr-6">{'.' + selected.extension}</SheetTitle>
                      <SheetDescription>{t('spam.editor.changeHint')}</SheetDescription>
                    </SheetHeader>
                    <div className="flex min-w-0 flex-col gap-4 px-4 pb-4">
                      <SpamFileExtensionForm
                        key={selected.id}
                        entry={selected}
                        draftState={draftFor(selected.id)}
                      />
                      <SpamDeleteButton
                        name={selected.extension}
                        onDelete={() => remove.mutateAsync(selected.id)}
                        onDeleted={() => setSelectedId(null)}
                      />
                    </div>
                  </>
                ) : null}
              </SheetContent>
            </Sheet>
          </div>
        )
      }}
    </Section>
  )
}

function SpamClassifierSection({
  query,
  canEdit,
}: {
  query: UseQueryResult<ClassifierView>
  canEdit: boolean
}) {
  const { t } = useI18n()
  return (
    <Section title={t('spam.classifier.title')} query={query}>
      {(view) =>
        canEdit ? (
          <SpamClassifierForm view={view} />
        ) : view.settings ? (
          <DefinitionList
            rows={[
              [t('spam.classifier.holdSamples'), view.settings.hold_samples_for_ms / 86_400_000],
              [
                t('spam.classifier.trainFrequency'),
                view.settings.train_frequency_ms === undefined ||
                view.settings.train_frequency_ms === null
                  ? '—'
                  : view.settings.train_frequency_ms / 3_600_000,
              ],
              [t('spam.classifier.reservoir'), view.settings.reservoir_capacity],
              [t('spam.classifier.minHam'), view.settings.min_ham_samples],
              [t('spam.classifier.minSpam'), view.settings.min_spam_samples],
              [
                t('spam.classifier.learnHamCard'),
                <YesNo value={view.settings.learn_ham_from_card} />,
              ],
              [
                t('spam.classifier.learnHamReply'),
                <YesNo value={view.settings.learn_ham_from_reply} />,
              ],
              [
                t('spam.classifier.learnSpamTraps'),
                <YesNo value={view.settings.learn_spam_from_traps} />,
              ],
              [t('spam.classifier.learnSpamRbl'), view.settings.learn_spam_from_rbl_hits],
            ]}
          />
        ) : (
          <NotConfigured />
        )
      }
    </Section>
  )
}

function SpamPyzorSection({
  query,
  canEdit,
}: {
  query: UseQueryResult<PyzorView>
  canEdit: boolean
}) {
  const { t } = useI18n()
  return (
    <Section title={t('spam.pyzor.title')} query={query}>
      {(view) =>
        canEdit ? (
          <SpamPyzorForm view={view} />
        ) : view.settings ? (
          <DefinitionList
            rows={[
              [t('spam.pyzor.enable'), <YesNo value={view.settings.enable} />],
              [t('spam.pyzor.host'), view.settings.host],
              [t('spam.pyzor.port'), view.settings.port],
              [t('spam.pyzor.timeout'), view.settings.timeout_ms],
              [t('spam.pyzor.ratio'), view.settings.ratio],
              [t('spam.pyzor.allowCount'), view.settings.allow_count],
              [t('spam.pyzor.blockCount'), view.settings.block_count],
            ]}
          />
        ) : (
          <NotConfigured />
        )
      }
    </Section>
  )
}

function SpamLlmSection({ query }: { query: UseQueryResult<LlmView> }) {
  const { t } = useI18n()
  return (
    <Section title={t('spam.llm.title')} query={query}>
      {(llm) => (
        <div className="flex flex-col gap-2">
          {llm.configured ? (
            <DefinitionList
              rows={[
                [t('spam.llm.enabled'), <YesNo value={llm.enabled} />],
                [t('spam.llm.model'), llm.model_name ?? llm.model_id ?? t('spam.llm.noModel')],
              ]}
            />
          ) : (
            <NotConfigured />
          )}
          <p className="text-xs text-muted-foreground">{t('spam.llm.secretNote')}</p>
        </div>
      )}
    </Section>
  )
}

/**
 * One tab's content. Each wrapper calls exactly the query hook(s) of its tab, so mounting
 * `SpamTabSection` for the active tab is what issues that tab's request and nothing else.
 */
function SpamSettingsTab({ canEdit }: { canEdit: boolean }) {
  const settings = useSpamSettings()
  if (settings.isError) {
    return <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
  }
  if (settings.isLoading || !settings.data) return <LoadingState rows={4} />
  return <SpamSettingsForm view={settings.data} canEdit={canEdit} />
}
function SpamRulesTab({ canEdit, active }: { canEdit: boolean; active: boolean }) {
  return <SpamRulesSection query={useSpamRules()} canEdit={canEdit} active={active} />
}
function SpamTagsTab({ canEdit, active }: { canEdit: boolean; active: boolean }) {
  return <SpamTagsSection query={useSpamTags()} canEdit={canEdit} active={active} />
}
function SpamDnsblTab({ canEdit, active }: { canEdit: boolean; active: boolean }) {
  return <SpamDnsblSection query={useSpamDnsbl()} canEdit={canEdit} active={active} />
}
function SpamFileExtensionsTab({ canEdit, active }: { canEdit: boolean; active: boolean }) {
  return (
    <SpamFileExtensionsSection query={useSpamFileExtensions()} canEdit={canEdit} active={active} />
  )
}
function SpamClassifierTab({ canEdit }: { canEdit: boolean }) {
  return <SpamClassifierSection query={useSpamClassifier()} canEdit={canEdit} />
}
function SpamServicesTab({ canEdit }: { canEdit: boolean }) {
  return (
    <div className="flex flex-col gap-4">
      <SpamPyzorSection query={useSpamPyzor()} canEdit={canEdit} />
      <SpamLlmSection query={useSpamLlm()} />
    </div>
  )
}

const TAB_SECTIONS: Record<SpamTab, (props: { canEdit: boolean; active: boolean }) => ReactNode> = {
  settings: SpamSettingsTab,
  rules: SpamRulesTab,
  tags: SpamTagsTab,
  dnsbl: SpamDnsblTab,
  attachments: SpamFileExtensionsTab,
  learning: SpamClassifierTab,
  services: SpamServicesTab,
}

export function SpamTabSection({
  id,
  canEdit,
  active = true,
}: {
  id: SpamTab
  canEdit: boolean
  active?: boolean
}) {
  const Active = TAB_SECTIONS[id]
  return <Active canEdit={canEdit} active={active} />
}
