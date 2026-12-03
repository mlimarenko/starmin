import { createRootRoute, createRoute, createRouter } from '@tanstack/react-router'
import { Shell } from './shell'
import { LoginPage } from './login'
import { MailView, ContactsView, CalendarView, PreferencesView, RulesView } from './views'

const root = createRootRoute({ component: Shell })
const signIn = createRoute({ getParentRoute: () => root, path: '/sign-in', component: LoginPage })
const inbox = createRoute({ getParentRoute: () => root, path: '/', component: MailView })
const mail = createRoute({ getParentRoute: () => root, path: '/mail', component: MailView })
const contacts = createRoute({
  getParentRoute: () => root,
  path: '/contacts',
  component: ContactsView,
})
const calendar = createRoute({
  getParentRoute: () => root,
  path: '/calendar',
  component: CalendarView,
})
const preferences = createRoute({
  getParentRoute: () => root,
  path: '/preferences',
  component: PreferencesView,
})
const rules = createRoute({ getParentRoute: () => root, path: '/rules', component: RulesView })

export const router = createRouter({
  routeTree: root.addChildren([signIn, inbox, mail, contacts, calendar, preferences, rules]),
})
