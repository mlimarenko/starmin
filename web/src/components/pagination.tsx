import { ChevronLeft, ChevronRight, Ellipsis } from 'lucide-react'

import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'
import { PAGE_SIZES, pageButtons } from '@/lib/pagination'

interface PaginationControls {
  page: number
  perPage?: number
  onPage: (page: number) => void
  onPerPage?: (size: number) => void
  pageSizes?: readonly number[]
  disabled?: boolean
}

export type CursorPagination = PaginationControls & { hasNext: boolean; total?: number }
type PaginationProps =
  (PaginationControls & { perPage: number; total: number; hasNext?: never }) | CursorPagination

export function Pagination({
  page,
  perPage,
  total,
  hasNext,
  onPage,
  onPerPage,
  pageSizes = PAGE_SIZES,
  disabled = false,
}: PaginationProps) {
  const { t } = useI18n()
  const pageCount =
    hasNext !== undefined
      ? total === 0 && page === 0 && !hasNext
        ? 0
        : page + 1 + Number(hasNext)
      : total !== undefined && perPage !== undefined && perPage > 0 && Number.isFinite(total)
        ? Math.max(0, Math.ceil(total / perPage))
        : 0
  const lastPage = Math.max(0, pageCount - 1)
  function navigate(target: number) {
    const bounded = Math.max(0, Math.min(target, lastPage))
    if (!disabled && pageCount > 0 && bounded !== page) onPage(bounded)
  }
  return (
    <nav
      data-slot="pagination"
      aria-label={t('pagination.navigation')}
      className="flex shrink-0 flex-wrap items-center justify-between gap-2 py-1 text-sm text-muted-foreground"
    >
      <div className="flex flex-wrap items-center gap-2">
        {total !== undefined ? (
          <span className="tabular-nums">{t('common.total', { count: total })}</span>
        ) : null}
        {onPerPage && perPage !== undefined ? (
          <label className="flex items-center gap-2">
            <span>{t('pagination.perPage')}</span>
            <Select
              value={String(perPage)}
              disabled={disabled}
              onValueChange={(value) => {
                const size = Number(value)
                if (pageSizes.includes(size) && size !== perPage) onPerPage(size)
              }}
            >
              <SelectTrigger size="sm" aria-label={t('pagination.perPage')} className="w-20">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {pageSizes.map((size) => (
                  <SelectItem key={size} value={String(size)}>
                    {size}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </label>
        ) : null}
      </div>
      <ul className="flex flex-wrap items-center gap-1">
        <li>
          <Button
            variant="outline"
            size="icon-sm"
            aria-label={t('common.previous')}
            disabled={disabled || page <= 0 || pageCount === 0}
            onClick={() => navigate(page - 1)}
          >
            <ChevronLeft className="size-4" aria-hidden />
          </Button>
        </li>
        {pageButtons(page, pageCount).map((item) => (
          <li key={item}>
            {typeof item === 'number' ? (
              <Button
                variant={page === item ? 'default' : 'outline'}
                size="sm"
                className="min-w-8 px-2 tabular-nums"
                aria-label={t('pagination.pageNumber', { page: item + 1 })}
                aria-current={page === item ? 'page' : undefined}
                disabled={disabled}
                onClick={() => navigate(item)}
              >
                {item + 1}
              </Button>
            ) : (
              <span
                className="flex size-8 items-center justify-center"
                aria-label={t('pagination.morePages')}
              >
                <Ellipsis className="size-4" aria-hidden />
              </span>
            )}
          </li>
        ))}
        {pageCount === 0 ? <li className="px-2">{t('pagination.noPages')}</li> : null}
        <li>
          <Button
            variant="outline"
            size="icon-sm"
            aria-label={t('common.next')}
            disabled={disabled || page >= lastPage || pageCount === 0}
            onClick={() => navigate(page + 1)}
          >
            <ChevronRight className="size-4" aria-hidden />
          </Button>
        </li>
      </ul>
    </nav>
  )
}
