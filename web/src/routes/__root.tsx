import type { QueryClient } from '@tanstack/react-query'
import { Outlet, createRootRouteWithContext } from '@tanstack/react-router'
import { ThemeProvider } from 'next-themes'

import { Toaster } from '@/components/ui/sonner'
import { TooltipProvider } from '@/components/ui/tooltip'
import { BrandingProvider } from '@/components/branding-provider'

export const Route = createRootRouteWithContext<{ queryClient: QueryClient }>()({
  component: RootComponent,
})

function RootComponent() {
  return (
    <TooltipProvider>
      <ThemeProvider
        attribute="class"
        storageKey="starmin.theme"
        defaultTheme="system"
        enableSystem
      >
        <BrandingProvider>
          <Outlet />
          <Toaster position="top-center" richColors />
        </BrandingProvider>
      </ThemeProvider>
    </TooltipProvider>
  )
}
