import { unwrap } from '@/api/client'
import {
  userMailFolders,
  userMailCreateFolder,
  userMailRenameFolder,
  userMailDeleteFolder,
  userMailMessages,
  userMailMessage,
  userMailChangeMessage,
  userMailThread,
  userMailIdentities,
  userMailReply,
  userMailForward,
  userMailDraft,
  userMailSaveDraft,
  userMailUpload,
  userMailSend,
  userMailOperation,
} from '@/api/user-generated/sdk.gen'
import type {
  FolderWrite,
  MessageChange,
  DraftWrite,
  SendRequest,
  UploadRequest,
  UserMailMessagesData,
} from '@/api/user-generated/types.gen'

export type {
  Compose,
  ComposeAddress,
  Folder,
  FolderWrite,
  MessageChange,
  PersonalMessage,
} from '@/api/user-generated/types.gen'

export const listFolders = async () => unwrap(await userMailFolders())
export const createFolder = async (body: FolderWrite) =>
  unwrap(await userMailCreateFolder({ body }))
export const renameFolder = async (id: string, body: FolderWrite) =>
  unwrap(await userMailRenameFolder({ path: { id }, body }))
export const deleteFolder = async (id: string) =>
  unwrap(await userMailDeleteFolder({ path: { id } }))
export const listMessages = async (query: UserMailMessagesData['query']) =>
  unwrap(await userMailMessages({ query }))
export const getMessage = async (id: string, remote = false) =>
  unwrap(await userMailMessage({ path: { id }, query: { remote } }))
export const changeMessage = async (id: string, body: MessageChange) =>
  unwrap(await userMailChangeMessage({ path: { id }, body }))
export const getThread = async (id: string) => unwrap(await userMailThread({ path: { id } }))
export const listIdentities = async () => unwrap(await userMailIdentities())
export const replyMessage = async (id: string, all = false) =>
  unwrap(await userMailReply({ path: { id }, query: { all } }))
export const forwardMessage = async (id: string) => unwrap(await userMailForward({ path: { id } }))
export const getDraft = async (id: string) => unwrap(await userMailDraft({ path: { id } }))
export const saveDraft = async (body: DraftWrite) => unwrap(await userMailSaveDraft({ body }))
export const uploadAttachment = async (body: UploadRequest) =>
  unwrap(await userMailUpload({ body }))
export const sendMessage = async (body: SendRequest) => unwrap(await userMailSend({ body }))
export const getOperation = async (id: string) => unwrap(await userMailOperation({ path: { id } }))

// Browser links need no mutation transport; both endpoints owner-resolve the message first.
export const rawUrl = (id: string) => `/api/v1/mail/messages/${encodeURIComponent(id)}/raw`
export const partUrl = (id: string, blob: string) =>
  `/api/v1/mail/messages/${encodeURIComponent(id)}/parts/${encodeURIComponent(blob)}`
