import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, lstatSync, realpathSync } from 'node:fs'
import { isAbsolute, join } from 'node:path'
import { request } from 'node:https'
import { nativeContext, privateFile, validateNativeBearer, type NativeUser } from './native-context'

/** A fresh HOME isolates Chromium trust from every user's global NSS database. */
export function browserHome(): string {
  if (process.getuid!() === 0 || process.getgid!() === 0)
    throw new Error('Chromium trust setup requires a nonroot fixture UID/GID')
  process.umask(0o077)
  const context = nativeContext()
  const directory = process.env.STARMIN_NATIVE_BROWSER_HOME_DIR
  if (!directory || !isAbsolute(directory))
    throw new Error(
      'STARMIN_NATIVE_BROWSER_HOME_DIR must name a writable private fixture directory',
    )
  mkdirSync(directory, { recursive: true, mode: 0o700 })
  const info = lstatSync(directory)
  if (
    !info.isDirectory() ||
    info.uid !== process.getuid!() ||
    info.gid !== process.getgid!() ||
    (info.mode & 0o777) !== 0o700 ||
    realpathSync(directory) !== directory
  )
    throw new Error('Chromium HOME parent must be private and fixture-owned')
  const home = mkdtempSync(join(directory, 'browser-home-'))
  const store = join(home, '.pki', 'nssdb')
  mkdirSync(store, { recursive: true, mode: 0o700 })
  try {
    execFileSync('certutil', ['-N', '--empty-password', '-d', `sql:${store}`], { stdio: 'pipe' })
    execFileSync(
      'certutil',
      ['-A', '-d', `sql:${store}`, '-n', 'isolated-native-ca', '-t', 'C,,', '-i', context.caFile],
      { stdio: 'pipe' },
    )
  } catch {
    throw new Error('Private browser CA import requires libnss3-tools (certutil)')
  }
  return home
}

/** Never expose native response bodies or bearer headers through request diagnostics. */
async function nativeJson(
  url: URL,
  token: string,
  ca: Buffer,
  payload?: string,
): Promise<Record<string, unknown>> {
  return new Promise((resolve, reject) => {
    const req = request(
      url,
      {
        method: payload === undefined ? 'GET' : 'POST',
        ca,
        timeout: 15_000,
        headers: {
          authorization: `Bearer ${token}`,
          'content-type': 'application/json',
        },
      },
      (response) => {
        let body = ''
        response.setEncoding('utf8')
        response.on('data', (chunk) => {
          body += chunk
          if (Buffer.byteLength(body) > 8 * 1024 * 1024) {
            req.destroy()
            reject(new Error('Native verification response exceeds its bound'))
          }
        })
        response.on('end', () => {
          if (response.statusCode !== 200) {
            reject(
              new Error(`Own-account native verification HTTP status ${response.statusCode ?? 0}`),
            )
            return
          }
          try {
            const result: unknown = JSON.parse(body)
            if (!result || typeof result !== 'object' || Array.isArray(result))
              throw new Error('Native request rejected')
            resolve(result as Record<string, unknown>)
          } catch {
            reject(new Error('Own-account native verification failed'))
          }
        })
      },
    )
    req.on('error', () => reject(new Error('Verified native TLS request failed')))
    req.on('timeout', () => {
      req.destroy()
      reject(new Error('Native verification timed out'))
    })
    req.end(payload)
  })
}

/** Every direct operation first authenticates the genuine grant and binds personal primary accounts. */
export async function nativeJmap(
  user: NativeUser,
  method: string,
  args: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  const context = nativeContext()
  const capability = (
    {
      Mailbox: 'urn:ietf:params:jmap:mail',
      Email: 'urn:ietf:params:jmap:mail',
      Identity: 'urn:ietf:params:jmap:submission',
      EmailSubmission: 'urn:ietf:params:jmap:submission',
      ContactCard: 'urn:ietf:params:jmap:contacts',
      CalendarEvent: 'urn:ietf:params:jmap:calendars',
      SieveScript: 'urn:ietf:params:jmap:sieve',
    } as Record<string, string>
  )[method.split('/')[0]]
  if (!capability) throw new Error('Native verification method has no supported capability')
  const token = validateNativeBearer(privateFile(user.nativeOwnBearerFile))
  const ca = readFileSync(context.caFile)
  // Same native session route used by the application's UserJmap binding.
  const session = await nativeJson(new URL('/jmap/session', context.origins.native), token, ca)
  const capabilities = [
    ...new Set([
      'urn:ietf:params:jmap:mail',
      'urn:ietf:params:jmap:contacts',
      'urn:ietf:params:jmap:calendars',
      capability,
    ]),
  ]
  const primary = session.primaryAccounts as Record<string, unknown> | undefined
  const accounts = session.accounts as
    | Record<string, { isPersonal?: boolean; accountCapabilities?: Record<string, unknown> }>
    | undefined
  if (
    session.username !== user.email ||
    capabilities.some(
      (capability) =>
        primary?.[capability] !== user.accountId ||
        accounts?.[user.accountId]?.isPersonal !== true ||
        !accounts?.[user.accountId]?.accountCapabilities?.[capability],
    )
  ) {
    throw new Error(
      'Native bearer must resolve the expected principal and personal primary accounts',
    )
  }
  let api: URL
  if (typeof session.apiUrl !== 'string' || !session.apiUrl)
    throw new Error('Native session API URL is missing')
  try {
    api = new URL(session.apiUrl, context.origins.native)
  } catch {
    throw new Error('Native session API URL is invalid')
  }
  if (
    api.origin !== context.origins.native ||
    api.username ||
    api.password ||
    api.search ||
    api.hash
  )
    throw new Error('Native session API URL must remain within the verified fixture origin')
  const body = await nativeJson(
    api,
    token,
    ca,
    JSON.stringify({
      using: ['urn:ietf:params:jmap:core', capability],
      methodCalls: [[method, { ...args, accountId: user.accountId }, 'check']],
    }),
  )
  const result = (
    body.methodResponses as [string, Record<string, unknown>, string][] | undefined
  )?.[0]
  if (
    !result ||
    result[0] !== method ||
    result[2] !== 'check' ||
    result[1]?.accountId !== user.accountId
  )
    throw new Error('Own-account native method verification failed')
  return result[1]
}

/** Arrange genuine foreign-only IDs without assuming native IDs are globally unique. */
export async function nativeForeignPool(
  owner: NativeUser,
  foreign: NativeUser,
  resource: 'Email' | 'Mailbox' | 'ContactCard' | 'CalendarEvent' | 'SieveScript',
  create: Record<string, Record<string, unknown>>,
) {
  const result = await nativeJmap(foreign, `${resource}/set`, { create })
  const ids = Object.values((result.created ?? {}) as Record<string, { id: string }>).map(
    (value) => value.id,
  )
  const destroy = async () => {
    if (!ids.length) return
    const removed = await nativeJmap(foreign, `${resource}/set`, { destroy: ids })
    if (ids.some((id) => !(removed.destroyed as string[] | undefined)?.includes(id)))
      throw new Error('Native foreign pool cleanup failed')
  }
  try {
    if (
      ids.length !== Object.keys(create).length ||
      ids.some((id) => typeof id !== 'string' || !id)
    )
      throw new Error('Native foreign pool creation was incomplete')
    const own = await nativeJmap(owner, `${resource}/get`, { ids })
    const other = await nativeJmap(foreign, `${resource}/get`, { ids })
    const ownRecords = own.list as Record<string, unknown>[]
    const foreignRecords = other.list as Record<string, unknown>[]
    if (
      !Array.isArray(ownRecords) ||
      !Array.isArray(foreignRecords) ||
      foreignRecords.length !== ids.length
    )
      throw new Error('Native foreign pool lookup was incomplete')
    const missing = ids.filter(
      (id) =>
        (own.notFound as string[] | undefined)?.includes(id) &&
        !ownRecords.some((record) => record.id === id),
    )
    if (!missing.length)
      throw new Error('Bounded foreign pool contains no ID confirmed absent from the owner account')
    return { id: missing[0], ids, ownRecords, foreignRecords, destroy }
  } catch (error) {
    await destroy()
    throw error
  }
}
