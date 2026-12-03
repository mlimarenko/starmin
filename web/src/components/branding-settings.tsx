import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { toast } from 'sonner'

import type { Branding, BrandingSettings } from '@/api/endpoints'
import { brandingQuery, useBrandingMutations } from '@/api/queries'
import { faviconUrl, themeStyle } from '@/lib/branding'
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
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useI18n } from '@/i18n/provider'

export function BrandingSettingsForm({ view }: { view: Branding }) {
  const { t, formatError } = useI18n()
  const [draft, setDraft] = useState<BrandingSettings>(view.settings)
  const [resetOpen, setResetOpen] = useState(false)
  const brand = useQuery(brandingQuery)
  const mutations = useBrandingMutations()
  const pending = Object.values(mutations).some((mutation) => mutation.isPending)
  const error = Object.values(mutations).find((mutation) => mutation.error)?.error
  const clearErrors = () => Object.values(mutations).forEach((mutation) => mutation.reset())
  const change = (key: keyof BrandingSettings, value: string) =>
    setDraft((current) => ({ ...current, [key]: value }))
  const icon = faviconUrl(brand.data)

  return (
    <form
      className="flex flex-col gap-5"
      onSubmit={(event) => {
        event.preventDefault()
        clearErrors()
        mutations.save.mutate(draft, { onSuccess: () => toast.success(t('branding.saved')) })
      }}
    >
      <Card>
        <CardHeader>
          <CardTitle>{t('branding.identity')}</CardTitle>
        </CardHeader>
        <CardContent className="grid gap-4 sm:grid-cols-2">
          {(['product_name', 'logo_text'] as const).map((key) => (
            <div key={key} className="flex flex-col gap-1.5">
              <Label htmlFor={`branding-${key}`}>{t(`branding.${key}`)}</Label>
              <Input
                id={`branding-${key}`}
                value={draft[key]}
                maxLength={40}
                required
                disabled={pending}
                onChange={(event) => change(key, event.target.value)}
                aria-describedby="branding-name-hint"
              />
            </div>
          ))}
          <p id="branding-name-hint" className="text-xs text-muted-foreground sm:col-span-2">
            {t('branding.nameHint')}
          </p>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>{t('branding.colours')}</CardTitle>
        </CardHeader>
        <CardContent className="grid gap-5 sm:grid-cols-2">
          {(['light', 'dark'] as const).map((mode) => (
            <fieldset key={mode} className="flex min-w-0 flex-col gap-3" disabled={pending}>
              <legend className="mb-2 text-sm font-medium">{t(`branding.${mode}`)}</legend>
              {(['primary', 'accent'] as const).map((token) => {
                const key = `${mode}_${token}` as keyof BrandingSettings
                return (
                  <div key={key} className="flex items-center justify-between gap-3">
                    <Label htmlFor={`branding-${key}`}>{t(`branding.${token}`)}</Label>
                    <div className="flex items-center gap-2">
                      <Input
                        id={`branding-${key}`}
                        className="h-9 w-14 cursor-pointer p-1"
                        type="color"
                        value={draft[key]}
                        onChange={(event) => change(key, event.target.value)}
                      />
                      <span className="text-xs tabular-nums">{draft[key]}</span>
                    </div>
                  </div>
                )
              })}
              <div
                className="flex flex-col gap-3 rounded-lg border p-4"
                style={{
                  ...themeStyle({
                    primary: draft[`${mode}_primary`],
                    accent: draft[`${mode}_accent`],
                  }),
                  backgroundColor: mode === 'light' ? '#ffffff' : '#171717',
                  color: mode === 'light' ? '#171717' : '#fafafa',
                }}
              >
                <span className="flex min-w-0 items-center gap-2 font-semibold">
                  <img src={icon} className="size-7" alt="" />
                  <span className="min-w-0 break-words">{draft.logo_text}</span>
                </span>
                <span className="text-sm">{draft.product_name}</span>
                <Button type="button" className="self-start disabled:opacity-100" disabled>
                  {t('branding.previewButton')}
                </Button>
                <span className="self-start rounded-md bg-accent px-2 py-1 text-sm text-accent-foreground">
                  {t('branding.accent')}
                </span>
              </div>
            </fieldset>
          ))}
          <p className="text-xs text-muted-foreground sm:col-span-2">{t('branding.colourHint')}</p>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>{t('branding.favicon')}</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <Label htmlFor="branding-favicon">{t('branding.upload')}</Label>
          <Input
            id="branding-favicon"
            type="file"
            accept="image/png,image/x-icon,image/vnd.microsoft.icon,.png,.ico"
            disabled={pending}
            aria-describedby="branding-favicon-hint"
            onChange={(event) => {
              const file = event.target.files?.[0]
              event.target.value = ''
              if (!file) return
              clearErrors()
              mutations.uploadFavicon.mutate(file, {
                onSuccess: () => toast.success(t('branding.iconSaved')),
              })
            }}
          />
          <p id="branding-favicon-hint" className="text-xs text-muted-foreground">
            {t('branding.faviconHint')}
          </p>
          {brand.data?.favicon_version ? (
            <Button
              type="button"
              variant="outline"
              className="self-start"
              disabled={pending}
              onClick={() => {
                clearErrors()
                mutations.clearFavicon.mutate(undefined, {
                  onSuccess: () => toast.success(t('branding.iconSaved')),
                })
              }}
            >
              {t('branding.clearIcon')}
            </Button>
          ) : null}
        </CardContent>
      </Card>
      {error ? (
        <p role="alert" className="text-sm text-destructive">
          {formatError(error)}
        </p>
      ) : null}
      <div className="flex flex-wrap gap-2">
        <Button type="submit" disabled={pending}>
          {t(pending ? 'common.saving' : 'common.save')}
        </Button>
        <AlertDialog open={resetOpen} onOpenChange={setResetOpen}>
          <AlertDialogTrigger asChild>
            <Button type="button" variant="outline" disabled={pending}>
              {t('branding.reset')}
            </Button>
          </AlertDialogTrigger>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{t('branding.reset')}</AlertDialogTitle>
              <AlertDialogDescription>{t('branding.resetHint')}</AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
              <AlertDialogAction
                onClick={() => {
                  clearErrors()
                  mutations.reset.mutate(undefined, {
                    onSuccess: () => {
                      setDraft(view.defaults)
                      toast.success(t('branding.saved'))
                    },
                  })
                }}
              >
                {t('branding.reset')}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
    </form>
  )
}
