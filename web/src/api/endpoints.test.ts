import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { bulkAccounts } from './endpoints'
import { client } from './generated/client.gen'
import { BULK_NOT_ATTEMPTED_CODE, BULK_UNKNOWN_CODE, BulkValidationError } from '@/lib/bulk-runner'

interface BulkBody {
  action: unknown
  ids: string[]
}

type StubHandler = (body: BulkBody, call: number) => Response | Promise<Response>

let requests: BulkBody[]
let baseUrl: string

function stubFetch(handler: StubHandler): void {
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const request = input instanceof Request ? input : new Request(input, init)
    const body = (await request.clone().json()) as BulkBody
    requests.push(body)
    return handler(body, requests.length)
  })
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  })
}

function okBody(ids: readonly string[]) {
  return {
    succeeded: ids.length,
    failed: 0,
    results: ids.map((id) => ({ id, email: `${id}@example.com`, outcome: 'ok' })),
  }
}

beforeEach(() => {
  requests = []
  // The generated client builds a relative URL from `baseUrl: ''`, which Node's
  // Request cannot parse; give the real transport an absolute origin.
  baseUrl = client.getConfig().baseUrl ?? ''
  client.setConfig({ baseUrl: 'http://localhost' })
})

afterEach(() => {
  client.setConfig({ baseUrl })
  vi.unstubAllGlobals()
})

describe('bulkAccounts transport', () => {
  it('stops after an incomplete response without discarding earlier confirmed packets', async () => {
    stubFetch((body, call) => jsonResponse(okBody(call === 2 ? body.ids.slice(0, 99) : body.ids)))
    const ids = Array.from({ length: 250 }, (_, index) => `id-${index}`)
    const summary = await bulkAccounts({ action: { type: 'lock', locked: true }, ids })
    expect(requests).toHaveLength(2)
    expect(summary.succeededIds).toEqual(ids.slice(0, 100))
    expect(summary.results.slice(100, 200).every((item) => item.code === BULK_UNKNOWN_CODE)).toBe(
      true,
    )
    expect(summary.results.slice(200).every((item) => item.code === BULK_NOT_ATTEMPTED_CODE)).toBe(
      true,
    )
  })
  it('sends a 1091-id selection as 11 packets (100x10 + 91) and aggregates in order', async () => {
    stubFetch((body) => jsonResponse(okBody(body.ids)))
    const ids = Array.from({ length: 1091 }, (_, index) => `id-${index}`)
    const action = { type: 'lock', locked: true } as const

    const summary = await bulkAccounts({ action, ids })

    expect(requests).toHaveLength(11)
    expect(requests.map((body) => body.ids.length)).toEqual([
      100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 91,
    ])
    expect(requests.every((body) => JSON.stringify(body.action) === JSON.stringify(action))).toBe(
      true,
    )
    expect(requests[0].ids[0]).toBe('id-0')
    expect(requests[10].ids.at(-1)).toBe('id-1090')
    expect(summary.succeeded).toBe(1091)
    expect(summary.failed).toBe(0)
    expect(summary.results.map((item) => item.id)).toEqual(ids)
    expect(summary.results[0].email).toBe('id-0@example.com')
    expect(summary.results[1090].email).toBe('id-1090@example.com')
  })

  it('sends trimmed canonical ids and preserves server email/code per item', async () => {
    stubFetch(() =>
      jsonResponse({
        succeeded: 2,
        failed: 1,
        results: [
          { id: 'a', email: 'a@example.com', outcome: 'ok' },
          { id: 'b', outcome: 'error', code: 'not_found' },
          { id: 'c', outcome: 'error', code: 'validation.id_blank' },
        ],
      }),
    )

    const summary = await bulkAccounts({
      action: { type: 'quota', quota_bytes: 1024 },
      ids: [' a ', 'b', 'c'],
    })

    expect(requests).toHaveLength(1)
    expect(requests[0].ids).toEqual(['a', 'b', 'c'])
    expect(summary.succeeded).toBe(1)
    expect(summary.failed).toBe(2)
    expect(summary.results[0]).toMatchObject({ id: 'a', email: 'a@example.com', outcome: 'ok' })
    expect(summary.results[1]).toMatchObject({ id: 'b', outcome: 'error', code: 'not_found' })
    expect(summary.results[2]).toMatchObject({
      id: 'c',
      outcome: 'error',
      code: 'validation.id_blank',
    })
  })

  it('makes no HTTP request when a duplicate spans a packet boundary', async () => {
    stubFetch((body) => jsonResponse(okBody(body.ids)))
    const ids = Array.from({ length: 1091 }, (_, index) => `id-${index}`)
    ids[1090] = 'id-0'

    await expect(bulkAccounts({ action: { type: 'lock', locked: false }, ids })).rejects.toThrow(
      BulkValidationError,
    )
    expect(requests).toHaveLength(0)
  })

  it('keeps earlier successes and marks the failed packet unknown, later not attempted', async () => {
    stubFetch((body, call) =>
      call === 2
        ? jsonResponse({ code: 'internal', message: 'boom' }, 500)
        : jsonResponse(okBody(body.ids)),
    )
    const ids = Array.from({ length: 250 }, (_, index) => `id-${index}`)

    const summary = await bulkAccounts({
      action: { type: 'lock', locked: true },
      ids,
    })

    expect(requests).toHaveLength(2)
    expect(summary.succeeded).toBe(100)
    expect(summary.failed).toBe(150)
    expect(summary.succeededIds).toEqual(ids.slice(0, 100))
    expect(summary.results.slice(0, 100).every((item) => item.outcome === 'ok')).toBe(true)
    expect(summary.results.slice(100, 200).every((item) => item.code === BULK_UNKNOWN_CODE)).toBe(
      true,
    )
    expect(summary.results.slice(200).every((item) => item.code === BULK_NOT_ATTEMPTED_CODE)).toBe(
      true,
    )
  })

  it('treats a network failure as an unknown packet rather than a thrown run', async () => {
    stubFetch((body, call) => {
      if (call === 2) throw new Error('network down')
      return jsonResponse(okBody(body.ids))
    })
    const ids = Array.from({ length: 150 }, (_, index) => `id-${index}`)

    const summary = await bulkAccounts({ action: { type: 'lock', locked: true }, ids })

    expect(requests).toHaveLength(2)
    expect(summary.succeeded).toBe(100)
    expect(summary.results.slice(100).every((item) => item.code === BULK_UNKNOWN_CODE)).toBe(true)
  })

  it('halts later packets when a response reports a per-item outage', async () => {
    stubFetch((body) =>
      jsonResponse({
        succeeded: 99,
        failed: 1,
        results: body.ids.map((id, index) =>
          index === 0
            ? { id, outcome: 'error', code: 'stalwart.unavailable' }
            : { id, email: `${id}@example.com`, outcome: 'ok' },
        ),
      }),
    )
    const ids = Array.from({ length: 250 }, (_, index) => `id-${index}`)

    const summary = await bulkAccounts({ action: { type: 'lock', locked: true }, ids })

    expect(requests).toHaveLength(1)
    expect(summary.succeeded).toBe(99)
    expect(summary.failed).toBe(151)
    expect(summary.results[0].code).toBe('stalwart.unavailable')
    expect(summary.results.slice(100).every((item) => item.code === BULK_NOT_ATTEMPTED_CODE)).toBe(
      true,
    )
  })
})
