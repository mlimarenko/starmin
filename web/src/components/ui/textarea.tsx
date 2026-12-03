import * as React from 'react'
import { cn } from 'cn'

function Textarea({ className, ...props }: React.ComponentProps<'textarea'>) {
  return (
    <textarea
      data-slot="textarea"
      className={cn(
        'control-focus field-control flex field-sizing-content min-h-16 w-full rounded-md px-3 py-2 text-base shadow-xs placeholder:text-muted-foreground motion-safe:transition-colors motion-safe:duration-150 md:text-sm',
        className,
      )}
      {...props}
    />
  )
}

export { Textarea }
