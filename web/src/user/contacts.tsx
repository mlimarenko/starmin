/**
 * Contacts page for the mail-user surface.
 *
 * Reads and writes the signed-in user's own Stalwart address books and JSContact
 * cards through `./contacts-api`. No contact data is cached in the panel: every
 * change reloads from the native account. Controls are keyboard reachable and
 * labelled; the table scrolls inside its own container on narrow viewports.
 */
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { useQuery, useQueryClient, type UseQueryResult } from '@tanstack/react-query'
import { Download, Pencil, Plus, Search, Settings2, Trash2, Upload, X } from 'lucide-react'
import { toast } from 'sonner'

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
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
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { Textarea } from '@/components/ui/textarea'
import { ErrorState, LoadingState } from '@/components/data-state'
import { useI18n } from '@/i18n/provider'
import { downloadFile } from '@/lib/file-download'
import { ContactsImportDialog } from './contacts-import'

import {
  autocompleteContacts,
  createAddressBook,
  createContact,
  deleteAddressBook,
  deleteContact,
  getContact,
  exportContact,
  listAddressBooks,
  listContacts,
  updateAddressBook,
  updateContact,
} from './contacts-api'
import type {
  AddressBookView,
  ContactDetail,
  ContactInput,
  ContactSummary,
  ContactSuggestion,
} from './contacts-api'

/**
 * The dialog keeps concrete email/phone rows. The generated `ContactInput` marks
 * those two collections optional (they may be omitted on the wire), so the form
 * derives a required view of exactly those fields instead of asserting them away.
 */
type ContactForm = Required<Pick<ContactInput, 'emails' | 'phones'>> &
  Omit<ContactInput, 'emails' | 'phones'>

/** Radix `Select` forbids an empty item value, so "all" needs a sentinel. */
const ALL_BOOKS = '__all__'
const SEARCH_DEBOUNCE_MS = 250
const SUGGEST_DEBOUNCE_MS = 200

function emptyInput(name = ''): ContactForm {
  return {
    full_name: name,
    given_name: null,
    surname: null,
    organization: null,
    emails: [],
    phones: [],
    notes: null,
    uid: null,
    address_book_ids: [],
  }
}

function toInput(contact: ContactDetail): ContactForm {
  return {
    full_name: contact.full_name,
    given_name: contact.given_name,
    surname: contact.surname,
    organization: contact.organization,
    emails: contact.emails,
    phones: contact.phones,
    notes: contact.notes,
    uid: contact.uid,
    address_book_ids: contact.address_book_ids,
  }
}

function contactRows(contact: ContactDetail): ContactForm {
  return {
    ...toInput(contact),
    emails: contact.emails.length > 0 ? [...contact.emails] : [''],
    phones: contact.phones.length > 0 ? [...contact.phones] : [''],
  }
}

function initialRows(input: ContactForm): ContactForm {
  return {
    ...input,
    emails: input.emails.length > 0 ? [...input.emails] : [''],
    phones: input.phones.length > 0 ? [...input.phones] : [''],
  }
}

/** Debounce a value so typing does not fire a request per keystroke. */
function useDebounced<T>(value: T, delay: number): T {
  const [debounced, setDebounced] = useState(value)
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(value), delay)
    return () => clearTimeout(timer)
  }, [value, delay])
  return debounced
}

interface IconButtonProps {
  label: string
  onClick: () => void
  disabled?: boolean
  busy?: boolean
  children: ReactNode
}

/**
 * An icon-only row action. The lucide glyph stays hidden from assistive tech and
 * the translated label is the accessible name, so every action is announced.
 */
function IconButton({ label, onClick, disabled, busy, children }: IconButtonProps) {
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon-sm"
      aria-label={label}
      title={label}
      aria-busy={busy}
      disabled={disabled}
      onClick={onClick}
    >
      {children}
    </Button>
  )
}

interface DeleteConfirmProps {
  open: boolean
  title: string
  description: string
  confirmLabel: string
  pending: boolean
  /** Failure feedback for this deletion, shown inside the dialog that owns the operation. */
  error?: string | null
  onConfirm: () => void
  onClose: () => void
}

function DeleteConfirm({
  open,
  title,
  description,
  confirmLabel,
  pending,
  error,
  onConfirm,
  onClose,
}: DeleteConfirmProps) {
  const { t } = useI18n()
  return (
    <AlertDialog open={open} onOpenChange={(next) => !next && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{title}</AlertDialogTitle>
          <AlertDialogDescription>{description}</AlertDialogDescription>
        </AlertDialogHeader>
        {error ? (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        ) : null}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={pending}>{t('common.cancel')}</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            disabled={pending}
            onClick={(event) => {
              event.preventDefault()
              onConfirm()
            }}
          >
            {pending ? t('common.saving') : confirmLabel}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

interface ContactDialogProps {
  contact: ContactDetail | null
  booksQuery: UseQueryResult<AddressBookView[]>
  defaultBook: string
  onClose: () => void
  onSaved: () => void
}

function ContactDialog({ contact, booksQuery, defaultBook, onClose, onSaved }: ContactDialogProps) {
  const { t, formatError } = useI18n()
  const [input, setInput] = useState<ContactForm>(() =>
    contact
      ? contactRows(contact)
      : initialRows({ ...emptyInput(), address_book_ids: defaultBook ? [defaultBook] : [] }),
  )
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const nameId = 'contact-full-name'
  const organizationId = 'contact-organization'

  function set<K extends keyof ContactForm>(key: K, value: ContactForm[K]) {
    setInput((current) => ({ ...current, [key]: value }) as ContactForm)
  }

  function setRow(key: 'emails' | 'phones', index: number, value: string) {
    setInput(
      (current) =>
        ({
          ...current,
          [key]: current[key].map((item, itemIndex) => (itemIndex === index ? value : item)),
        }) as ContactForm,
    )
  }

  function addRow(key: 'emails' | 'phones') {
    setInput((current) => ({ ...current, [key]: [...current[key], ''] }) as ContactForm)
  }

  function removeRow(key: 'emails' | 'phones', index: number) {
    setInput(
      (current) =>
        ({
          ...current,
          [key]: current[key].filter((_, itemIndex) => itemIndex !== index),
        }) as ContactForm,
    )
  }

  function toggleBook(id: string, checked: boolean) {
    setInput(
      (current) =>
        ({
          ...current,
          address_book_ids: checked
            ? [...current.address_book_ids, id]
            : current.address_book_ids.filter((item) => item !== id),
        }) as ContactForm,
    )
  }

  async function submit() {
    if (saving || !booksQuery.isSuccess) return
    setError(null)
    const body: ContactInput = {
      ...input,
      full_name: input.full_name.trim(),
      given_name: input.given_name?.trim() || null,
      surname: input.surname?.trim() || null,
      organization: input.organization?.trim() || null,
      emails: input.emails.map((email) => email.trim()).filter(Boolean),
      phones: input.phones.map((phone) => phone.trim()).filter(Boolean),
      notes: input.notes?.trim() || null,
      address_book_ids: [...new Set(input.address_book_ids)],
    }
    setSaving(true)
    try {
      if (contact) {
        await updateContact(contact.id, body)
      } else {
        await createContact(body)
      }
      toast.success(t('contacts.saved'))
      onSaved()
    } catch (caught) {
      setError(formatError(caught))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog open onOpenChange={(next) => !next && !saving && onClose()}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{contact ? t('contacts.editTitle') : t('contacts.createTitle')}</DialogTitle>
          <DialogDescription>{t('contacts.formHint')}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            void submit()
          }}
        >
          <div className="flex flex-col gap-1.5">
            <Label htmlFor={nameId}>{t('contacts.fullName')}</Label>
            <Input
              id={nameId}
              disabled={saving}
              value={input.full_name}
              onChange={(event) => set('full_name', event.target.value)}
              autoComplete="name"
              required
            />
          </div>
          <div className="grid gap-4 sm:grid-cols-2">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="contact-given-name">{t('contacts.givenName')}</Label>
              <Input
                id="contact-given-name"
                disabled={saving}
                value={input.given_name ?? ''}
                onChange={(event) => set('given_name', event.target.value)}
                autoComplete="given-name"
              />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="contact-surname">{t('contacts.surname')}</Label>
              <Input
                id="contact-surname"
                disabled={saving}
                value={input.surname ?? ''}
                onChange={(event) => set('surname', event.target.value)}
                autoComplete="family-name"
              />
            </div>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor={organizationId}>{t('contacts.organization')}</Label>
            <Input
              id={organizationId}
              disabled={saving}
              value={input.organization ?? ''}
              onChange={(event) => set('organization', event.target.value)}
              autoComplete="organization"
            />
          </div>

          <fieldset className="flex flex-col gap-2">
            <legend className="text-sm font-medium">{t('contacts.email')}</legend>
            {input.emails.map((email, index) => (
              <div className="flex gap-2" key={`email-${index}`}>
                <Input
                  type="email"
                  disabled={saving}
                  inputMode="email"
                  value={email}
                  aria-label={t('contacts.emailNumber', { number: index + 1 })}
                  onChange={(event) => setRow('emails', index, event.target.value)}
                  autoComplete="email"
                />
                <Button
                  type="button"
                  variant="outline"
                  size="icon"
                  aria-label={t('contacts.removeEmail')}
                  disabled={saving}
                  onClick={() => removeRow('emails', index)}
                >
                  <X aria-hidden />
                </Button>
              </div>
            ))}
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="self-start"
              onClick={() => addRow('emails')}
              disabled={saving}
            >
              <Plus aria-hidden /> {t('contacts.addEmail')}
            </Button>
          </fieldset>

          <fieldset className="flex flex-col gap-2">
            <legend className="text-sm font-medium">{t('contacts.phones')}</legend>
            {input.phones.map((phone, index) => (
              <div className="flex gap-2" key={`phone-${index}`}>
                <Input
                  type="tel"
                  disabled={saving}
                  inputMode="tel"
                  value={phone}
                  aria-label={t('contacts.phoneNumber', { number: index + 1 })}
                  onChange={(event) => setRow('phones', index, event.target.value)}
                  autoComplete="tel"
                />
                <Button
                  type="button"
                  variant="outline"
                  size="icon"
                  aria-label={t('contacts.removePhone')}
                  disabled={saving}
                  onClick={() => removeRow('phones', index)}
                >
                  <X aria-hidden />
                </Button>
              </div>
            ))}
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="self-start"
              onClick={() => addRow('phones')}
              disabled={saving}
            >
              <Plus aria-hidden /> {t('contacts.addPhone')}
            </Button>
          </fieldset>

          <div className="flex flex-col gap-1.5">
            <Label htmlFor="contact-notes">{t('contacts.notes')}</Label>
            <Textarea
              id="contact-notes"
              disabled={saving}
              rows={3}
              value={input.notes ?? ''}
              onChange={(event) => set('notes', event.target.value)}
            />
          </div>

          <fieldset className="flex flex-col gap-2">
            <legend className="text-sm font-medium">{t('contacts.addressBooks')}</legend>
            {booksQuery.isPending ? (
              <LoadingState rows={2} />
            ) : booksQuery.isError ? (
              <ErrorState error={booksQuery.error} onRetry={() => void booksQuery.refetch()} />
            ) : booksQuery.data.length === 0 ? (
              <p className="text-sm text-muted-foreground">{t('contacts.noBooks')}</p>
            ) : (
              booksQuery.data.map((book) => (
                <label key={book.id} className="flex items-center gap-2 text-sm">
                  <Checkbox
                    disabled={saving}
                    checked={input.address_book_ids.includes(book.id)}
                    onCheckedChange={(checked) => toggleBook(book.id, checked === true)}
                    aria-label={book.name}
                  />
                  <span>
                    {book.name}
                    {book.is_default ? ` (${t('contacts.default')})` : ''}
                  </span>
                </label>
              ))
            )}
          </fieldset>

          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          ) : null}

          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose} disabled={saving}>
              {t('common.cancel')}
            </Button>
            <Button
              type="submit"
              disabled={
                saving ||
                !booksQuery.isSuccess ||
                !input.full_name.trim() ||
                input.address_book_ids.length === 0
              }
            >
              {saving ? t('common.saving') : t('common.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

interface AddressBookManagerProps {
  books: AddressBookView[]
  onChanged: () => void
  onClose: () => void
}

function AddressBookManager({ books, onChanged, onClose }: AddressBookManagerProps) {
  const { t, formatError } = useI18n()
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const [renaming, setRenaming] = useState<string | null>(null)
  const [renameValue, setRenameValue] = useState('')
  const [renamePending, setRenamePending] = useState(false)
  // Rename feedback belongs to the row being renamed, not to the create form below it.
  const [renameError, setRenameError] = useState<{ id: string; message: string } | null>(null)
  // Guards a synchronous Enter + click pair before React re-renders the pending row.
  const renameGuard = useRef(false)
  const [deleting, setDeleting] = useState<AddressBookView | null>(null)
  const [pending, setPending] = useState(false)
  // Deletion feedback has its own owner so it cannot leak into the create form behind the dialog.
  const [deleteError, setDeleteError] = useState<string | null>(null)
  const busy = renamePending || saving || pending

  async function create() {
    setError(null)
    setSaving(true)
    try {
      await createAddressBook({ name: name.trim(), description: description.trim() || null })
      setName('')
      setDescription('')
      toast.success(t('contacts.books.saved'))
      onChanged()
    } catch (caught) {
      setError(formatError(caught))
    } finally {
      setSaving(false)
    }
  }

  async function rename(book: AddressBookView) {
    if (renameGuard.current || !renameValue.trim()) return
    renameGuard.current = true
    setRenamePending(true)
    setRenameError(null)
    try {
      await updateAddressBook(book.id, {
        name: renameValue.trim(),
        description: book.description,
        sort_order: book.sort_order,
        is_subscribed: book.is_subscribed,
      })
      setRenaming(null)
      setRenameValue('')
      toast.success(t('contacts.books.saved'))
      onChanged()
    } catch (caught) {
      // Keep the row open so the failed rename can be corrected or retried.
      setRenameError({ id: book.id, message: formatError(caught) })
    } finally {
      renameGuard.current = false
      setRenamePending(false)
    }
  }

  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t('contacts.books.title')}</DialogTitle>
          <DialogDescription>{t('contacts.books.description')}</DialogDescription>
        </DialogHeader>

        <ul className="flex flex-col gap-2">
          {books.map((book) => (
            <li
              key={book.id}
              className="flex flex-col gap-2 rounded-md border p-3 sm:flex-row sm:items-center sm:justify-between"
            >
              {renaming === book.id ? (
                <form
                  className="flex flex-1 flex-col gap-2"
                  onSubmit={(event) => {
                    event.preventDefault()
                    void rename(book)
                  }}
                >
                  <div className="flex flex-1 gap-2">
                    <Input
                      value={renameValue}
                      aria-label={t('contacts.books.name')}
                      disabled={renamePending}
                      onChange={(event) => setRenameValue(event.target.value)}
                    />
                    <Button type="submit" size="sm" disabled={busy || !renameValue.trim()}>
                      {renamePending ? t('common.saving') : t('common.save')}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={renamePending}
                      onClick={() => {
                        setRenaming(null)
                        setRenameValue('')
                        setRenameError(null)
                      }}
                    >
                      {t('common.cancel')}
                    </Button>
                  </div>
                  {renameError?.id === book.id ? (
                    <p role="alert" className="text-sm text-destructive">
                      {renameError.message}
                    </p>
                  ) : null}
                </form>
              ) : (
                <>
                  <span className="flex items-center gap-2">
                    <span className="font-medium">{book.name}</span>
                    {book.is_default ? <Badge>{t('contacts.default')}</Badge> : null}
                  </span>
                  <span className="flex gap-1">
                    <IconButton
                      label={t('contacts.books.renameLabel', { name: book.name })}
                      disabled={busy}
                      onClick={() => {
                        setRenameError(null)
                        setRenaming(book.id)
                        setRenameValue(book.name)
                      }}
                    >
                      <Pencil aria-hidden />
                    </IconButton>
                    <IconButton
                      label={t('contacts.books.deleteLabel', { name: book.name })}
                      disabled={busy}
                      onClick={() => {
                        setDeleteError(null)
                        setDeleting(book)
                      }}
                    >
                      <Trash2 aria-hidden />
                    </IconButton>
                  </span>
                </>
              )}
            </li>
          ))}
        </ul>

        <form
          className="flex flex-col gap-2 rounded-md border p-3"
          onSubmit={(event) => {
            event.preventDefault()
            void create()
          }}
        >
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="new-book-name">{t('contacts.books.name')}</Label>
            <Input
              id="new-book-name"
              value={name}
              onChange={(event) => setName(event.target.value)}
              required
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="new-book-description">
              {t('contacts.books.descriptionLabel')}{' '}
              <span className="text-muted-foreground">({t('common.optional')})</span>
            </Label>
            <Input
              id="new-book-description"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </div>
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          ) : null}
          <Button type="submit" className="self-start" disabled={busy || !name.trim()}>
            {saving ? t('common.saving') : t('contacts.books.add')}
          </Button>
        </form>

        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            disabled={renamePending || saving || pending}
            onClick={onClose}
          >
            {t('common.close')}
          </Button>
        </DialogFooter>

        <DeleteConfirm
          open={deleting !== null}
          title={t('contacts.books.deleteTitle')}
          description={t('contacts.books.deleteBody', { name: deleting?.name ?? '' })}
          confirmLabel={t('common.delete')}
          pending={pending}
          error={deleteError}
          onClose={() => {
            setDeleting(null)
            setDeleteError(null)
          }}
          onConfirm={() => {
            const book = deleting
            if (!book) return
            setPending(true)
            setDeleteError(null)
            deleteAddressBook(book.id)
              .then(() => {
                toast.success(t('contacts.books.deleted'))
                setDeleting(null)
                setDeleteError(null)
                onChanged()
              })
              .catch((caught: unknown) => setDeleteError(formatError(caught)))
              .finally(() => setPending(false))
          }}
        />
      </DialogContent>
    </Dialog>
  )
}

export function ContactsPage() {
  const { t, formatError } = useI18n()

  const client = useQueryClient()

  const [filterBook, setFilterBook] = useState(ALL_BOOKS)
  const [search, setSearch] = useState('')
  const [positions, setPositions] = useState([0])
  const position = positions[positions.length - 1]
  const debouncedSearch = useDebounced(search, SEARCH_DEBOUNCE_MS)
  const debouncedSuggestion = useDebounced(search, SUGGEST_DEBOUNCE_MS)
  const [suggestionsOpen, setSuggestionsOpen] = useState(false)
  const [activeSuggestion, setActiveSuggestion] = useState(-1)
  const [dialog, setDialog] = useState<ContactDetail | 'new' | null>(null)
  const [deletingContact, setDeletingContact] = useState<ContactSummary | null>(null)
  const [managingBooks, setManagingBooks] = useState(false)
  const [pendingDelete, setPendingDelete] = useState(false)
  const [importing, setImporting] = useState(false)
  const [exporting, setExporting] = useState<string | null>(null)
  const exportController = useRef<AbortController | null>(null)
  useEffect(() => () => exportController.current?.abort(), [])

  // Personal data lives only in queries keyed under `['mail-user', …]`, so logout
  // can erase every cached contact without residue from a previous session.
  const booksQuery = useQuery({
    queryKey: ['mail-user', 'contacts', 'address-books'],
    queryFn: listAddressBooks,
  })
  const books = useMemo(() => booksQuery.data ?? [], [booksQuery.data])
  const listQuery = useQuery({
    queryKey: ['mail-user', 'contacts', 'list', debouncedSearch.trim(), filterBook, position],
    queryFn: () =>
      listContacts({
        q: debouncedSearch.trim() || undefined,
        address_book: filterBook === ALL_BOOKS ? undefined : filterBook,
        position,
      }),
  })
  const page = listQuery.data ?? null
  const suggestionQuery = useQuery({
    queryKey: ['mail-user', 'contacts', 'autocomplete', debouncedSuggestion.trim()],
    queryFn: () => autocompleteContacts(debouncedSuggestion.trim()),
    enabled: suggestionsOpen && debouncedSuggestion.trim().length > 0,
  })
  const suggestions = debouncedSuggestion.trim() ? (suggestionQuery.data ?? []) : []
  const showSuggestions = suggestionsOpen && suggestions.length > 0

  const defaultBook = useMemo(() => {
    if (filterBook !== ALL_BOOKS) return filterBook
    return (books.find((book) => book.is_default) ?? books[0])?.id ?? ''
  }, [books, filterBook])

  // A page-level failure owns the list or the book selector; an optional autocomplete
  // failure stays inside the search picker so it can never blank the contact list.
  const queryError = listQuery.error ?? booksQuery.error
  const suggestionError =
    suggestionQuery.isError && debouncedSuggestion.trim().length > 0 ? suggestionQuery.error : null
  const loading = listQuery.isPending

  function refresh() {
    setPositions([0])
    void client.invalidateQueries({ queryKey: ['mail-user', 'contacts'] })
  }

  function chooseSuggestion(suggestion: ContactSuggestion) {
    setPositions([0])
    setSearch(suggestion.full_name)
    closeSuggestions()
  }

  function closeSuggestions() {
    setSuggestionsOpen(false)
    setActiveSuggestion(-1)
  }

  function retrySuggestions() {
    void suggestionQuery.refetch({ cancelRefetch: false })
  }

  function onSearchKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Escape') {
      closeSuggestions()
      return
    }
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      setSuggestionsOpen(true)
    }
    if (suggestions.length === 0) return
    if (event.key === 'ArrowDown') {
      setActiveSuggestion((current) => (current + 1) % suggestions.length)
    } else if (event.key === 'ArrowUp') {
      setActiveSuggestion((current) => (current <= 0 ? suggestions.length - 1 : current - 1))
    } else if (event.key === 'Enter' && showSuggestions && suggestions[activeSuggestion]) {
      event.preventDefault()
      chooseSuggestion(suggestions[activeSuggestion])
    }
  }

  async function runExport(id: string) {
    if (exportController.current) return
    const controller = new AbortController()
    exportController.current = controller
    setExporting(id)
    try {
      const blob = await exportContact(id, controller.signal)
      if (!controller.signal.aborted) downloadFile(blob, 'contact.vcf')
    } catch (caught) {
      if (!controller.signal.aborted) toast.error(formatError(caught))
    } finally {
      exportController.current = null
      if (!controller.signal.aborted) setExporting(null)
    }
  }

  const items = page?.items ?? []
  // Stalwart reports position zero for an empty out-of-range query after deletion.
  if (position > 0 && !listQuery.isFetching && page?.position === 0 && items.length === 0) {
    setPositions([0])
  }
  const pagingPending = listQuery.isFetching || search.trim() !== debouncedSearch.trim()

  return (
    <section className="flex flex-col gap-4 p-4 sm:p-6" aria-labelledby="contacts-title">
      <header className="flex flex-col gap-1">
        <h1 id="contacts-title" className="text-xl font-semibold">
          {t('contacts.title')}
        </h1>
        <p className="text-sm text-muted-foreground">{t('contacts.description')}</p>
      </header>

      <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center">
        <div className="relative flex-1 sm:min-w-64">
          <Label htmlFor="contacts-search" className="sr-only">
            {t('contacts.searchLabel')}
          </Label>
          <Search
            className="pointer-events-none absolute top-2.5 left-2.5 size-4 text-muted-foreground"
            aria-hidden
          />
          <Input
            id="contacts-search"
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={showSuggestions}
            aria-controls={showSuggestions ? 'contacts-suggestions' : undefined}
            aria-activedescendant={
              showSuggestions && suggestions[activeSuggestion]
                ? `contact-suggestion-${activeSuggestion}`
                : undefined
            }
            className="pl-8"
            placeholder={t('contacts.searchPlaceholder')}
            value={search}
            onChange={(event) => {
              setPositions([0])
              setSearch(event.target.value)
              setSuggestionsOpen(true)
              setActiveSuggestion(-1)
            }}
            onFocus={() => setSuggestionsOpen(true)}
            onBlur={closeSuggestions}
            onKeyDown={onSearchKeyDown}
          />
          {showSuggestions ? (
            <ul
              id="contacts-suggestions"
              role="listbox"
              aria-label={t('contacts.searchLabel')}
              className="absolute z-20 mt-1 max-h-64 w-full overflow-y-auto rounded-md border bg-popover shadow-md"
            >
              {suggestions.map((suggestion, index) => (
                <li key={suggestion.id} role="none">
                  <button
                    type="button"
                    id={`contact-suggestion-${index}`}
                    role="option"
                    tabIndex={-1}
                    aria-selected={index === activeSuggestion}
                    className={`w-full cursor-pointer px-3 py-2 text-left text-sm ${
                      index === activeSuggestion ? 'bg-accent text-accent-foreground' : ''
                    }`}
                    onPointerDown={(event) => event.preventDefault()}
                    onClick={() => chooseSuggestion(suggestion)}
                  >
                    <span className="font-medium">{suggestion.full_name}</span>
                    {suggestion.email ? (
                      <span className="ml-2 text-muted-foreground">{suggestion.email}</span>
                    ) : null}
                  </button>
                </li>
              ))}
            </ul>
          ) : null}
          {suggestionError ? (
            <div
              role="alert"
              className="absolute top-full left-0 z-20 mt-1 flex w-full items-center justify-between gap-2 rounded-md border bg-popover px-3 py-2 text-sm text-destructive shadow-md"
            >
              <span>{formatError(suggestionError)}</span>
              <Button type="button" variant="outline" size="sm" onClick={retrySuggestions}>
                {t('common.retry')}
              </Button>
            </div>
          ) : null}
        </div>

        <Select
          value={filterBook}
          onValueChange={(book) => {
            setPositions([0])
            setFilterBook(book)
          }}
        >
          <SelectTrigger className="w-full min-w-0 sm:w-56" aria-label={t('contacts.addressBooks')}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={ALL_BOOKS}>{t('contacts.allAddressBooks')}</SelectItem>
            {books.map((book) => (
              <SelectItem key={book.id} value={book.id}>
                {book.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>

        <div className="flex flex-wrap gap-2">
          <Button type="button" onClick={() => setDialog('new')}>
            <Plus aria-hidden /> {t('contacts.new')}
          </Button>
          <Button
            type="button"
            variant="outline"
            disabled={booksQuery.isPending || booksQuery.isError || books.length === 0}
            onClick={() => setImporting(true)}
          >
            <Upload aria-hidden /> {t('contacts.import')}
          </Button>
          <Button type="button" variant="outline" onClick={() => setManagingBooks(true)}>
            <Settings2 aria-hidden /> {t('contacts.manageBooks')}
          </Button>
        </div>
      </div>

      {queryError ? (
        <ErrorState
          error={queryError}
          onRetry={() => {
            for (const query of [listQuery, booksQuery])
              if (query.isError) void query.refetch({ cancelRefetch: false })
          }}
        />
      ) : null}

      {loading ? (
        <p className="text-sm text-muted-foreground">{t('common.loading')}</p>
      ) : listQuery.isSuccess && items.length === 0 ? (
        <p className="rounded-md border border-dashed p-6 text-center text-sm text-muted-foreground">
          {search.trim() ? t('contacts.emptySearch') : t('contacts.empty')}
        </p>
      ) : items.length > 0 ? (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead scope="col">{t('contacts.name')}</TableHead>
              <TableHead scope="col">{t('contacts.organization')}</TableHead>
              <TableHead scope="col">{t('contacts.email')}</TableHead>
              <TableHead scope="col" className="text-right">
                {t('contacts.actions')}
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {items.map((contact) => (
              <TableRow key={contact.id}>
                <TableCell className="font-medium">{contact.full_name}</TableCell>
                <TableCell>{contact.organization ?? ''}</TableCell>
                <TableCell>{contact.primary_email ?? ''}</TableCell>
                <TableCell className="text-right">
                  <div className="flex justify-end gap-1">
                    <IconButton
                      label={t('contacts.exportLabel', { name: contact.full_name })}
                      busy={exporting === contact.id}
                      disabled={exporting !== null}
                      onClick={() => void runExport(contact.id)}
                    >
                      <Download aria-hidden />
                    </IconButton>
                    <IconButton
                      label={t('contacts.editLabel', { name: contact.full_name })}
                      onClick={() => {
                        getContact(contact.id)
                          .then((detail) => setDialog(detail))
                          .catch((caught: unknown) => toast.error(formatError(caught)))
                      }}
                    >
                      <Pencil aria-hidden />
                    </IconButton>
                    <IconButton
                      label={t('contacts.deleteLabel', { name: contact.full_name })}
                      onClick={() => setDeletingContact(contact)}
                    >
                      <Trash2 aria-hidden />
                    </IconButton>
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      ) : null}

      {listQuery.isSuccess && page ? (
        <p className="text-xs text-muted-foreground">
          {t('contacts.total', { count: page.total })}
        </p>
      ) : null}
      <nav aria-label={t('pagination.navigation')} className="flex items-center gap-2">
        <Button
          variant="outline"
          disabled={pagingPending || positions.length === 1}
          onClick={() => setPositions((current) => current.slice(0, -1))}
        >
          {t('common.previous')}
        </Button>
        <Button
          variant="outline"
          disabled={pagingPending || page?.next_position == null}
          onClick={() => {
            const next = page?.next_position
            if (next != null) setPositions((current) => [...current, next])
          }}
        >
          {t('common.next')}
        </Button>
      </nav>

      {dialog !== null ? (
        <ContactDialog
          contact={dialog === 'new' ? null : dialog}
          booksQuery={booksQuery}
          defaultBook={defaultBook}
          onClose={() => setDialog(null)}
          onSaved={() => {
            setDialog(null)
            refresh()
          }}
        />
      ) : null}

      {importing ? (
        <ContactsImportDialog
          books={books}
          defaultBook={defaultBook}
          onClose={() => setImporting(false)}
          onChanged={refresh}
        />
      ) : null}

      {managingBooks ? (
        <AddressBookManager
          books={books}
          onChanged={() => refresh()}
          onClose={() => setManagingBooks(false)}
        />
      ) : null}

      <DeleteConfirm
        open={deletingContact !== null}
        title={t('contacts.deleteTitle')}
        description={t('contacts.deleteBody', { name: deletingContact?.full_name ?? '' })}
        confirmLabel={t('common.delete')}
        pending={pendingDelete}
        onClose={() => setDeletingContact(null)}
        onConfirm={() => {
          const contact = deletingContact
          if (!contact) return
          setPendingDelete(true)
          deleteContact(contact.id)
            .then(() => {
              toast.success(t('contacts.deleted'))
              setDeletingContact(null)
              refresh()
            })
            .catch((caught: unknown) => toast.error(formatError(caught)))
            .finally(() => setPendingDelete(false))
        }}
      />
    </section>
  )
}
