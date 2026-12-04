/**
 * One typed function per API operation, all through the generated SDK. The SDK
 * client is configured in `client.ts` (CSRF header, 401 redirect); this module
 * only maps the generated operations to readable names and unwraps the results.
 */
import type {
  CleanupSelection,
  CleanupPreview,
  CleanupExecute,
  CleanupResult,
  TableFacetPage,
  AccountDetail,
  AccountSummary,
  AuditEntry,
  AuthConfig,
  AutoReply,
  Branding,
  BrandingDocument,
  BrandingSettings,
  BulkRequest,
  BulkResponse,
  ClusterNodeView,
  ClusterView,
  CreateAccount,
  CreateList,
  DeliveryCondition,
  DeliveryRules,
  Domain,
  DomainDnsZone,
  DomainInventory,
  CreateDomain,
  NativeDomain,
  UpdateDomain,
  Folder,
  ForwardWindow,
  ListDetail,
  ListAdmissionView,
  SenderPolicy,
  SetListAdmission,
  Me,
  MemberKind,
  Message,
  MetricGroup,
  Overview,
  PageAccountSummary,
  PageAuditEntry,
  PageListSummary,
  PageGroupSummary,
  PageResourceSummary,
  GroupSummary,
  GroupDetail,
  ResourceSummary,
  ResourceDetail,
  CreateGroup,
  UpdateGroup,
  UpdateGroupMember,
  CreateResource,
  UpdateResource,
  ResourceKind,
  BookingMode,
  PageRoleSummary,
  RoleSummary,
  RoleDetail,
  PageOAuthClientSummary,
  OAuthClientSummary,
  OAuthClientDetail,
  PageMessageSummary,
  PageQueuedSummary,
  QueuedDetail,
  QueueStatus,
  Report,
  RulesView,
  Series,
  SeriesPoint,
  SourceState,
  SpamExpression,
  SpamRule,
  SpamRulePatch,
  SpamRuleCreate,
  SpamTagCreate,
  SpamTagPatch,
  DnsblServerCreate,
  DnsblServerPatch,
  DnsblSettingsPatch,
  FileExtensionCreate,
  FileExtensionPatch,
  SpamClassifierPatch,
  SpamPyzorPatch,
  SpamSettings,
  SpamSettingsView,
  SpamTag,
  ClassifierView,
  DnsblView,
  FileExtension,
  LlmView,
  PyzorView,
  UpdateAccount,
  UpdateList,
  Window,
  User,
  Users,
  UpdateUser,
  Role,
  ApiToken,
  TokenList,
  CreateToken,
  CreatedToken,
  Capability,
  SettingsPatch,
  SettingsSection,
  SettingsView,
  SaveResult,
  ServerAction,
  ServerActionResult,
  DiagnosticFixture,
  DiagnosticsResult,
  LogsRequest,
  LogsResult,
  BlockedIpView,
  BlockedIps,
  UnblockRequest,
  UnblockResult,
  TaskList,
  TaskView,
  TaskState,
  IndexQueueList,
  IndexQueueView,
  IndexQueueState,
  MailReportList,
  MailReportView,
  MailReportKind,
  MailReportDirection,
  MailReportSource,
  MailReportSourceState,
  MailReportSourceView,
  TelemetryView,
  TracerView,
  TracerPatch,
  PrometheusView,
  TelemetrySaveResult,
  TlsView,
  CertificateView,
  AcmeProviderView,
  EventLevel,
  EventTracingCreate,
  EventTracingPatch,
  EventTracingView,
  LogLevel,
} from './generated/types.gen'
import {
  cleanupPreview as sdkCleanupPreview,
  cleanupExecute as sdkCleanupExecute,
  accountFacets as sdkAccountFacets,
  auditFacets as sdkAuditFacets,
  listFacets as sdkListFacets,
  queueFacets as sdkQueueFacets,
  brandingFaviconDelete as sdkBrandingFaviconDelete,
  brandingFaviconPut as sdkBrandingFaviconPut,
  brandingGet as sdkBrandingGet,
  brandingPut as sdkBrandingPut,
  brandingReset as sdkBrandingReset,
  brandingSettings as sdkBrandingSettings,
  bulk as sdkBulkAccounts,
  accountsCreate as sdkCreateAccount,
  listsCreate as sdkCreateList,
  config as sdkConfig,
  accountsDelete as sdkDeleteAccount,
  listsDelete as sdkDeleteList,
  nativeGroupsCreate as sdkCreateNativeGroup,
  nativeGroupsDelete as sdkDeleteNativeGroup,
  nativeGroupsDetails as sdkNativeGroup,
  nativeGroupsFacets as sdkNativeGroupFacets,
  nativeGroupsList as sdkNativeGroups,
  nativeGroupsUpdate as sdkUpdateNativeGroup,
  nativeGroupsUpdateMember as sdkUpdateNativeGroupMember,
  nativeResourcesCreate as sdkCreateNativeResource,
  nativeResourcesDelete as sdkDeleteNativeResource,
  nativeResourcesDetails as sdkNativeResource,
  nativeResourcesFacets as sdkNativeResourceFacets,
  nativeResourcesList as sdkNativeResources,
  nativeResourcesUpdate as sdkUpdateNativeResource,
  nativeRolesList as sdkNativeRoles,
  nativeRolesFacets as sdkNativeRoleFacets,
  nativeRolesDetails as sdkNativeRole,
  nativeOauthClientsList as sdkNativeOAuthClients,
  nativeOauthClientsFacets as sdkNativeOAuthClientFacets,
  nativeOauthClientsDetails as sdkNativeOAuthClient,
  queueDelete as sdkDeleteQueued,
  deleteRules as sdkDeleteRules,
  accountsDetails as sdkAccount,
  listsDetails as sdkList,
  listsAdmission as sdkListAdmission,
  listsSetAdmission as sdkSetListAdmission,
  queueDetails as sdkQueuedItem,
  domains as sdkDomains,
  nativeDomainInventory as sdkNativeDomainInventory,
  nativeDomainDnsZone as sdkNativeDomainDnsZone,
  nativeDomainCreate as sdkNativeDomainCreate,
  nativeDomainUpdate as sdkNativeDomainUpdate,
  getRules as sdkGetRules,
  accountsList as sdkAccounts,
  auditList as sdkAudit,
  listsList as sdkLists,
  queueList as sdkQueue,
  login as sdkLogin,
  logout as sdkLogout,
  mailboxes as sdkFolders,
  me as sdkMe,
  message as sdkMessage,
  messages as sdkMessages,
  putRules as sdkPutRules,
  retry as sdkRetry,
  overview as sdkMetricsOverview,
  reports as sdkMetricsReport,
  series as sdkMetricsSeries,
  setLock as sdkSetLock,
  setPassword as sdkSetPassword,
  spamClassifier as sdkSpamClassifier,
  spamDnsbl as sdkSpamDnsbl,
  spamFileExtensions as sdkSpamFileExtensions,
  spamLlm as sdkSpamLlm,
  spamPyzor as sdkSpamPyzor,
  spamRules as sdkSpamRules,
  patchSpamRule as sdkPatchSpamRule,
  createSpamRule as sdkCreateSpamRule,
  deleteSpamRule as sdkDeleteSpamRule,
  createSpamTag as sdkCreateSpamTag,
  patchSpamTag as sdkPatchSpamTag,
  deleteSpamTag as sdkDeleteSpamTag,
  createDnsblServer as sdkCreateSpamDnsblServer,
  patchDnsblServer as sdkPatchSpamDnsblServer,
  deleteDnsblServer as sdkDeleteSpamDnsblServer,
  patchDnsblSettings as sdkPatchSpamDnsblSettings,
  createFileExtension as sdkCreateSpamFileExtension,
  patchFileExtension as sdkPatchSpamFileExtension,
  deleteFileExtension as sdkDeleteSpamFileExtension,
  patchSpamClassifier as sdkPatchSpamClassifier,
  patchSpamPyzor as sdkPatchSpamPyzor,
  spamSettings as sdkSpamSettings,
  spamTags as sdkSpamTags,
  saveSpamSettings as sdkSaveSpamSettings,
  accountsUpdate as sdkUpdateAccount,
  listsUpdate as sdkUpdateList,
  users as sdkUsers,
  updateUser as sdkUpdateUser,
  tokenList as sdkTokenList,
  tokenCreate as sdkTokenCreate,
  tokenRevoke as sdkTokenRevoke,
  serverSettings as sdkServerSettings,
  saveServerSettings as sdkSaveServerSettings,
  runServerAction as sdkRunServerAction,
  runServerDiagnostic as sdkRunServerDiagnostic,
  serverLogs as sdkServerLogs,
  serverTls as sdkServerTls,
  serverCluster as sdkServerCluster,
  serverTelemetry as sdkServerTelemetry,
  updateServerTracer as sdkUpdateServerTracer,
  createServerEventLevel as sdkCreateServerEventLevel,
  updateServerEventLevel as sdkUpdateServerEventLevel,
  deleteServerEventLevel as sdkDeleteServerEventLevel,
  blockedIps as sdkBlockedIps,
  unblockIp as sdkUnblockIp,
  tasksList as sdkTasks,
  tasksIndex as sdkTasksIndex,
  tasksReports as sdkTasksReports,
  tasksReportDelete as sdkTasksReportDelete,
  tasksReportReschedule as sdkTasksReportReschedule,
  tasksReschedule as sdkTasksReschedule,
} from './generated/sdk.gen'
import { adminPath } from '@/lib/admin-path'
import { ApiError, unwrap, type SdkResult } from './client'
import { runBulkPackets, type BulkRunSummary } from '@/lib/bulk-runner'

export type {
  CleanupSelection,
  CleanupPreview,
  CleanupExecute,
  CleanupResult,
  TableFacetPage,
  AccountDetail,
  AccountSummary,
  AuditEntry,
  AuthConfig,
  AutoReply,
  Branding,
  BrandingDocument,
  BrandingSettings,
  BulkRequest,
  BulkResponse,
  CreateAccount,
  CreateList,
  DeliveryCondition,
  DeliveryRules,
  Domain,
  Folder,
  ForwardWindow,
  ListDetail,
  ListAdmissionView,
  SenderPolicy,
  SetListAdmission,
  Me,
  MemberKind,
  Message,
  MetricGroup,
  Overview,
  PageAccountSummary,
  PageAuditEntry,
  PageListSummary,
  PageGroupSummary,
  PageResourceSummary,
  GroupSummary,
  GroupDetail,
  ResourceSummary,
  ResourceDetail,
  CreateGroup,
  UpdateGroup,
  UpdateGroupMember,
  CreateResource,
  UpdateResource,
  ResourceKind,
  BookingMode,
  PageRoleSummary,
  RoleSummary,
  RoleDetail,
  PageOAuthClientSummary,
  OAuthClientSummary,
  OAuthClientDetail,
  PageMessageSummary,
  PageQueuedSummary,
  QueuedDetail,
  QueueStatus,
  Report,
  RulesView,
  Series,
  SeriesPoint,
  SourceState,
  SpamExpression,
  SpamRule,
  SpamRulePatch,
  SpamSettings,
  SpamSettingsView,
  SpamTag,
  ClassifierView,
  DnsblView,
  FileExtension,
  LlmView,
  PyzorView,
  UpdateAccount,
  UpdateList,
  User,
  Users,
  UpdateUser,
  Role,
  ApiToken,
  TokenList,
  CreateToken,
  CreatedToken,
  Capability,
  SettingsPatch,
  SettingsSection,
  SettingsView,
  DiagnosticsResult,
  BlockedIpView,
  TaskList,
  TaskView,
  TaskState,
  IndexQueueList,
  IndexQueueView,
  IndexQueueState,
  MailReportList,
  MailReportView,
  MailReportKind,
  MailReportDirection,
  MailReportSource,
  MailReportSourceState,
  MailReportSourceView,
  TelemetryView,
  TracerView,
  TracerPatch,
  PrometheusView,
  TelemetrySaveResult,
  TlsView,
  ClusterNodeView,
  ClusterView,
  CertificateView,
  AcmeProviderView,
  EventLevel,
  EventTracingCreate,
  EventTracingPatch,
  EventTracingView,
  LogLevel,
}

export type {
  SpamRuleCreate,
  SpamTagCreate,
  SpamTagPatch,
  DnsblServerCreate,
  DnsblServerPatch,
  FileExtensionCreate,
  FileExtensionPatch,
  SpamClassifierModel,
  FtrlParameters,
} from './generated/types.gen'

interface PageQuery {
  page?: number
  per_page?: number
}

export interface TableQuery extends PageQuery {
  q?: string
  sort_by?: string
  sort_direction?: 'asc' | 'desc'
  filters?: string
}
export interface TableFacetQuery extends PageQuery {
  column: string
  q?: string
  filters?: string
  search?: string
}
export type AccountQuery = TableQuery
export type AuditQuery = TableQuery
export type ListQuery = TableQuery
export type NativeDirectoryQuery = TableQuery

export interface MessageQuery extends PageQuery {
  folder?: string
  q?: string
}

export type QueueQuery = TableQuery

/* Auth */

export async function authConfig(): Promise<AuthConfig> {
  return unwrap(await sdkConfig())
}

export async function authMe(): Promise<Me> {
  return unwrap(await sdkMe())
}

export async function authLogin(username: string, password: string): Promise<void> {
  return unwrap(await sdkLogin({ body: { username, password } }))
}

export async function authLogout(): Promise<void> {
  return unwrap(await sdkLogout())
}

/* Portal user access */
export async function users(): Promise<Users> {
  return unwrap(await sdkUsers())
}

export async function updateUser(id: number, body: UpdateUser): Promise<User> {
  return unwrap(await sdkUpdateUser({ path: { id }, body }))
}

/* API tokens */

export async function apiTokens(): Promise<TokenList> {
  return unwrap(await sdkTokenList())
}

export async function createApiToken(body: CreateToken): Promise<CreatedToken> {
  return unwrap(await sdkTokenCreate({ body }))
}

export async function revokeApiToken(id: number): Promise<ApiToken> {
  return unwrap(await sdkTokenRevoke({ path: { id } }))
}

export async function domains(): Promise<Domain[]> {
  return unwrap(await sdkDomains())
}

export async function nativeDomainInventory(): Promise<DomainInventory> {
  return unwrap(await sdkNativeDomainInventory())
}

export async function nativeDomainDnsZone(
  id: string,
  signal?: AbortSignal,
): Promise<DomainDnsZone> {
  const result = await unwrap(await sdkNativeDomainDnsZone({ path: { id }, signal }))
  if (typeof result?.name !== 'string' || typeof result.zone_file !== 'string') {
    throw new ApiError(502, 'internal', 'The DNS zone response could not be read')
  }
  return result
}

export async function createNativeDomain(body: CreateDomain): Promise<NativeDomain> {
  return readNativeDomainWrite(await sdkNativeDomainCreate({ body }))
}

export async function updateNativeDomain(id: string, body: UpdateDomain): Promise<NativeDomain> {
  return readNativeDomainWrite(await sdkNativeDomainUpdate({ path: { id }, body }), id)
}

async function readNativeDomainWrite(
  result: SdkResult<NativeDomain>,
  expectedId?: string,
): Promise<NativeDomain> {
  const row = await unwrap(result)
  const dkim = row?.dkim
  if (
    result.error !== undefined ||
    typeof row?.id !== 'string' ||
    !row.id ||
    (expectedId !== undefined && row.id !== expectedId) ||
    typeof row.name !== 'string' ||
    !row.name ||
    typeof row.enabled !== 'boolean' ||
    (row.description != null && typeof row.description !== 'string') ||
    !(
      dkim?.mode === 'manual' ||
      (dkim?.mode === 'automatic' && ['rsa2048', 'rsa3072', 'rsa4096'].includes(dkim.rsa_key_size))
    )
  ) {
    throw new ApiError(
      result.response?.status ?? 0,
      'domains.save_unknown',
      'The domain write response could not be confirmed',
    )
  }
  return row
}

export async function serverSettings(): Promise<SettingsView> {
  return unwrap(await sdkServerSettings())
}

export async function saveServerSettings(body: SettingsPatch): Promise<SaveResult> {
  return unwrap(await sdkSaveServerSettings({ body }))
}

export async function serverTelemetry(): Promise<TelemetryView> {
  return unwrap(await sdkServerTelemetry())
}

export async function serverTls(): Promise<TlsView> {
  return unwrap(await sdkServerTls())
}

export async function serverCluster(): Promise<ClusterView> {
  return unwrap(await sdkServerCluster())
}

export async function updateServerTracer(
  id: string,
  body: TracerPatch,
): Promise<TelemetrySaveResult> {
  return unwrap(await sdkUpdateServerTracer({ path: { id }, body }))
}

export async function createServerEventLevel(
  body: EventTracingCreate,
): Promise<TelemetrySaveResult> {
  return unwrap(await sdkCreateServerEventLevel({ body }))
}

export async function updateServerEventLevel(
  id: string,
  body: EventTracingPatch,
): Promise<TelemetrySaveResult> {
  return unwrap(await sdkUpdateServerEventLevel({ path: { id }, body }))
}

export async function deleteServerEventLevel(id: string): Promise<TelemetrySaveResult> {
  return unwrap(await sdkDeleteServerEventLevel({ path: { id } }))
}

export async function runServerAction(action: ServerAction): Promise<ServerActionResult> {
  return unwrap(await sdkRunServerAction({ body: { action, confirm: true } }))
}

export async function runServerDiagnostic(fixture: DiagnosticFixture): Promise<DiagnosticsResult> {
  return unwrap(await sdkRunServerDiagnostic({ body: { fixture, confirm: true } }))
}

export async function serverLogs(query: LogsRequest): Promise<LogsResult> {
  return unwrap(
    await sdkServerLogs({
      query: {
        limit: query.limit,
        cursor: query.cursor ?? undefined,
        event: query.event ?? undefined,
      },
    }),
  )
}

export async function blockedIps(): Promise<BlockedIps> {
  return unwrap(await sdkBlockedIps())
}

export async function unblockIp(id: string, body: UnblockRequest): Promise<UnblockResult> {
  return unwrap(await sdkUnblockIp({ path: { id }, body }))
}

/* Background tasks and native mail reports */

export async function tasks(): Promise<TaskList> {
  return unwrap(await sdkTasks())
}

export async function tasksIndex(): Promise<IndexQueueList> {
  return unwrap(await sdkTasksIndex())
}

export async function tasksReports(source?: MailReportSource): Promise<MailReportList> {
  return unwrap(await sdkTasksReports({ query: { source } }))
}

export async function rescheduleTask(
  id: string,
  expected: TaskView,
  due_at: string,
): Promise<TaskView> {
  return unwrap(await sdkTasksReschedule({ path: { id }, body: { expected, due_at } }))
}

export async function rescheduleReport(
  report: Pick<MailReportView, 'id' | 'kind'> & { due_at: string },
  due_at: string,
): Promise<void> {
  return unwrap(
    await sdkTasksReportReschedule({
      path: { kind: report.kind, id: report.id },
      body: { expected_due_at: report.due_at, due_at },
    }),
  )
}

export async function deleteIncomingReport(
  report: Pick<MailReportView, 'id' | 'kind'> & { stored_at: string },
): Promise<void> {
  await unwrap(
    await sdkTasksReportDelete({
      path: { kind: report.kind, id: report.id },
      body: { expected_stored_at: report.stored_at },
    }),
  )
}

/* Mailboxes (accounts) */

export async function cleanupPreview(id: string, body: CleanupSelection): Promise<CleanupPreview> {
  return unwrap(await sdkCleanupPreview({ path: { id }, body }))
}

export async function cleanupExecute(id: string, body: CleanupExecute): Promise<CleanupResult> {
  return unwrap(await sdkCleanupExecute({ path: { id }, body }))
}

export async function accounts(params: AccountQuery): Promise<PageAccountSummary> {
  return unwrap(await sdkAccounts({ query: params }))
}

export async function accountFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkAccountFacets({ query: params }))
}

export async function account(id: string): Promise<AccountDetail> {
  return unwrap(await sdkAccount({ path: { id } }))
}

export async function createAccount(body: CreateAccount): Promise<AccountDetail> {
  return unwrap(await sdkCreateAccount({ body }))
}

export async function updateAccount(id: string, body: UpdateAccount): Promise<AccountDetail> {
  return unwrap(await sdkUpdateAccount({ path: { id }, body }))
}

export async function deleteAccount(id: string, confirm: string): Promise<void> {
  await unwrap(await sdkDeleteAccount({ path: { id }, query: { confirm } }))
}

export async function setAccountLock(id: string, locked: boolean): Promise<AccountDetail> {
  return unwrap(await sdkSetLock({ path: { id }, body: { locked } }))
}

/**
 * Apply one bulk action to any number of mailboxes. The selection is validated
 * once, snapshotted, then sent as sequential packets of at most
 * `BULK_PACKET_SIZE` ids; results are aggregated in input order. A packet whose
 * transport fails is reported unknown and every later packet not attempted,
 * never replayed, so known successes are preserved.
 */
export async function bulkAccounts(body: BulkRequest): Promise<BulkRunSummary> {
  const action: BulkRequest['action'] = { ...body.action }
  const ids = [...body.ids]
  return runBulkPackets(
    ids.map((id) => ({ id })),
    async (packet) => unwrap(await sdkBulkAccounts({ body: { action, ids: [...packet] } })),
  )
}

export async function setAccountPassword(id: string, password: string): Promise<void> {
  return unwrap(await sdkSetPassword({ path: { id }, body: { password } }))
}

/* Audit */

export async function audit(params: AuditQuery): Promise<PageAuditEntry> {
  return unwrap(await sdkAudit({ query: params }))
}

export async function auditFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkAuditFacets({ query: params }))
}

/* Mailing lists */

export async function lists(params: ListQuery): Promise<PageListSummary> {
  return unwrap(await sdkLists({ query: params }))
}

export async function listFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkListFacets({ query: params }))
}

export async function list(id: string): Promise<ListDetail> {
  return unwrap(await sdkList({ path: { id } }))
}

export async function listAdmission(id: string): Promise<ListAdmissionView> {
  return unwrap(await sdkListAdmission({ path: { id } }))
}

export async function setListAdmission(
  id: string,
  body: SetListAdmission,
): Promise<ListAdmissionView> {
  return unwrap(await sdkSetListAdmission({ path: { id }, body }))
}

export async function createList(body: CreateList): Promise<ListDetail> {
  return unwrap(await sdkCreateList({ body }))
}

export async function updateList(id: string, body: UpdateList): Promise<ListDetail> {
  return unwrap(await sdkUpdateList({ path: { id }, body }))
}

export async function deleteList(id: string, confirm: string): Promise<void> {
  await unwrap(await sdkDeleteList({ path: { id }, query: { confirm } }))
}

/* Native directory */

export async function nativeGroups(params: TableQuery): Promise<PageGroupSummary> {
  return unwrap(await sdkNativeGroups({ query: params }))
}

export async function nativeGroupFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkNativeGroupFacets({ query: params }))
}

export async function nativeGroup(id: string): Promise<GroupDetail> {
  return unwrap(await sdkNativeGroup({ path: { id } }))
}

export async function createNativeGroup(body: CreateGroup): Promise<GroupDetail> {
  return unwrap(await sdkCreateNativeGroup({ body }))
}

export async function updateNativeGroup(id: string, body: UpdateGroup): Promise<GroupDetail> {
  return unwrap(await sdkUpdateNativeGroup({ path: { id }, body }))
}

export async function updateNativeGroupMember(id: string, body: UpdateGroupMember): Promise<void> {
  return unwrap(await sdkUpdateNativeGroupMember({ path: { id }, body }))
}

export async function deleteNativeGroup(id: string, confirm: string): Promise<void> {
  await unwrap(await sdkDeleteNativeGroup({ path: { id }, query: { confirm } }))
}

export async function nativeResources(params: TableQuery): Promise<PageResourceSummary> {
  return unwrap(await sdkNativeResources({ query: params }))
}

export async function nativeResourceFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkNativeResourceFacets({ query: params }))
}

export async function nativeResource(id: string): Promise<ResourceDetail> {
  return unwrap(await sdkNativeResource({ path: { id } }))
}

export async function createNativeResource(body: CreateResource): Promise<ResourceDetail> {
  return unwrap(await sdkCreateNativeResource({ body }))
}

export async function updateNativeResource(
  id: string,
  body: UpdateResource,
): Promise<ResourceDetail> {
  return unwrap(await sdkUpdateNativeResource({ path: { id }, body }))
}

export async function deleteNativeResource(id: string, confirm: string): Promise<void> {
  await unwrap(await sdkDeleteNativeResource({ path: { id }, query: { confirm } }))
}

export async function nativeRoles(params: TableQuery): Promise<PageRoleSummary> {
  return unwrap(await sdkNativeRoles({ query: params }))
}

export async function nativeRoleFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkNativeRoleFacets({ query: params }))
}

export async function nativeRole(id: string): Promise<RoleDetail> {
  return unwrap(await sdkNativeRole({ path: { id } }))
}

export async function nativeOAuthClients(params: TableQuery): Promise<PageOAuthClientSummary> {
  return unwrap(await sdkNativeOAuthClients({ query: params }))
}

export async function nativeOAuthClientFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkNativeOAuthClientFacets({ query: params }))
}

export async function nativeOAuthClient(id: string): Promise<OAuthClientDetail> {
  return unwrap(await sdkNativeOAuthClient({ path: { id } }))
}

/* Forwarding and auto-reply */

export async function rules(accountId: string): Promise<RulesView> {
  return unwrap(await sdkGetRules({ path: { id: accountId } }))
}

export async function putRules(
  accountId: string,
  body: DeliveryRules,
  replaceActive = false,
): Promise<RulesView> {
  return unwrap(
    await sdkPutRules({
      path: { id: accountId },
      body,
      query: { replace_active: replaceActive || undefined },
    }),
  )
}

export async function deleteRules(accountId: string): Promise<void> {
  return unwrap(await sdkDeleteRules({ path: { id: accountId } }))
}

/* Mail viewer */

export async function folders(accountId: string): Promise<Folder[]> {
  return unwrap(await sdkFolders({ path: { id: accountId } }))
}

export async function messages(
  accountId: string,
  params: MessageQuery,
): Promise<PageMessageSummary> {
  return unwrap(await sdkMessages({ path: { id: accountId }, query: params }))
}

export async function message(accountId: string, messageId: string): Promise<Message> {
  return unwrap(await sdkMessage({ path: { id: accountId, message_id: messageId } }))
}

/** Download URLs opened directly by the browser (they carry the session cookie). */
export function rawMessageUrl(accountId: string, messageId: string): string {
  return adminPath(
    `/api/v1/accounts/${encodeURIComponent(accountId)}/messages/${encodeURIComponent(messageId)}/raw`,
  )
}

export function attachmentUrl(
  accountId: string,
  blobId: string,
  name: string,
  type: string,
): string {
  const query = new URLSearchParams({ name, type })
  return adminPath(
    `/api/v1/accounts/${encodeURIComponent(accountId)}/attachments/${encodeURIComponent(blobId)}?${query}`,
  )
}

/* Queue */

export async function queue(params: QueueQuery): Promise<PageQueuedSummary> {
  return unwrap(await sdkQueue({ query: params }))
}

export async function queueFacets(params: TableFacetQuery): Promise<TableFacetPage> {
  return unwrap(await sdkQueueFacets({ query: params }))
}

export async function queuedItem(id: string): Promise<QueuedDetail> {
  return unwrap(await sdkQueuedItem({ path: { id } }))
}

export async function retryQueued(id: string): Promise<QueuedDetail> {
  return unwrap(await sdkRetry({ path: { id } }))
}

/** Stop delivery to one recipient; the other recipients are left untouched. */

export async function deleteQueued(id: string): Promise<void> {
  await unwrap(await sdkDeleteQueued({ path: { id } }))
}

/* Metrics dashboard */

/** History window of the metrics series endpoint. */
export type MetricsWindow = Window

/** Drill-down report kinds. */
export type ReportKind = 'spam' | 'blocked' | 'errors' | 'queue'

export async function metricsOverview(): Promise<Overview> {
  return unwrap(await sdkMetricsOverview())
}

export async function metricsSeries(window: MetricsWindow): Promise<Series> {
  return unwrap(await sdkMetricsSeries({ query: { window } }))
}

export async function metricsReport(kind: ReportKind): Promise<Report> {
  return unwrap(await sdkMetricsReport({ path: { kind } }))
}

/* Anti-spam */

export async function spamSettings(): Promise<SpamSettingsView> {
  return unwrap(await sdkSpamSettings())
}

export async function saveSpamSettings(body: SpamSettings): Promise<SpamSettingsView> {
  return unwrap(await sdkSaveSpamSettings({ body }))
}

export async function spamRules(): Promise<SpamRule[]> {
  return unwrap(await sdkSpamRules())
}

export async function patchSpamRule(id: string, body: SpamRulePatch): Promise<SpamRule> {
  return unwrap(await sdkPatchSpamRule({ path: { id }, body }))
}

export async function createSpamRule(body: SpamRuleCreate): Promise<SpamRule> {
  return unwrap(await sdkCreateSpamRule({ body }))
}
export async function deleteSpamRule(id: string): Promise<void> {
  return unwrap(await sdkDeleteSpamRule({ path: { id } }))
}
export async function createSpamTag(body: SpamTagCreate): Promise<SpamTag> {
  return unwrap(await sdkCreateSpamTag({ body }))
}
export async function patchSpamTag(id: string, body: SpamTagPatch): Promise<SpamTag> {
  return unwrap(await sdkPatchSpamTag({ path: { id }, body }))
}
export async function deleteSpamTag(id: string): Promise<void> {
  return unwrap(await sdkDeleteSpamTag({ path: { id } }))
}
export async function createSpamDnsblServer(
  body: DnsblServerCreate,
): Promise<DnsblView['servers'][number]> {
  return unwrap(await sdkCreateSpamDnsblServer({ body }))
}
export async function patchSpamDnsblServer(
  id: string,
  body: DnsblServerPatch,
): Promise<DnsblView['servers'][number]> {
  return unwrap(await sdkPatchSpamDnsblServer({ path: { id }, body }))
}
export async function deleteSpamDnsblServer(id: string): Promise<void> {
  return unwrap(await sdkDeleteSpamDnsblServer({ path: { id } }))
}
export async function patchSpamDnsblSettings(body: DnsblSettingsPatch): Promise<DnsblView> {
  return unwrap(await sdkPatchSpamDnsblSettings({ body }))
}
export async function createSpamFileExtension(body: FileExtensionCreate): Promise<FileExtension> {
  return unwrap(await sdkCreateSpamFileExtension({ body }))
}
export async function patchSpamFileExtension(
  id: string,
  body: FileExtensionPatch,
): Promise<FileExtension> {
  return unwrap(await sdkPatchSpamFileExtension({ path: { id }, body }))
}
export async function deleteSpamFileExtension(id: string): Promise<void> {
  return unwrap(await sdkDeleteSpamFileExtension({ path: { id } }))
}
export async function patchSpamClassifier(body: SpamClassifierPatch): Promise<ClassifierView> {
  return unwrap(await sdkPatchSpamClassifier({ body }))
}
export async function patchSpamPyzor(body: SpamPyzorPatch): Promise<PyzorView> {
  return unwrap(await sdkPatchSpamPyzor({ body }))
}

export async function spamTags(): Promise<SpamTag[]> {
  return unwrap(await sdkSpamTags())
}

export async function spamDnsbl(): Promise<DnsblView> {
  return unwrap(await sdkSpamDnsbl())
}

export async function spamFileExtensions(): Promise<FileExtension[]> {
  return unwrap(await sdkSpamFileExtensions())
}

export async function spamClassifier(): Promise<ClassifierView> {
  return unwrap(await sdkSpamClassifier())
}

export async function spamPyzor(): Promise<PyzorView> {
  return unwrap(await sdkSpamPyzor())
}

export async function spamLlm(): Promise<LlmView> {
  return unwrap(await sdkSpamLlm())
}

/* Branding */

/** The document every visitor renders with; public, so the sign-in page can be styled. */
export async function branding(): Promise<BrandingDocument> {
  return unwrap(await sdkBrandingGet())
}

/** Stored branding plus the built-in defaults, for the administration form. */
export async function brandingSettings(): Promise<Branding> {
  return unwrap(await sdkBrandingSettings())
}

export async function saveBranding(body: BrandingSettings): Promise<Branding> {
  return unwrap(await sdkBrandingPut({ body }))
}

export async function resetBranding(): Promise<Branding> {
  return unwrap(await sdkBrandingReset())
}

/**
 * Upload a favicon. The bytes go through a dedicated SDK path: `body` is the binary
 * payload and the client sets `Content-Type` from the file's own type.
 */
export async function uploadBrandingFavicon(file: File): Promise<Branding> {
  return unwrap(
    await sdkBrandingFaviconPut({
      body: file,
      bodySerializer: null,
      headers: {
        'Content-Type':
          file.type || (file.name.toLowerCase().endsWith('.ico') ? 'image/x-icon' : 'image/png'),
      },
    }),
  )
}

export async function clearBrandingFavicon(): Promise<Branding> {
  return unwrap(await sdkBrandingFaviconDelete())
}
