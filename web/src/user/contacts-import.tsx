import { useRef, useState } from 'react'

import { Button } from '@/components/ui/button'
import { ApiError } from '@/api/client'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'

import { importContacts, type AddressBookView, type ContactImportResult } from './contacts-api'

export function ContactsImportDialog({
  books,
  defaultBook,
  onClose,
  onChanged,
}: {
  books: AddressBookView[]
  defaultBook: string
  onClose: () => void
  onChanged: () => void
}) {
  const { t, formatError } = useI18n()
  const [bookId, setBookId] = useState(defaultBook)
  const [file, setFile] = useState<File | null>(null)
  const [pending, setPending] = useState(false)
  const [attempted, setAttempted] = useState(false)
  const [result, setResult] = useState<ContactImportResult | null>(null)
  const [error, setError] = useState<string | null>(null)
  const submitting = useRef(false)
  const validBook = books.some((book) => book.id === bookId)

  function close() {
    if (!submitting.current) onClose()
  }

  async function submit() {
    if (submitting.current || attempted || !file || !validBook) return
    if (file.size > 1024 * 1024) {
      setError(formatError({ code: 'contact.import_too_large' }))
      return
    }
    submitting.current = true
    setPending(true)
    setError(null)
    try {
      const bytes = await file.arrayBuffer()
      let content: string
      try {
        content = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
      } catch {
        throw new ApiError(400, 'contact.import_invalid', 'The vCard file must contain valid UTF-8')
      }
      setAttempted(true)
      setResult(await importContacts(content, bookId))
      onChanged()
    } catch (caught) {
      setError(formatError(caught))
      // A failed response does not establish whether a native mutation completed.
      onChanged()
    } finally {
      submitting.current = false
      setPending(false)
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent showCloseButton={false} className="max-h-[calc(100dvh-2rem)] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{t('contacts.import')}</DialogTitle>
          <DialogDescription>{t('contacts.importHint')}</DialogDescription>
        </DialogHeader>
        <div className="grid min-w-0 gap-2">
          <Label htmlFor="contacts-import-book">{t('contacts.importDestination')}</Label>
          <Select value={bookId} onValueChange={setBookId} disabled={pending || attempted}>
            <SelectTrigger
              id="contacts-import-book"
              className="w-full min-w-0"
              aria-label={t('contacts.importDestination')}
            >
              <SelectValue
                className="min-w-0 truncate"
                placeholder={t('contacts.importNeedsBook')}
              />
            </SelectTrigger>
            <SelectContent>
              {books.map((book) => (
                <SelectItem key={book.id} value={book.id}>
                  {book.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Label htmlFor="contacts-import-file">{t('contacts.importFile')}</Label>
          <Input
            id="contacts-import-file"
            type="file"
            accept=".vcf,text/vcard,text/x-vcard"
            disabled={pending || attempted}
            onChange={(event) => {
              setFile(event.target.files?.[0] ?? null)
              setError(null)
            }}
          />
          {!validBook ? (
            <p className="text-sm text-muted-foreground">{t('contacts.importNeedsBook')}</p>
          ) : null}
        </div>
        {error ? (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        ) : null}
        {result ? (
          <div role="status" className="grid gap-2 text-sm">
            <p>
              {t('contacts.importResult', {
                created: result.created.length,
                failed: result.failed.length,
              })}
            </p>
            {result.failed.length > 0 ? (
              <ul className="grid gap-1">
                {result.failed.map((failure) => (
                  <li key={failure.index}>
                    {t('contacts.importFailure', { number: failure.index + 1 })}:{' '}
                    {formatError(failure)}
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : null}
        {attempted ? (
          <p className="text-sm text-muted-foreground">{t('contacts.importNoReplay')}</p>
        ) : null}
        <DialogFooter>
          <Button type="button" variant="outline" disabled={pending} onClick={close}>
            {t('common.close')}
          </Button>
          <Button
            type="button"
            disabled={pending || attempted || !file || !validBook}
            onClick={() => void submit()}
          >
            {pending ? t('common.saving') : t('contacts.import')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
