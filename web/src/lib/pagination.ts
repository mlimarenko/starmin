export const DEFAULT_PAGE_SIZE = 25
export const PAGE_SIZES = [25, 50, 100, 250, 500] as const
export const MAIL_PAGE_SIZES = [25, 50, 100, 200] as const

export function pageSize(value: unknown, choices: readonly number[] = PAGE_SIZES): number {
  const number = Number(value)
  return choices.includes(number) ? number : DEFAULT_PAGE_SIZE
}

export function moveCursor<T>(trail: T[], page: number, next: T | null | undefined): T[] {
  if (page >= 0 && page < trail.length) return trail.slice(0, page)
  if (page === trail.length + 1 && next != null) return [...trail, next]
  return trail
}

/** First, last and neighbouring pages; never allocate an array for the full dataset. */
export function pageButtons(current: number, count: number): (number | 'start-gap' | 'end-gap')[] {
  if (count <= 0) return []
  if (count <= 7) return Array.from({ length: count }, (_, index) => index)
  const centre = Math.max(0, Math.min(current, count - 1))
  const start = Math.max(1, Math.min(centre - 1, count - 4))
  const end = Math.min(count - 2, Math.max(centre + 1, 3))
  return [
    0,
    ...(start > 1 ? ['start-gap' as const] : []),
    ...Array.from({ length: end - start + 1 }, (_, index) => start + index),
    ...(end < count - 2 ? ['end-gap' as const] : []),
    count - 1,
  ]
}
