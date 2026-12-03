import type { ReactNode } from 'react'

import { BrandLogo } from '@/components/branding-provider'
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card'

export function SignInLayout({
  title,
  description,
  children,
}: {
  title: string
  description: string
  children: ReactNode
}) {
  return (
    <main className="grid min-h-dvh place-items-center bg-muted/40 p-4 sm:p-6">
      <Card className="w-full min-w-0 max-w-sm">
        <CardHeader>
          <div className="mb-2 text-lg font-semibold">
            <BrandLogo />
          </div>
          <h1 className="text-lg font-semibold">{title}</h1>
          <CardDescription>{description}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">{children}</CardContent>
      </Card>
    </main>
  )
}
