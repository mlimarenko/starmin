import * as React from 'react'
import { cn } from 'cn'

function Input({ className, type, ...props }: React.ComponentProps<'input'>) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(
        'control-focus field-control h-9 w-full min-w-0 rounded-md px-3 py-1 text-base shadow-xs selection:bg-primary selection:text-primary-foreground file:inline-flex file:h-7 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-foreground placeholder:text-muted-foreground motion-safe:transition-colors motion-safe:duration-150 md:text-sm',
        className,
      )}
      {...props}
    />
  )
}

export { Input }
