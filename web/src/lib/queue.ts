/** Delivery states a recipient can still be stopped from. */
const CANCELABLE_RECIPIENT_STATUSES = new Set(['scheduled', 'temporary_failure'])

/** A recipient may be cancelled only while its delivery is still pending. */
export function isCancelableRecipient(status: string): boolean {
  return CANCELABLE_RECIPIENT_STATUSES.has(status)
}
