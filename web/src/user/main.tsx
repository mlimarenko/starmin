import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider } from '@tanstack/react-router'
import { ThemeProvider } from 'next-themes'
import { USER_LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { router } from './router'
import { setUserDataUnauthorizedHandler } from './api'
import { verifyUserSession } from './session'
import { UserBrandingProvider } from './branding'
import '@/styles/globals.css'

const queryClient = new QueryClient({
  defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
})
setUserDataUnauthorizedHandler(() => verifyUserSession(queryClient))
const root = document.getElementById('root')
if (!root) throw new Error('#root is missing')

createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <I18nProvider storageKey={USER_LANGUAGE_STORAGE_KEY}>
        <ThemeProvider
          attribute="class"
          defaultTheme="system"
          enableSystem
          storageKey="starmin.user.theme"
        >
          <UserBrandingProvider>
            <RouterProvider router={router} />
          </UserBrandingProvider>
        </ThemeProvider>
      </I18nProvider>
    </QueryClientProvider>
  </StrictMode>,
)
