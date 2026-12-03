import { isApiError } from '@/api/client'

export type BulkValidationReason = 'empty' | 'blank' | 'duplicate' | 'invalid'

export class BulkValidationError extends Error {
  readonly reason: BulkValidationReason
  readonly code: string

  constructor(reason: BulkValidationReason, message: string) {
    super(message)
    this.name = 'BulkValidationError'
    this.reason = reason
    this.code = {
      empty: 'validation.ids_empty',
      blank: 'validation.id_blank',
      duplicate: 'validation.id_duplicate',
      invalid: 'bulk.invalid',
    }[reason]
  }
}

export interface BulkRunnerTarget {
  id: string
  label?: string
  /** Address carried into the result rows when the worker flow has no server echo. */
  email?: string
}

export interface BulkRunOptions<T extends BulkRunnerTarget> {
  targets: readonly T[]
  worker: (target: T) => Promise<void | unknown>
  concurrency?: number
}

interface BulkRunItemResult {
  id: string
  label?: string
  email?: string | null
  outcome: 'ok' | 'error'
  code?: string | null
  error?: unknown
}

export interface BulkRunSummary {
  succeeded: number
  failed: number
  results: BulkRunItemResult[]
  failedIds: string[]
  succeededIds: string[]
}

/**
 * Most ids one bulk HTTP request may carry. This bounds the request body, not
 * the selection: `runBulkPackets` splits any selection into packets of this
 * size and sends them one after another, so no total count is capped.
 */
const BULK_PACKET_SIZE = 100

/** Outcome of a packet the transport could not confirm; its writes are uncertain. */
export const BULK_UNKNOWN_CODE = 'bulk.unknown'

/** Outcome of a target never sent because an earlier packet halted the run. */
export const BULK_NOT_ATTEMPTED_CODE = 'bulk.not_attempted'

/** Per-item codes that mean the upstream or audit store cannot serve more ids. */
const BULK_OUTAGE_CODES = new Set(['internal', 'stalwart.unavailable'])

/** Whether a per-item error code stops every later packet, as the backend does. */
function isBulkOutageCode(code: string | null | undefined): boolean {
  return code != null && BULK_OUTAGE_CODES.has(code)
}

/** One per-target outcome returned by the bulk endpoint. */
interface BulkPacketResult {
  id: string
  outcome: 'ok' | 'error'
  email?: string | null
  code?: string | null
}

/** The bulk endpoint's response: one outcome per requested id, in request order. */
export interface BulkPacketResponse {
  results: readonly BulkPacketResult[]
}

/**
 * Validate a batch of targets before executing any calls. Returns the canonical
 * (trimmed) ids. Throws BulkValidationError if the batch is empty, contains
 * blank ids, or repeats an id once trimmed -- across the whole selection, so a
 * duplicate spanning two packets is still caught before the first request.
 */
export function validateBulkBatch<T extends BulkRunnerTarget>(targets: readonly T[]): string[] {
  if (targets.length === 0) {
    throw new BulkValidationError('empty', 'Bulk batch cannot be empty.')
  }
  const seen = new Set<string>()
  const ids: string[] = []
  for (const target of targets) {
    const id = target.id.trim()
    if (id.length === 0) {
      throw new BulkValidationError('blank', 'Target ID cannot be blank.')
    }
    if (seen.has(id)) {
      throw new BulkValidationError('duplicate', `Duplicate target ID in batch: ${id}`)
    }
    seen.add(id)
    ids.push(id)
  }
  return ids
}

/**
 * Extract a stable error code from an unknown caught error.
 */
function extractErrorCode(error: unknown): string {
  if (isApiError(error)) {
    return error.code
  }
  if (
    error &&
    typeof error === 'object' &&
    'code' in error &&
    typeof error.code === 'string' &&
    error.code.trim() !== ''
  ) {
    return error.code
  }
  return 'unknown'
}

/**
 * Execute a bulk operation across items with bounded concurrency.
 * Validates the entire batch before any worker calls are made.
 * Preserves exact input order in the results.
 */
export async function runBulkAction<T extends BulkRunnerTarget>({
  targets,
  worker,
  concurrency = 3,
}: BulkRunOptions<T>): Promise<BulkRunSummary> {
  validateBulkBatch(targets)

  if (!Number.isInteger(concurrency) || concurrency < 1) {
    throw new BulkValidationError('invalid', 'Invalid bulk concurrency.')
  }
  const boundedConcurrency = Math.min(concurrency, 4)
  const results = new Array<BulkRunItemResult>(targets.length)
  let nextIndex = 0

  async function processNext(): Promise<void> {
    while (nextIndex < targets.length) {
      const index = nextIndex++
      const target = targets[index]
      try {
        await worker(target)
        results[index] = {
          id: target.id,
          label: target.label,
          email: target.email,
          outcome: 'ok',
        }
      } catch (err) {
        results[index] = {
          id: target.id,
          label: target.label,
          email: target.email,
          outcome: 'error',
          code: extractErrorCode(err),
          error: err,
        }
      }
    }
  }

  const pool = Array.from({ length: Math.min(boundedConcurrency, targets.length) }, () =>
    processNext(),
  )
  await Promise.all(pool)

  return summarize(results)
}

/**
 * Execute a bulk selection as sequential bounded packets. The whole selection is
 * validated once, then frozen into packets before the first request, so a later
 * UI change cannot redirect a packet. Each packet is one HTTP request; packets
 * run strictly one at a time to keep the request body and server work bounded.
 *
 * A packet the transport cannot confirm is reported `bulk.unknown` and every
 * later packet `bulk.not_attempted`; a packet response carrying an upstream or
 * audit outage code also stops the run. Known successful results are never
 * discarded and no packet is replayed.
 */
export async function runBulkPackets<T extends BulkRunnerTarget>(
  targets: readonly T[],
  send: (ids: readonly string[]) => Promise<BulkPacketResponse>,
  packetSize: number = BULK_PACKET_SIZE,
): Promise<BulkRunSummary> {
  const ids = validateBulkBatch(targets)
  if (!Number.isInteger(packetSize) || packetSize < 1) {
    throw new BulkValidationError('invalid', 'Invalid bulk packet size.')
  }
  const boundedPacketSize = Math.min(packetSize, BULK_PACKET_SIZE)

  const labels = new Map(ids.map((id, index) => [id, targets[index].label]))
  const packets: string[][] = []
  for (let start = 0; start < ids.length; start += boundedPacketSize) {
    packets.push(ids.slice(start, start + boundedPacketSize))
  }

  const results = new Array<BulkRunItemResult>(ids.length)
  const indexById = new Map(ids.map((id, index) => [id, index]))
  const assign = (id: string, result: BulkRunItemResult) => {
    results[indexById.get(id)!] = result
  }

  for (const packet of packets) {
    let response: BulkPacketResponse
    try {
      response = await send(packet)
      if (
        !Array.isArray(response.results) ||
        response.results.length !== packet.length ||
        new Set(response.results.map((item) => item.id)).size !== packet.length ||
        response.results.some(
          (item) =>
            !packet.includes(item.id) || (item.outcome !== 'ok' && item.outcome !== 'error'),
        )
      ) {
        throw new Error('Invalid bulk packet response.')
      }
    } catch {
      for (const id of packet) {
        assign(id, {
          id,
          label: labels.get(id),
          outcome: 'error',
          code: BULK_UNKNOWN_CODE,
        })
      }
      break
    }
    const byId = new Map(response.results.map((item) => [item.id, item]))
    let outage = false
    for (const id of packet) {
      const item = byId.get(id)
      if (!item) {
        assign(id, {
          id,
          label: labels.get(id),
          outcome: 'error',
          code: BULK_UNKNOWN_CODE,
        })
        continue
      }
      if (item.outcome === 'error' && isBulkOutageCode(item.code)) outage = true
      assign(id, {
        id,
        label: labels.get(id),
        outcome: item.outcome,
        code: item.code,
        email: item.email,
      })
    }
    if (outage) break
  }

  for (let index = 0; index < results.length; index++) {
    if (results[index] === undefined) {
      results[index] = {
        id: ids[index],
        label: labels.get(ids[index]),
        outcome: 'error',
        code: BULK_NOT_ATTEMPTED_CODE,
      }
    }
  }

  return summarize(results)
}

function summarize(results: BulkRunItemResult[]): BulkRunSummary {
  let succeeded = 0
  let failed = 0
  const failedIds: string[] = []
  const succeededIds: string[] = []

  for (const item of results) {
    if (item.outcome === 'ok') {
      succeeded++
      succeededIds.push(item.id)
    } else {
      failed++
      failedIds.push(item.id)
    }
  }

  return { succeeded, failed, results, failedIds, succeededIds }
}
