/** TanStack Query bindings for the API endpoints. */
import {
  keepPreviousData,
  queryOptions,
  useMutation,
  useMutationState,
  useQuery,
  useQueryClient,
} from '@tanstack/react-query'

import * as api from './endpoints'
import { runBulkAction } from '@/lib/bulk-runner'
import type {
  AccountQuery,
  AuditQuery,
  ListQuery,
  MessageQuery,
  NativeDirectoryQuery,
  MetricsWindow,
  QueueQuery,
  ReportKind,
} from './endpoints'

export const queryKeys = {
  me: ['auth', 'me'] as const,
  authConfig: ['auth', 'config'] as const,
  domains: ['domains'] as const,
  accounts: (filters: AccountQuery) => ['accounts', filters] as const,
  account: (id: string) => ['accounts', id] as const,
  audit: (filters: AuditQuery) => ['audit', filters] as const,
  lists: (filters: ListQuery) => ['lists', filters] as const,
  list: (id: string) => ['lists', id] as const,
  nativeGroups: (filters: NativeDirectoryQuery) => ['native-groups', filters] as const,
  nativeGroup: (id: string) => ['native-groups', 'detail', id] as const,
  nativeResources: (filters: NativeDirectoryQuery) => ['native-resources', filters] as const,
  nativeRoles: (filters: NativeDirectoryQuery) => ['native-roles', filters] as const,
  nativeOAuthClients: (filters: NativeDirectoryQuery) => ['native-oauth-clients', filters] as const,
  nativeRole: (id: string) => ['native-roles', 'detail', id] as const,
  nativeOAuthClient: (id: string) => ['native-oauth-clients', 'detail', id] as const,
  listUpdate: (id?: string) => ['lists', id, 'update'] as const,
  listAdmission: (id: string) => ['lists', id, 'admission'] as const,
  listAdmissionUpdate: (id: string) => ['list-admission-update', id] as const,
  rules: (id: string) => ['accounts', id, 'rules'] as const,
  folders: (id: string) => ['accounts', id, 'mailboxes'] as const,
  messages: (id: string, filters: MessageQuery) => ['accounts', id, 'messages', filters] as const,
  message: (id: string, messageId: string) => ['accounts', id, 'messages', messageId] as const,
  queue: (filters: QueueQuery) => ['queue', filters] as const,
  queued: (id: string) => ['queue', id] as const,
  metricsOverview: ['metrics', 'overview'] as const,
  metricsSeries: (window: MetricsWindow) => ['metrics', 'series', window] as const,
  metricsReport: (kind: ReportKind) => ['metrics', 'reports', kind] as const,
  spamSettings: ['spam', 'settings'] as const,
  spamRules: ['spam', 'rules'] as const,
  spamTags: ['spam', 'tags'] as const,
  spamDnsbl: ['spam', 'dnsbl'] as const,
  spamFileExtensions: ['spam', 'file-extensions'] as const,
  spamClassifier: ['spam', 'classifier'] as const,
  spamPyzor: ['spam', 'pyzor'] as const,
  spamLlm: ['spam', 'llm'] as const,
  branding: ['branding', 'document'] as const,
  brandingSettings: ['branding', 'settings'] as const,
  users: ['users'] as const,
  tokens: ['tokens'] as const,
}

/** Session probe; 401 is an expected answer, not a retryable failure. */
export const meQuery = queryOptions({
  queryKey: queryKeys.me,
  queryFn: api.authMe,
  retry: false,
  staleTime: 0,
})

export const authConfigQuery = queryOptions({
  queryKey: queryKeys.authConfig,
  queryFn: api.authConfig,
  retry: false,
  staleTime: Infinity,
})

export function useDomains() {
  return useQuery({
    queryKey: queryKeys.domains,
    queryFn: api.domains,
    staleTime: 5 * 60 * 1000,
  })
}

export const usersQuery = queryOptions({ queryKey: queryKeys.users, queryFn: api.users })

export const tokensQuery = queryOptions({
  queryKey: queryKeys.tokens,
  queryFn: api.apiTokens,
  staleTime: 0,
})

export function useRevokeToken() {
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: api.revokeApiToken,
    onSuccess: () => invalidate([queryKeys.tokens, ['audit']]),
  })
}

export function useUserMutation() {
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: ({ id, body }: { id: number; body: api.UpdateUser }) => api.updateUser(id, body),
    onSuccess: () => invalidate([queryKeys.users, queryKeys.me, ['audit']]),
  })
}

export function useAccounts(filters: AccountQuery) {
  return useQuery({
    queryKey: queryKeys.accounts(filters),
    queryFn: () => api.accounts(filters),
    placeholderData: keepPreviousData,
  })
}

export function useAccount(id: string) {
  return useQuery({ queryKey: queryKeys.account(id), queryFn: () => api.account(id) })
}

export function useAudit(filters: AuditQuery) {
  return useQuery({
    queryKey: queryKeys.audit(filters),
    queryFn: () => api.audit(filters),
    placeholderData: keepPreviousData,
  })
}

export function useLists(filters: ListQuery) {
  return useQuery({
    queryKey: queryKeys.lists(filters),
    queryFn: () => api.lists(filters),
    placeholderData: keepPreviousData,
  })
}

export function useList(id: string) {
  return useQuery({ queryKey: queryKeys.list(id), queryFn: () => api.list(id) })
}

export function useListAdmission(id: string) {
  return useQuery({
    queryKey: queryKeys.listAdmission(id),
    queryFn: () => api.listAdmission(id),
    retry: false,
    staleTime: 0,
  })
}

export function useSetListAdmission(id: string) {
  const client = useQueryClient()
  const invalidate = useInvalidate()
  return useMutation({
    mutationKey: queryKeys.listAdmissionUpdate(id),
    mutationFn: (body: api.SetListAdmission) => api.setListAdmission(id, body),
    retry: false,
    onSuccess: (fresh) => client.setQueryData(queryKeys.listAdmission(id), fresh),
    // A failed reload can follow a successful native write. Re-read, never replay it.
    onSettled: () => invalidate([['lists'], ['audit']]),
  })
}

export function useRules(id: string) {
  return useQuery({ queryKey: queryKeys.rules(id), queryFn: () => api.rules(id) })
}

export function useFolders(id: string, enabled: boolean) {
  return useQuery({ queryKey: queryKeys.folders(id), queryFn: () => api.folders(id), enabled })
}

export function useMailboxCleanup(id: string) {
  const invalidate = useInvalidate()
  return {
    preview: useMutation({
      mutationFn: (body: api.CleanupSelection) => api.cleanupPreview(id, body),
      retry: false,
    }),
    execute: useMutation({
      mutationFn: (body: api.CleanupExecute) => api.cleanupExecute(id, body),
      retry: false,
      // Even an unknown outcome may have changed mail and quota.
      onSettled: () => invalidate([['accounts'], ['audit']]),
    }),
  }
}

export function useMessages(id: string, filters: MessageQuery, enabled: boolean) {
  return useQuery({
    queryKey: queryKeys.messages(id, filters),
    queryFn: () => api.messages(id, filters),
    enabled,
    placeholderData: keepPreviousData,
  })
}

export function useMessage(id: string, messageId: string | null) {
  return useQuery({
    queryKey: queryKeys.message(id, messageId ?? ''),
    queryFn: () => api.message(id, messageId!),
    enabled: messageId !== null,
  })
}

export function useQueue(filters: QueueQuery) {
  return useQuery({
    queryKey: queryKeys.queue(filters),
    queryFn: () => api.queue(filters),
    placeholderData: keepPreviousData,
  })
}

export function useQueuedItem(id: string | null) {
  return useQuery({
    queryKey: queryKeys.queued(id ?? ''),
    queryFn: () => api.queuedItem(id!),
    enabled: id !== null,
  })
}

export function useMetricsOverview() {
  return useQuery({ queryKey: queryKeys.metricsOverview, queryFn: api.metricsOverview })
}

export function useMetricsSeries(window: MetricsWindow) {
  return useQuery({
    queryKey: queryKeys.metricsSeries(window),
    queryFn: () => api.metricsSeries(window),
    placeholderData: keepPreviousData,
  })
}

export function useMetricsReport(kind: ReportKind) {
  return useQuery({
    queryKey: queryKeys.metricsReport(kind),
    queryFn: () => api.metricsReport(kind),
    placeholderData: keepPreviousData,
  })
}

function useInvalidate() {
  const client = useQueryClient()
  return (keys: readonly (readonly unknown[])[]) => {
    for (const key of keys) void client.invalidateQueries({ queryKey: key })
  }
}

export function useAccountMutations(id?: string) {
  const invalidate = useInvalidate()
  return {
    create: useMutation({
      mutationFn: api.createAccount,
      onSuccess: () => invalidate([['accounts']]),
    }),
    update: useMutation({
      mutationFn: ({ id: target, body }: { id: string; body: api.UpdateAccount }) =>
        api.updateAccount(target, body),
      onSuccess: () => invalidate([['accounts']]),
    }),
    remove: useMutation({
      mutationFn: ({ id: target, confirm }: { id: string; confirm: string }) =>
        api.deleteAccount(target, confirm),
      onSuccess: () => invalidate([['accounts'], ['lists']]),
    }),
    setLock: useMutation({
      mutationFn: ({ id: target, locked }: { id: string; locked: boolean }) =>
        api.setAccountLock(target, locked),
      onSuccess: () => invalidate([['accounts'], id ? ['accounts', id] : []]),
    }),
    setPassword: useMutation({
      gcTime: 0,
      mutationFn: ({ id: target, password }: { id: string; password: string }) =>
        api.setAccountPassword(target, password),
    }),
  }
}

export function useBulkAccountMutation() {
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: api.bulkAccounts,
    retry: false,
    // A transport failure can leave writes unknown; refresh on either outcome.
    onSettled: () => invalidate([['accounts'], ['audit']]),
  })
}

/** One selected mailbox of a bulk delete: the id and its current address. */
export interface BulkMailboxDeleteTarget {
  id: string
  email: string
  label?: string
}

/**
 * Delete the selected mailboxes through the existing single-mailbox route, one
 * delete per mailbox, each confirmed by that mailbox's own address. There is no
 * bulk delete endpoint: every deletion keeps the list-membership cleanup and
 * its own audit row, and reports its own result. A failure of one mailbox does
 * not stop the others, so a partial run stays visible per mailbox.
 */
export function useBulkAccountDeleteMutation() {
  const invalidate = useInvalidate()
  return useMutation({
    retry: false,
    mutationFn: (targets: readonly BulkMailboxDeleteTarget[]) =>
      runBulkAction({
        targets,
        // Deletion replaces list recipients; overlapping deletes can restore a removed member.
        concurrency: 1,
        worker: (target) => api.deleteAccount(target.id, target.email),
      }),
    onSettled: () => invalidate([['accounts'], ['lists'], ['audit']]),
  })
}

export function useRulesMutations(id: string) {
  const invalidate = useInvalidate()
  return {
    save: useMutation({
      mutationFn: ({ body, replaceActive }: { body: api.DeliveryRules; replaceActive?: boolean }) =>
        api.putRules(id, body, replaceActive),
      onSuccess: () => invalidate([['accounts', id, 'rules']]),
    }),
    remove: useMutation({
      mutationFn: () => api.deleteRules(id),
      onSuccess: () => invalidate([['accounts', id, 'rules']]),
    }),
  }
}

/**
 * What an add-to-list run changed. `added` holds the addresses that became new
 * members; `alreadyMembers` the requested ones the list already carried.
 */
export interface AddAccountsToListResult {
  added: string[]
  alreadyMembers: string[]
}

/**
 * Add mailbox addresses to one mailing list. There is no bulk membership
 * endpoint: read the list to skip addresses it already carries, then patch once
 * with only the new addresses. Already-present addresses are reported instead of
 * counted, and no request is sent when nothing is new, so the caller can describe
 * exactly what happened.
 */
export function useAddAccountsToList() {
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: async ({
      listId,
      addresses,
    }: {
      listId: string
      addresses: string[]
    }): Promise<AddAccountsToListResult> => {
      const current = await api.list(listId)
      const existing = current.members.map((member) => member.address)
      const present = new Set(existing.map((address) => address.toLowerCase()))
      const added: string[] = []
      const alreadyMembers: string[] = []
      const seen = new Set<string>()
      for (const raw of addresses) {
        const address = raw.trim()
        if (address.length === 0) continue
        const key = address.toLowerCase()
        if (seen.has(key)) continue
        seen.add(key)
        if (present.has(key)) alreadyMembers.push(address)
        else added.push(address)
      }
      if (added.length > 0) {
        // Only the new addresses are written; a concurrent change to another
        // member is preserved by the native per-address merge.
        await api.updateList(listId, { add_members: added })
      }
      return { added, alreadyMembers }
    },
    onSuccess: () => invalidate([['lists'], ['accounts']]),
  })
}

/** Detail feedback follows the latest operation, including across route remounts. */
export function useListUpdateState(id: string) {
  return useMutationFeedback<api.ListDetail>(queryKeys.listUpdate(id))
}

export function useListAdmissionState(id: string) {
  return useMutationFeedback<api.ListAdmissionView>(queryKeys.listAdmissionUpdate(id))
}

function useMutationFeedback<TData = unknown>(mutationKey: readonly unknown[]) {
  const states = useMutationState({
    filters: { mutationKey, exact: true },
    select: (mutation) => ({
      mutationId: mutation.mutationId,
      status: mutation.state.status,
      error: mutation.state.error,
      data: mutation.state.data as TData | undefined,
    }),
  })
  return states.reduce<(typeof states)[number] | undefined>(
    (latest, state) => (!latest || state.mutationId > latest.mutationId ? state : latest),
    undefined,
  )
}

export function useNativeGroups(filters: NativeDirectoryQuery) {
  return useQuery({
    queryKey: queryKeys.nativeGroups(filters),
    queryFn: () => api.nativeGroups(filters),
    placeholderData: keepPreviousData,
  })
}

export function useNativeGroup(id: string) {
  return useQuery({
    queryKey: queryKeys.nativeGroup(id),
    queryFn: () => api.nativeGroup(id),
    retry: false,
    staleTime: 0,
  })
}

export function useNativeResources(filters: NativeDirectoryQuery) {
  return useQuery({
    queryKey: queryKeys.nativeResources(filters),
    queryFn: () => api.nativeResources(filters),
    placeholderData: keepPreviousData,
  })
}

export function useNativeRoles(filters: NativeDirectoryQuery) {
  return useQuery({
    queryKey: queryKeys.nativeRoles(filters),
    queryFn: () => api.nativeRoles(filters),
    placeholderData: keepPreviousData,
  })
}

export function useNativeOAuthClients(filters: NativeDirectoryQuery) {
  return useQuery({
    queryKey: queryKeys.nativeOAuthClients(filters),
    queryFn: () => api.nativeOAuthClients(filters),
    placeholderData: keepPreviousData,
  })
}

export function useNativeRole(id: string) {
  return useQuery({
    queryKey: queryKeys.nativeRole(id),
    queryFn: () => api.nativeRole(id),
    retry: false,
    staleTime: 0,
  })
}

export function useNativeOAuthClient(id: string) {
  return useQuery({
    queryKey: queryKeys.nativeOAuthClient(id),
    queryFn: () => api.nativeOAuthClient(id),
    retry: false,
    staleTime: 0,
  })
}

export function useNativeDirectoryMutations() {
  const invalidate = useInvalidate()
  const refresh = () => invalidate([['native-groups'], ['native-resources'], ['accounts']])
  return {
    createGroup: useMutation({
      mutationFn: api.createNativeGroup,
      onSuccess: refresh,
    }),
    updateGroup: useMutation({
      mutationFn: ({ id, body }: { id: string; body: api.UpdateGroup }) =>
        api.updateNativeGroup(id, body),
      onSuccess: refresh,
    }),
    updateGroupMember: useMutation({
      mutationFn: ({ id, body }: { id: string; body: api.UpdateGroupMember }) =>
        api.updateNativeGroupMember(id, body),
      onSettled: refresh,
    }),
    removeGroup: useMutation({
      mutationFn: ({ id, confirm }: { id: string; confirm: string }) =>
        api.deleteNativeGroup(id, confirm),
      onSuccess: refresh,
    }),
    createResource: useMutation({
      mutationFn: api.createNativeResource,
      onSuccess: refresh,
    }),
    updateResource: useMutation({
      mutationFn: ({ id, body }: { id: string; body: api.UpdateResource }) =>
        api.updateNativeResource(id, body),
      onSuccess: refresh,
    }),
    removeResource: useMutation({
      mutationFn: ({ id, confirm }: { id: string; confirm: string }) =>
        api.deleteNativeResource(id, confirm),
      onSuccess: refresh,
    }),
  }
}

export function useListMutations(id?: string) {
  const invalidate = useInvalidate()
  const client = useQueryClient()
  return {
    create: useMutation({
      mutationFn: api.createList,
      onSuccess: () => invalidate([['lists']]),
    }),
    update: useMutation({
      mutationKey: queryKeys.listUpdate(id),
      mutationFn: ({ id: target, body }: { id: string; body: api.UpdateList }) =>
        api.updateList(target, body),
      onSuccess: (fresh) => {
        // The next full-set patch must start from the acknowledged directory state.
        client.setQueryData(queryKeys.list(fresh.id), fresh)
        invalidate([['lists'], ['accounts']])
      },
    }),
    remove: useMutation({
      mutationFn: ({ id: target, confirm }: { id: string; confirm: string }) =>
        api.deleteList(target, confirm),
      onSuccess: () => invalidate([['lists'], id ? ['lists', id] : []]),
    }),
  }
}

export interface ListBulkTarget {
  id: string
  email: string
  label: string
}
export interface QueueBulkTarget {
  id: string
  label: string
}

export function useBulkListMutation() {
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: (targets: readonly ListBulkTarget[]) =>
      runBulkAction({
        targets,
        worker: (target) => api.deleteList(target.id, target.email),
      }),
    onSettled: () => invalidate([['lists'], ['audit']]),
  })
}

export function useBulkQueueMutation() {
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: ({
      targets,
      action,
    }: {
      targets: readonly QueueBulkTarget[]
      action: 'retry' | 'delete'
    }) =>
      runBulkAction({
        targets,
        worker: (target) =>
          action === 'retry' ? api.retryQueued(target.id) : api.deleteQueued(target.id),
      }),
    onSettled: () => invalidate([['queue'], ['audit']]),
  })
}

export function useQueueMutations() {
  const invalidate = useInvalidate()
  return {
    retry: useMutation({
      mutationFn: (id: string) => api.retryQueued(id),
      onSuccess: (_data, id) => invalidate([['queue'], ['queue', id]]),
    }),
    remove: useMutation({
      mutationFn: (id: string) => api.deleteQueued(id),
      onSuccess: () => invalidate([['queue']]),
    }),
  }
}

export function useSpamSettings() {
  return useQuery({ queryKey: queryKeys.spamSettings, queryFn: api.spamSettings })
}

/** Refresh even uncertain outcomes; policy writes are never retried automatically. */
export function useSpamMutation<Input, Output>(mutationFn: (input: Input) => Promise<Output>) {
  const client = useQueryClient()
  return useMutation({
    mutationFn,
    retry: false,
    onSettled: async () => {
      await client.invalidateQueries({ queryKey: ['spam'] })
      void client.invalidateQueries({ queryKey: ['audit'] })
    },
  })
}

export function useSpamRules() {
  return useQuery({ queryKey: queryKeys.spamRules, queryFn: api.spamRules })
}

export function usePatchSpamRule() {
  const client = useQueryClient()
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: ({ id, body }: { id: string; body: api.SpamRulePatch }) =>
      api.patchSpamRule(id, body),
    onSuccess: (fresh) => {
      client.setQueryData<api.SpamRule[]>(queryKeys.spamRules, (rules) =>
        rules?.map((rule) => (rule.id === fresh.id ? fresh : rule)),
      )
      invalidate([queryKeys.spamRules, ['audit']])
    },
  })
}

export function useSpamTags() {
  return useQuery({ queryKey: queryKeys.spamTags, queryFn: api.spamTags })
}

export function useSpamDnsbl() {
  return useQuery({ queryKey: queryKeys.spamDnsbl, queryFn: api.spamDnsbl })
}

export function useSpamFileExtensions() {
  return useQuery({ queryKey: queryKeys.spamFileExtensions, queryFn: api.spamFileExtensions })
}

export function useSpamClassifier() {
  return useQuery({ queryKey: queryKeys.spamClassifier, queryFn: api.spamClassifier })
}

export function useSpamPyzor() {
  return useQuery({ queryKey: queryKeys.spamPyzor, queryFn: api.spamPyzor })
}

export function useSpamLlm() {
  return useQuery({ queryKey: queryKeys.spamLlm, queryFn: api.spamLlm })
}

export function useSaveSpamSettings() {
  const invalidate = useInvalidate()
  return useMutation({
    mutationFn: api.saveSpamSettings,
    onSuccess: () => invalidate([['spam'], ['audit']]),
  })
}

/* Branding */

/**
 * Public branding is refreshed on focus after a minute and invalidated by every change.
 */
export const brandingQuery = queryOptions({
  queryKey: queryKeys.branding,
  queryFn: api.branding,
  retry: false,
  staleTime: 60_000,
})

/** Stored branding plus the defaults, for the administration form. */
export function useBrandingSettings() {
  return useQuery({ queryKey: queryKeys.brandingSettings, queryFn: api.brandingSettings })
}

export function useBrandingMutations() {
  const invalidate = useInvalidate()
  const refresh = () => invalidate([['branding'], ['audit']])
  return {
    save: useMutation({ mutationFn: api.saveBranding, onSuccess: refresh }),
    reset: useMutation({ mutationFn: api.resetBranding, onSuccess: refresh }),
    uploadFavicon: useMutation({ mutationFn: api.uploadBrandingFavicon, onSuccess: refresh }),
    clearFavicon: useMutation({ mutationFn: api.clearBrandingFavicon, onSuccess: refresh }),
  }
}
