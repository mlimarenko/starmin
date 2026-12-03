'use client'

import * as React from 'react'
import { cn } from 'cn'
import { Check, Minus } from 'lucide-react'
import { Checkbox as CheckboxPrimitive } from 'radix-ui'

const checkboxSurface =
  'peer size-4 shrink-0 rounded-[4px] border border-input shadow-xs motion-safe:transition-shadow disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-destructive dark:bg-input/30'

function Checkbox({
  className,
  checked,
  ...props
}: React.ComponentProps<typeof CheckboxPrimitive.Root>) {
  return (
    <CheckboxPrimitive.Root
      data-slot="checkbox"
      checked={checked}
      className={cn(
        checkboxSurface,
        'outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 aria-invalid:ring-destructive/20 data-[state=checked]:border-primary data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground data-[state=indeterminate]:border-primary data-[state=indeterminate]:bg-primary data-[state=indeterminate]:text-primary-foreground dark:data-[state=checked]:bg-primary dark:data-[state=indeterminate]:bg-primary dark:aria-invalid:ring-destructive/40',
        className,
      )}
      {...props}
    >
      <CheckboxPrimitive.Indicator
        data-slot="checkbox-indicator"
        className="grid place-content-center text-current transition-none"
      >
        {checked === 'indeterminate' ? (
          <Minus className="size-3.5" aria-hidden />
        ) : (
          <Check className="size-3.5" aria-hidden />
        )}
      </CheckboxPrimitive.Indicator>
    </CheckboxPrimitive.Root>
  )
}

function NativeCheckbox({ className, ...props }: Omit<React.ComponentProps<'input'>, 'type'>) {
  return (
    <span className="inline-grid size-4 shrink-0">
      <input
        {...props}
        type="checkbox"
        data-slot="checkbox"
        className={cn(
          checkboxSurface,
          'control-focus col-start-1 row-start-1 appearance-none checked:border-primary checked:bg-primary dark:checked:bg-primary forced-colors:appearance-auto',
          className,
        )}
      />
      <Check
        className="pointer-events-none invisible col-start-1 row-start-1 size-3.5 place-self-center text-primary-foreground peer-checked:visible peer-disabled:opacity-50 forced-colors:hidden"
        aria-hidden
      />
    </span>
  )
}

export { Checkbox, NativeCheckbox }
