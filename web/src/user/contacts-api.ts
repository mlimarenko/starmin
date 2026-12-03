/**
 * Typed contacts operations for the mail-user surface, all through the generated
 * personal SDK (`@/api/user-generated`). Error unwrapping reuses the panel's
 * `unwrap`, which turns a failed response into an `ApiError` carrying the stable
 * backend `code` that the i18n catalogue translates. No DTO is copied by hand.
 */
import { ApiError, unwrap } from '@/api/client'
import {
  addressBookCreate as sdkAddressBookCreate,
  addressBookDelete as sdkAddressBookDelete,
  addressBookList as sdkAddressBookList,
  addressBookUpdate as sdkAddressBookUpdate,
  contactAutocomplete as sdkContactAutocomplete,
  contactCreate as sdkContactCreate,
  contactDelete as sdkContactDelete,
  contactGet as sdkContactGet,
  contactExport as sdkContactExport,
  contactImport as sdkContactImport,
  contactList as sdkContactList,
  contactUpdate as sdkContactUpdate,
} from '@/api/user-generated/sdk.gen'
import type {
  AddressBookInput,
  AddressBookView,
  ContactDetail,
  ContactImportResult,
  ContactInput,
  ContactPage,
  ContactSuggestion,
  ContactSummary,
  ContactListData,
} from '@/api/user-generated/types.gen'

export type {
  AddressBookView,
  ContactDetail,
  ContactInput,
  ContactSummary,
  ContactSuggestion,
  ContactImportResult,
}

type ContactListQuery = NonNullable<ContactListData['query']>

export async function listContacts(query: ContactListQuery = {}): Promise<ContactPage> {
  return unwrap(await sdkContactList({ query }))
}

export async function getContact(id: string): Promise<ContactDetail> {
  return unwrap(await sdkContactGet({ path: { id } }))
}

export async function createContact(body: ContactInput): Promise<ContactDetail> {
  return unwrap(await sdkContactCreate({ body }))
}

export async function updateContact(id: string, body: ContactInput): Promise<ContactDetail> {
  return unwrap(await sdkContactUpdate({ path: { id }, body }))
}

export async function deleteContact(id: string): Promise<void> {
  await unwrap(await sdkContactDelete({ path: { id } }))
}

export async function autocompleteContacts(q: string): Promise<ContactSuggestion[]> {
  return unwrap(await sdkContactAutocomplete({ query: { q } }))
}

export async function importContacts(
  content: string,
  addressBookId: string,
): Promise<ContactImportResult> {
  return unwrap(await sdkContactImport({ body: { content, address_book_id: addressBookId } }))
}

export async function exportContact(id: string, signal: AbortSignal): Promise<Blob> {
  const data: unknown = await unwrap(
    await sdkContactExport({ path: { id }, parseAs: 'blob', signal }),
  )
  if (!(data instanceof Blob)) throw new ApiError(0, 'internal', 'Missing vCard response')
  return data
}

export async function listAddressBooks(): Promise<AddressBookView[]> {
  return unwrap(await sdkAddressBookList())
}

export async function createAddressBook(body: AddressBookInput): Promise<AddressBookView> {
  return unwrap(await sdkAddressBookCreate({ body }))
}

export async function updateAddressBook(
  id: string,
  body: AddressBookInput,
): Promise<AddressBookView> {
  return unwrap(await sdkAddressBookUpdate({ path: { id }, body }))
}

export async function deleteAddressBook(id: string): Promise<void> {
  await unwrap(await sdkAddressBookDelete({ path: { id } }))
}
