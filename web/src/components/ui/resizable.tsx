import type { ComponentProps } from 'react'
import { GripVertical } from 'lucide-react'
import { Group, Panel, Separator } from 'react-resizable-panels'
import { cn } from 'cn'

function ResizablePanelGroup({ className, ...props }: ComponentProps<typeof Group>) {
  return <Group data-slot="resizable-panel-group" className={cn('min-w-0', className)} {...props} />
}

function ResizablePanel({ ...props }: ComponentProps<typeof Panel>) {
  return <Panel data-slot="resizable-panel" {...props} />
}

function ResizableHandle({ className, ...props }: ComponentProps<typeof Separator>) {
  return (
    <Separator
      data-slot="resizable-handle"
      className={cn(
        'group relative flex w-4 shrink-0 items-center justify-center rounded-sm text-muted-foreground outline-none transition-colors before:absolute before:inset-y-0 before:left-1/2 before:w-px before:bg-border hover:bg-muted hover:text-foreground focus-visible:bg-muted focus-visible:text-foreground focus-visible:ring-2 focus-visible:ring-ring',
        className,
      )}
      {...props}
    >
      <GripVertical aria-hidden className="relative size-4 rounded-sm bg-background" />
    </Separator>
  )
}

export { ResizablePanelGroup, ResizablePanel, ResizableHandle }
