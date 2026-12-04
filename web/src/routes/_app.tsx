import { createFileRoute, getRouteApi, redirect } from '@tanstack/react-router'

import { isApiError, setCsrfToken } from '@/api/client'
import { meQuery } from '@/api/queries'
import { AppShell } from '@/components/app-shell'
import { adminPath } from '@/lib/admin-path'

export const Route = createFileRoute('/_app')({
  beforeLoad: async ({ context, location }) => {
    try {
      const me = await context.queryClient.fetchQuery(meQuery)
      setCsrfToken(me.csrf_token)
      return { me }
    } catch (error) {
      setCsrfToken(null)
      if (isApiError(error) && error.status === 401) {
        throw redirect({ to: '/login', search: { return_to: adminPath(location.href) } })
      }
      throw error
    }
  },
  component: AppLayout,
})

const routeApi = getRouteApi('/_app')

function AppLayout() {
  const { me } = routeApi.useRouteContext()
  return <AppShell me={me} />
}
