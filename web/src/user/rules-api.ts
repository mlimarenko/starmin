/**
 * Typed personal-rules operations for the mail-user surface, all through the generated
 * personal SDK (`@/api/user-generated`). Error unwrapping reuses the panel's `unwrap`;
 * no DTO is copied by hand. The active Sieve script name belongs to the server, never
 * to the request.
 */
import { unwrap } from '@/api/client'
import {
  userRulesDelete as sdkDelete,
  userRulesGet as sdkGet,
  userRulesPut as sdkPut,
} from '@/api/user-generated/sdk.gen'
import type {
  AutoReply,
  DeliveryCondition,
  DeliveryRules,
  ForwardWindow,
  RulesView,
} from '@/api/user-generated/types.gen'

export type { AutoReply, DeliveryCondition, DeliveryRules, ForwardWindow, RulesView }

export async function getRules(): Promise<RulesView> {
  return unwrap(await sdkGet())
}

/** `replaceActive` is required to overwrite an active script the panel does not own. */
export async function saveRules(body: DeliveryRules, replaceActive = false): Promise<RulesView> {
  return unwrap(await sdkPut({ body, query: { replace_active: replaceActive } }))
}

export async function deleteRules(): Promise<void> {
  await unwrap(await sdkDelete())
}
