import { lazy, Suspense, type ReactNode } from 'react'
import { useI18n } from '@/i18n/provider'

const MailPage = lazy(() => import('./mail').then((module) => ({ default: module.MailPage })))
const ContactsPage = lazy(() =>
  import('./contacts').then((module) => ({ default: module.ContactsPage })),
)
const CalendarPage = lazy(() =>
  import('./calendar').then((module) => ({ default: module.CalendarPage })),
)
const PreferencesPage = lazy(() =>
  import('./preferences').then((module) => ({ default: module.PreferencesPage })),
)
const RulesPage = lazy(() => import('./rules').then((module) => ({ default: module.RulesPage })))

function PageBoundary({ children }: { children: ReactNode }) {
  const { t } = useI18n()
  return (
    <Suspense
      fallback={
        <p role="status" className="p-4 text-muted-foreground">
          {t('common.loading')}
        </p>
      }
    >
      {children}
    </Suspense>
  )
}

export function MailView() {
  return (
    <PageBoundary>
      <MailPage />
    </PageBoundary>
  )
}
export function ContactsView() {
  return (
    <PageBoundary>
      <ContactsPage />
    </PageBoundary>
  )
}
export function CalendarView() {
  return (
    <PageBoundary>
      <CalendarPage />
    </PageBoundary>
  )
}
export function PreferencesView() {
  return (
    <PageBoundary>
      <PreferencesPage />
    </PageBoundary>
  )
}
export function RulesView() {
  return (
    <PageBoundary>
      <RulesPage />
    </PageBoundary>
  )
}
