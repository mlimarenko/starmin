import { useEffect, useRef } from 'react'
import { useRouter } from '@tanstack/react-router'

import { Search, X } from 'lucide-react'

import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { useI18n } from '@/i18n/provider'

interface SearchInputProps {
  value: string
  onChange: (value: string) => void
  placeholder?: string
  delay?: number
  className?: string
}

/**
 * Search field that debounces typing before it reaches the query.
 * The input is uncontrolled so an external `value` change (back navigation,
 * clearing) is written straight to the DOM instead of mirrored through state.
 */
export function SearchInput({
  value,
  onChange,
  placeholder,
  delay = 300,
  className,
}: SearchInputProps) {
  const { t } = useI18n()
  const router = useRouter()
  const inputRef = useRef<HTMLInputElement>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const authoritativeValue = useRef(value)
  const draftGeneration = useRef(0)
  const intentGeneration = useRef(0)

  useEffect(() => {
    authoritativeValue.current = value
    const input = inputRef.current
    // A commit may belong to a search started before the user's latest typing.
    if (input && draftGeneration.current === intentGeneration.current && input.value !== value) {
      input.value = value
    }
  }, [value])

  useEffect(() => {
    // Async navigation leaves this input mounted; cancel before its timer can replace the destination.
    const unsubscribe = router.subscribe('onBeforeNavigate', () => {
      intentGeneration.current = draftGeneration.current
      if (timer.current) {
        clearTimeout(timer.current)
        // A cancelled draft must not remain visible as if it were the applied query.
        if (inputRef.current) inputRef.current.value = authoritativeValue.current
      }
      timer.current = null
    })
    return () => {
      unsubscribe()
      if (timer.current) clearTimeout(timer.current)
      timer.current = null
    }
  }, [router])

  function handleInput(next: string) {
    const generation = ++draftGeneration.current
    if (timer.current) clearTimeout(timer.current)
    timer.current = setTimeout(() => {
      timer.current = null
      intentGeneration.current = generation
      onChange(next)
    }, delay)
  }

  return (
    <div className={className}>
      <div className="relative">
        <Search
          className="pointer-events-none absolute top-1/2 left-2 size-4 -translate-y-1/2 text-muted-foreground"
          aria-hidden
        />
        <Input
          ref={inputRef}
          type="search"
          defaultValue={value}
          onChange={(event) => handleInput(event.target.value)}
          placeholder={placeholder}
          className="pr-9 pl-8 [&::-webkit-search-cancel-button]:appearance-none"
          aria-label={placeholder}
        />
        {value ? (
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            className="absolute top-1/2 right-1 -translate-y-1/2"
            onClick={() => {
              if (timer.current) clearTimeout(timer.current)
              timer.current = null
              intentGeneration.current = ++draftGeneration.current
              if (inputRef.current) inputRef.current.value = ''
              onChange('')
            }}
            aria-label={t('common.clear')}
          >
            <X className="size-3.5" aria-hidden />
          </Button>
        ) : null}
      </div>
    </div>
  )
}
