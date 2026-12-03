import type { ComponentProps } from 'react'
import { cn } from 'cn'

type ActionGroupProps = ComponentProps<'div'> & { align?: 'start' | 'end' }

export function ActionGroup({ align = 'start', className, ...props }: ActionGroupProps) {
  return (
    <div
      className={cn(
        'flex min-w-0 flex-wrap items-center gap-2',
        align === 'end' && 'justify-end',
        className,
      )}
      {...props}
    />
  )
}
