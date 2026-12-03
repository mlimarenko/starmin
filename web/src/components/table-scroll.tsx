import type { ReactNode } from 'react'
import { cn } from 'cn'

interface TableScrollProps {
  /** Accessible name of the scroll region (already translated). */
  label: string
  children: ReactNode
  className?: string
}

/**
 * Viewport-aware scroll region for a data table. The header row is expected to
 * be sticky on top of it; the rows scroll inside while the surrounding page
 * (filters above, pagination below) stays in view. Its flex parent supplies the
 * available height without estimating header or toolbar sizes. Keyboard users
 * can focus the region and scroll its rows.
 */
export function TableScroll({ label, children, className }: TableScrollProps) {
  return (
    <div
      role="region"
      aria-label={label}
      tabIndex={0}
      data-slot="table-scroll"
      className={cn(
        'relative max-h-dvh min-h-0 flex-1 overflow-auto overscroll-contain rounded-md border focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none [&_[data-slot=table-container]]:overflow-visible [&_thead]:sticky [&_thead]:top-0 [&_thead]:z-10 [&_thead]:bg-background [&_th]:bg-background',
        className,
      )}
    >
      {children}
    </div>
  )
}
