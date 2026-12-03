import { Languages, SunMoon } from 'lucide-react'

import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { useI18n } from '@/i18n/provider'

interface LanguageChoice {
  code: string
  label: string
}

/**
 * Language dropdown shared by both surfaces. The panel passes its two fixed catalogues and
 * sets the language directly; the webmail adds the detected `auto` choice and persists the
 * selection server-side. The caller owns the values, so one menu serves both behaviours.
 */
export function LanguageMenu({
  value,
  choices,
  onSelect,
  disabled = false,
}: {
  value: string
  choices: LanguageChoice[]
  onSelect: (code: string) => void
  disabled?: boolean
}) {
  const { t } = useI18n()
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className="gap-1.5"
          aria-label={t('common.language')}
          disabled={disabled}
        >
          <Languages className="size-4" aria-hidden />
          <span className="uppercase">{value}</span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuLabel>{t('common.language')}</DropdownMenuLabel>
        {choices.map((choice) => (
          <DropdownMenuItem
            key={choice.code}
            onSelect={() => onSelect(choice.code)}
            className="gap-2"
          >
            <span className={choice.code === value ? 'font-medium' : undefined}>
              {choice.label}
            </span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** Colour-mode dropdown shared by both surfaces; the caller owns where the value is stored. */
export function ThemeMenu({
  value,
  onSelect,
  disabled = false,
}: {
  value: string
  onSelect: (theme: string) => void
  disabled?: boolean
}) {
  const { t } = useI18n()
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon-sm" aria-label={t('common.theme')} disabled={disabled}>
          <SunMoon className="size-4" aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuLabel>{t('common.theme')}</DropdownMenuLabel>
        <DropdownMenuRadioGroup value={value} onValueChange={onSelect}>
          {(['system', 'light', 'dark'] as const).map((mode) => (
            <DropdownMenuRadioItem key={mode} value={mode}>
              {t(`common.themes.${mode}`)}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
