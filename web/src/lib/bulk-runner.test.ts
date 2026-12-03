import { describe, expect, it, vi } from 'vitest'
import { ApiError } from '@/api/client'
import {
  BULK_NOT_ATTEMPTED_CODE,
  BULK_UNKNOWN_CODE,
  BulkValidationError,
  runBulkAction,
  runBulkPackets,
  validateBulkBatch,
  type BulkPacketResponse,
} from './bulk-runner'

describe('validateBulkBatch', () => {
  it('preserves stable API codes for local validation failures', () => {
    for (const [reason, code] of [
      ['empty', 'validation.ids_empty'],
      ['blank', 'validation.id_blank'],
      ['duplicate', 'validation.id_duplicate'],
      ['invalid', 'bulk.invalid'],
    ] as const) {
      expect(new BulkValidationError(reason, 'Invalid selection.').code).toBe(code)
    }
  })
  it('throws empty error when batch is empty', () => {
    expect(() => validateBulkBatch([])).toThrow(BulkValidationError)
    try {
      validateBulkBatch([])
    } catch (e) {
      expect((e as BulkValidationError).reason).toBe('empty')
    }
  })

  it('throws blank error when any id is empty or whitespace', () => {
    expect(() => validateBulkBatch([{ id: 'a' }, { id: '   ' }])).toThrow(BulkValidationError)
    try {
      validateBulkBatch([{ id: 'a' }, { id: '' }])
    } catch (e) {
      expect((e as BulkValidationError).reason).toBe('blank')
    }
  })

  it('throws duplicate error when batch contains duplicate ids', () => {
    expect(() => validateBulkBatch([{ id: 'item-1' }, { id: 'item-2' }, { id: 'item-1' }])).toThrow(
      BulkValidationError,
    )
    try {
      validateBulkBatch([{ id: 'item-1' }, { id: 'item-1' }])
    } catch (e) {
      expect((e as BulkValidationError).reason).toBe('duplicate')
    }
  })

  it('detects a duplicate that differs only by surrounding whitespace', () => {
    try {
      validateBulkBatch([{ id: ' a ' }, { id: 'a' }])
      throw new Error('expected a duplicate error')
    } catch (e) {
      expect((e as BulkValidationError).reason).toBe('duplicate')
    }
  })

  it('returns the trimmed canonical ids', () => {
    expect(validateBulkBatch([{ id: ' a ' }, { id: 'b' }])).toEqual(['a', 'b'])
  })

  it('passes on a valid unique non-empty batch', () => {
    expect(() => validateBulkBatch([{ id: 'a' }, { id: 'b' }, { id: 'c' }])).not.toThrow()
  })

  it('accepts a selection larger than the former 100-row client cap', () => {
    const targets = Array.from({ length: 1091 }, (_, index) => ({ id: `id-${index}` }))
    expect(validateBulkBatch(targets)).toHaveLength(1091)
  })
})

describe('runBulkAction', () => {
  it('executes all 1091 targets without a total cap while bounding active calls', async () => {
    const targets = Array.from({ length: 1091 }, (_, index) => ({ id: `id-${index}` }))
    let active = 0
    let maximum = 0
    const worker = vi.fn(async () => {
      active++
      maximum = Math.max(maximum, active)
      await Promise.resolve()
      active--
    })
    const result = await runBulkAction({ targets, worker, concurrency: 9 })
    expect(worker).toHaveBeenCalledTimes(1091)
    expect(maximum).toBeLessThanOrEqual(4)
    expect(result.succeeded).toBe(1091)
    expect(result.failed).toBe(0)
    expect(result.results.map((item) => item.id)).toEqual(targets.map((item) => item.id))
  })
  it('rejects non-finite or non-integer concurrency before dispatch', async () => {
    const worker = vi.fn()
    for (const concurrency of [0, -1, NaN, Infinity, 1.5]) {
      await expect(runBulkAction({ targets: [{ id: 'a' }], worker, concurrency })).rejects.toThrow(
        BulkValidationError,
      )
    }
    expect(worker).not.toHaveBeenCalled()
  })
  it('makes NO worker calls if validation fails', async () => {
    const worker = vi.fn().mockResolvedValue(undefined)
    await expect(
      runBulkAction({
        targets: [{ id: 'a' }, { id: 'a' }],
        worker,
      }),
    ).rejects.toThrow(BulkValidationError)
    expect(worker).not.toHaveBeenCalled()
  })

  it('preserves exact input order even when worker resolution finishes out of order', async () => {
    const targets = [{ id: 'slow' }, { id: 'fast' }, { id: 'medium' }]
    const worker = vi.fn().mockImplementation(async (target: { id: string }) => {
      if (target.id === 'slow') {
        await new Promise((resolve) => setTimeout(resolve, 30))
      } else if (target.id === 'medium') {
        await new Promise((resolve) => setTimeout(resolve, 15))
      } else {
        await new Promise((resolve) => setTimeout(resolve, 1))
      }
    })

    const summary = await runBulkAction({
      targets,
      worker,
      concurrency: 3,
    })

    expect(summary.results.map((r) => r.id)).toEqual(['slow', 'fast', 'medium'])
    expect(summary.succeeded).toBe(3)
    expect(summary.failed).toBe(0)
    expect(summary.succeededIds).toEqual(['slow', 'fast', 'medium'])
    expect(summary.failedIds).toEqual([])
  })

  it('limits concurrency to bounded maximum (3 or 4)', async () => {
    let active = 0
    let maxObservedActive = 0

    const targets = Array.from({ length: 12 }, (_, i) => ({ id: `id-${i}` }))
    const worker = vi.fn().mockImplementation(async () => {
      active++
      maxObservedActive = Math.max(maxObservedActive, active)
      await new Promise((resolve) => setTimeout(resolve, 10))
      active--
    })

    await runBulkAction({
      targets,
      worker,
      concurrency: 3,
    })

    expect(maxObservedActive).toBeLessThanOrEqual(3)
    expect(targets.length).toBe(12)
    expect(worker).toHaveBeenCalledTimes(12)
  })

  it('handles partial failures accurately without false all-success', async () => {
    const targets = [{ id: 'item-1' }, { id: 'item-2' }, { id: 'item-3' }, { id: 'item-4' }]
    const worker = vi.fn().mockImplementation(async (target: { id: string }) => {
      if (target.id === 'item-2') {
        throw new ApiError(404, 'not_found', 'Item not found')
      }
      if (target.id === 'item-4') {
        throw new Error('network down')
      }
    })

    const summary = await runBulkAction({
      targets,
      worker,
      concurrency: 2,
    })

    expect(summary.succeeded).toBe(2)
    expect(summary.failed).toBe(2)
    expect(summary.succeededIds).toEqual(['item-1', 'item-3'])
    expect(summary.failedIds).toEqual(['item-2', 'item-4'])

    expect(summary.results[0]).toEqual({ id: 'item-1', outcome: 'ok' })
    expect(summary.results[1].id).toBe('item-2')
    expect(summary.results[1].outcome).toBe('error')
    expect(summary.results[1].code).toBe('not_found')

    expect(summary.results[2]).toEqual({ id: 'item-3', outcome: 'ok' })
    expect(summary.results[3].id).toBe('item-4')
    expect(summary.results[3].outcome).toBe('error')
    expect(summary.results[3].code).toBe('unknown')
  })

  it('carries the target email into the result rows of the worker flow', async () => {
    const targets = [
      { id: 'acc-1', email: 'alice@example.org' },
      { id: 'acc-2', email: 'bob@example.org' },
    ]
    const worker = vi.fn().mockImplementation(async (target: { id: string }) => {
      if (target.id === 'acc-2') {
        throw new ApiError(409, 'stalwart.rejected', 'rejected')
      }
    })

    const summary = await runBulkAction({ targets, worker })

    expect(summary.results[0]).toMatchObject({
      id: 'acc-1',
      email: 'alice@example.org',
      outcome: 'ok',
    })
    expect(summary.results[1]).toMatchObject({
      id: 'acc-2',
      email: 'bob@example.org',
      outcome: 'error',
      code: 'stalwart.rejected',
    })
  })

  it('handles complete failure when backend service is down', async () => {
    const targets = [{ id: 'item-1' }, { id: 'item-2' }]
    const worker = vi.fn().mockRejectedValue(new ApiError(503, 'stalwart.unavailable', 'down'))

    const summary = await runBulkAction({
      targets,
      worker,
    })

    expect(summary.succeeded).toBe(0)
    expect(summary.failed).toBe(2)
    expect(summary.failedIds).toEqual(['item-1', 'item-2'])
    expect(summary.succeededIds).toEqual([])
    expect(summary.results.every((r) => r.code === 'stalwart.unavailable')).toBe(true)
  })
})

function okResponse(ids: readonly string[]): BulkPacketResponse {
  return { results: ids.map((id) => ({ id, outcome: 'ok' as const, email: `${id}@example.com` })) }
}

describe('runBulkPackets', () => {
  it('sends 1091 targets as 11 sequential packets of 100 and keeps input order', async () => {
    const targets = Array.from({ length: 1091 }, (_, index) => ({ id: `id-${index}` }))
    const packets: string[][] = []
    const send = vi.fn(async (ids: readonly string[]) => {
      packets.push([...ids])
      return okResponse(ids)
    })

    const summary = await runBulkPackets(targets, send)

    expect(send).toHaveBeenCalledTimes(11)
    expect(packets.map((packet) => packet.length)).toEqual([
      100, 100, 100, 100, 100, 100, 100, 100, 100, 100, 91,
    ])
    expect(packets[0][0]).toBe('id-0')
    expect(packets[10][0]).toBe('id-1000')
    expect(packets[10].at(-1)).toBe('id-1090')
    expect(summary.succeeded).toBe(1091)
    expect(summary.failed).toBe(0)
    expect(summary.results.map((item) => item.id)).toEqual(targets.map((target) => target.id))
    expect(summary.results[0].email).toBe('id-0@example.com')
  })

  it('runs packets strictly one at a time', async () => {
    const targets = Array.from({ length: 250 }, (_, index) => ({ id: `id-${index}` }))
    const packets: string[][] = []
    const resolvers: (() => void)[] = []
    const send = vi.fn((ids: readonly string[]) => {
      packets.push([...ids])
      return new Promise<BulkPacketResponse>((resolve) => {
        resolvers.push(() => resolve(okResponse(ids)))
      })
    })

    const running = runBulkPackets(targets, send)
    expect(packets).toHaveLength(1)

    resolvers[0]()
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(packets).toHaveLength(2)

    resolvers[1]()
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(packets).toHaveLength(3)

    resolvers[2]()
    const summary = await running
    expect(summary.succeeded).toBe(250)
  })

  it('makes no request at all when a duplicate spans a packet boundary', async () => {
    const ids = Array.from({ length: 1091 }, (_, index) => `id-${index}`)
    ids[1090] = 'id-0'
    const send = vi.fn(async (packet: readonly string[]) => okResponse(packet))

    await expect(
      runBulkPackets(
        ids.map((id) => ({ id })),
        send,
      ),
    ).rejects.toThrow(BulkValidationError)
    expect(send).not.toHaveBeenCalled()
  })

  it('sends trimmed canonical ids in the captured order', async () => {
    const targets = [{ id: ' a ' }, { id: 'b' }, { id: 'c' }]
    const send = vi.fn(async (ids: readonly string[]) => okResponse(ids))
    const summary = await runBulkPackets(targets, send)
    expect(send).toHaveBeenCalledWith(['a', 'b', 'c'])
    expect(summary.results.map((item) => item.id)).toEqual(['a', 'b', 'c'])
  })

  it('keeps earlier successes when a later packet transport fails, without replay', async () => {
    const targets = Array.from({ length: 250 }, (_, index) => ({ id: `id-${index}` }))
    const packets: number[] = []
    const send = vi.fn(async (ids: readonly string[]) => {
      packets.push(ids.length)
      if (packets.length === 2) {
        throw new ApiError(500, 'http.500', 'boom')
      }
      return okResponse(ids)
    })

    const summary = await runBulkPackets(targets, send)

    expect(packets).toEqual([100, 100])
    expect(send).toHaveBeenCalledTimes(2)
    expect(summary.succeeded).toBe(100)
    expect(summary.failed).toBe(150)
    expect(summary.succeededIds).toEqual(targets.slice(0, 100).map((target) => target.id))
    expect(summary.results.slice(0, 100).every((item) => item.outcome === 'ok')).toBe(true)
    expect(summary.results.slice(100, 200).every((item) => item.code === BULK_UNKNOWN_CODE)).toBe(
      true,
    )
    expect(summary.results.slice(200).every((item) => item.code === BULK_NOT_ATTEMPTED_CODE)).toBe(
      true,
    )
  })

  it('keeps earlier successes when a later packet rejects without an HTTP response', async () => {
    const targets = Array.from({ length: 150 }, (_, index) => ({ id: `id-${index}` }))
    const send = vi.fn(async (ids: readonly string[]) => {
      if (ids[0] === 'id-100') throw new Error('network down')
      return okResponse(ids)
    })

    const summary = await runBulkPackets(targets, send)

    expect(send).toHaveBeenCalledTimes(2)
    expect(summary.succeeded).toBe(100)
    expect(summary.results.slice(100).every((item) => item.code === BULK_UNKNOWN_CODE)).toBe(true)
  })

  it('halts later packets when a packet response reports an upstream outage', async () => {
    const targets = Array.from({ length: 250 }, (_, index) => ({ id: `id-${index}` }))
    const send = vi.fn(async (ids: readonly string[]) => ({
      results: ids.map((id, index) => ({
        id,
        outcome: index === 5 ? ('error' as const) : ('ok' as const),
        code: index === 5 ? 'stalwart.unavailable' : null,
      })),
    }))

    const summary = await runBulkPackets(targets, send)

    expect(send).toHaveBeenCalledTimes(1)
    expect(summary.succeeded).toBe(99)
    expect(summary.failed).toBe(151)
    expect(summary.results[5].code).toBe('stalwart.unavailable')
    expect(summary.results.slice(100).every((item) => item.code === BULK_NOT_ATTEMPTED_CODE)).toBe(
      true,
    )
  })

  it('never enlarges a packet beyond the transport bound', async () => {
    const targets = Array.from({ length: 250 }, (_, index) => ({ id: `id-${index}` }))
    const packets: number[] = []
    const send = vi.fn(async (ids: readonly string[]) => {
      packets.push(ids.length)
      return okResponse(ids)
    })

    await runBulkPackets(targets, send, 1000)
    expect(packets).toEqual([100, 100, 50])
  })

  it('rejects an invalid packet size before any request', async () => {
    const send = vi.fn(async (ids: readonly string[]) => okResponse(ids))
    for (const packetSize of [0, -1, NaN, Infinity, 1.5]) {
      await expect(runBulkPackets([{ id: 'a' }], send, packetSize)).rejects.toThrow(
        BulkValidationError,
      )
    }
    expect(send).not.toHaveBeenCalled()
  })
})
