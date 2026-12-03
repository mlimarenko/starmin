import { useRef } from 'react'
import { Minus, Plus } from 'lucide-react'
import { useI18n } from '@/i18n/provider'
import { Button } from './button'
import { Input } from './input'

interface NumberInputProps {
  id: string
  label: string
  value: number
  min: number
  max: number
  required?: boolean
  disabled?: boolean
  onValueChange: (value: number) => void
}

export function NumberInput({
  id,
  label,
  value,
  min,
  max,
  required,
  disabled,
  onValueChange,
}: NumberInputProps) {
  const { t } = useI18n()
  const input = useRef<HTMLInputElement>(null)

  function step(direction: -1 | 1) {
    const field = input.current
    if (!field) return
    const previous = field.value
    field.stepUp(direction)
    const next = field.valueAsNumber
    // React owns the displayed value of this controlled input.
    field.value = previous
    onValueChange(next)
  }

  return (
    <div className="flex min-w-0 items-center gap-1">
      <Input
        ref={input}
        id={id}
        type="number"
        inputMode="numeric"
        min={min}
        max={max}
        step={1}
        required={required}
        disabled={disabled}
        value={value}
        onChange={(event) => onValueChange(Number(event.target.value))}
        className="[appearance:textfield] max-md:h-11 [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none"
      />
      <Button
        type="button"
        size="icon"
        variant="outline"
        className="max-md:size-11"
        aria-label={t('common.decreaseNumber', { field: label })}
        aria-controls={id}
        disabled={disabled || value <= min}
        onClick={() => step(-1)}
      >
        <Minus aria-hidden />
      </Button>
      <Button
        type="button"
        size="icon"
        variant="outline"
        className="max-md:size-11"
        aria-label={t('common.increaseNumber', { field: label })}
        aria-controls={id}
        disabled={disabled || value >= max}
        onClick={() => step(1)}
      >
        <Plus aria-hidden />
      </Button>
    </div>
  )
}
