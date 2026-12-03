/**
 * Preferences page for the mail-user surface.
 *
 * Only presentation choices Stalwart does not own are edited here: interface language, colour
 * mode, list density, page size and the folder opened after sign-in. The mailbox's identities,
 * signature and Sieve rules stay native and are edited on the Rules page. Every field is
 * labelled and keyboard reachable. The page reads and writes the shared preferences cache, so a
 * save applies language, colour mode, density and page size across the surface immediately.
 */
import { useMemo, useState } from 'react'
import { toast } from 'sonner'
import { useQuery } from '@tanstack/react-query'

import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { ErrorState } from '@/components/data-state'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'

import { listFolders } from './mail-api'
import { buildFolderForest, folderPathLabel, localizedFolders } from './mail-folder-tree'
import { usePreferencesBusy, usePreferencesMutation, usePreferencesQuery } from './preferences-api'
import type { Preferences } from './preferences-api'

const PAGE_SIZES = [10, 25, 50, 100]

/** The shared folder cache; the mail surface owns the same entry, so this adds no request. */
const FOLDERS_QUERY_KEY = ['mail-user', 'mail', 'folders'] as const

/** Marks the "open the inbox" choice, which the contract expresses by removing the field. */
const DEFAULT_FOLDER = '__default'

export function PreferencesPage() {
  const { t, formatError } = useI18n()
  // Fail-closed: the form is driven only by the authoritative document, never the fallback
  // defaults, because the save writes the whole document and would otherwise overwrite a stored
  // theme, density, page size or default folder the read had not yet returned.
  const query = usePreferencesQuery()
  const busy = usePreferencesBusy()
  const save = usePreferencesMutation((error) => toast.error(formatError(error)))
  // Edits are a partial overlay submitted to the shared writer, so untouched stored fields are
  // always carried and the writer merges the confirmed response of any earlier writer.
  const [edits, setEdits] = useState<Partial<Preferences>>({})
  // The folder picker reads the mailbox's own folder cache. A failed or pending list only
  // degrades this one control; every other preference stays editable and saveable.
  const folders = useQuery({ queryKey: FOLDERS_QUERY_KEY, queryFn: listFolders })
  const forest = useMemo(
    () => buildFolderForest(localizedFolders(folders.data ?? [], t)),
    [folders.data, t],
  )

  function update<K extends keyof Preferences>(key: K, value: Preferences[K]) {
    setEdits((current) => ({ ...current, [key]: value }))
  }

  function onSave() {
    if (!query.data) return
    save.mutate(edits, {
      onSuccess: () => {
        setEdits({})
        toast.success(t('preferences.saved'))
      },
    })
  }

  // The authoritative document, with any pending edits applied.
  const preferences = query.data ? { ...query.data, ...edits } : undefined
  const ready = preferences !== undefined
  const locked = !ready || busy
  // The stored id stays the control's value while the folder list loads, so a load never resets
  // the user's choice. An unavailable folder keeps its id but gets a readable label.
  const defaultFolder = preferences?.default_folder ?? DEFAULT_FOLDER
  const folderKnown =
    defaultFolder === DEFAULT_FOLDER ||
    forest.nodes.some((node) => node.folder.id === defaultFolder)

  return (
    <section
      aria-labelledby="preferences-title"
      className="mx-auto flex w-full max-w-2xl flex-col gap-5"
    >
      <header>
        <h1 id="preferences-title" className="text-xl font-semibold">
          {t('preferences.title')}
        </h1>
        <p className="text-muted-foreground text-sm">{t('preferences.intro')}</p>
      </header>

      {query.isError ? (
        <p role="alert" className="text-sm text-destructive">
          {formatError(query.error)}
        </p>
      ) : !ready ? (
        <p role="status" className="sr-only">
          {t('common.loading')}
        </p>
      ) : null}

      <Card>
        <CardHeader>
          <CardTitle>{t('preferences.sections.interface')}</CardTitle>
        </CardHeader>
        <CardContent className="grid gap-4 sm:grid-cols-2">
          <div className="grid gap-2">
            <Label htmlFor="preferences-locale">{t('preferences.language.label')}</Label>
            <Select
              value={preferences?.locale}
              disabled={locked}
              onValueChange={(value) => update('locale', value as Preferences['locale'])}
            >
              <SelectTrigger id="preferences-locale" aria-label={t('preferences.language.label')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="auto">{t('preferences.language.auto')}</SelectItem>
                <SelectItem value="en">{t('preferences.language.en')}</SelectItem>
                <SelectItem value="ru">{t('preferences.language.ru')}</SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div className="grid gap-2">
            <Label htmlFor="preferences-theme">{t('preferences.theme.label')}</Label>
            <Select
              value={preferences?.theme}
              disabled={locked}
              onValueChange={(value) => update('theme', value as Preferences['theme'])}
            >
              <SelectTrigger id="preferences-theme" aria-label={t('preferences.theme.label')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="system">{t('preferences.theme.system')}</SelectItem>
                <SelectItem value="light">{t('preferences.theme.light')}</SelectItem>
                <SelectItem value="dark">{t('preferences.theme.dark')}</SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div className="grid gap-2">
            <Label htmlFor="preferences-density">{t('preferences.density.label')}</Label>
            <Select
              value={preferences?.density}
              disabled={locked}
              onValueChange={(value) => update('density', value as Preferences['density'])}
            >
              <SelectTrigger id="preferences-density" aria-label={t('preferences.density.label')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="comfortable">{t('preferences.density.comfortable')}</SelectItem>
                <SelectItem value="compact">{t('preferences.density.compact')}</SelectItem>
              </SelectContent>
            </Select>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t('preferences.sections.mail')}</CardTitle>
        </CardHeader>
        <CardContent className="grid gap-4 sm:grid-cols-2">
          <div className="grid gap-2">
            <Label htmlFor="preferences-page-size">{t('preferences.pageSize')}</Label>
            <Select
              value={preferences ? String(preferences.messages_per_page) : undefined}
              disabled={locked}
              onValueChange={(value) => update('messages_per_page', Number(value))}
            >
              <SelectTrigger id="preferences-page-size" aria-label={t('preferences.pageSize')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {PAGE_SIZES.map((size) => (
                  <SelectItem key={size} value={String(size)}>
                    {size}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="grid gap-2">
            <Label htmlFor="preferences-default-folder">{t('preferences.defaultFolder')}</Label>
            <select
              id="preferences-default-folder"
              className="h-9 w-full rounded-md border bg-background px-2"
              disabled={locked || folders.isPending}
              value={defaultFolder}
              onChange={(event) => {
                const value = event.target.value
                update('default_folder', value === DEFAULT_FOLDER ? undefined : value)
              }}
            >
              <option value={DEFAULT_FOLDER}>{t('preferences.defaultFolderPlaceholder')}</option>
              {folderKnown ? null : (
                <option value={defaultFolder}>{t('preferences.folderUnavailable')}</option>
              )}
              {forest.nodes.map((node) => (
                <option key={node.folder.id} value={node.folder.id}>
                  {folderPathLabel(node)}
                </option>
              ))}
            </select>
            {folders.isPending ? (
              <p role="status" className="text-muted-foreground text-xs">
                {t('common.loading')}
              </p>
            ) : null}
            {folders.isError ? (
              <ErrorState
                error={folders.error}
                onRetry={() => void folders.refetch({ cancelRefetch: false })}
              />
            ) : null}
          </div>
        </CardContent>
      </Card>

      <div>
        <Button type="button" onClick={onSave} disabled={locked}>
          {t('preferences.save')}
        </Button>
      </div>
    </section>
  )
}
