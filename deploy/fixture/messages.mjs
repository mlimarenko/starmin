/** User-owned native mail imports and organizer-owned CalDAV scheduling. */
import { randomUUID } from "node:crypto";

const mail = "urn:ietf:params:jmap:mail";
const calendars = "urn:ietf:params:jmap:calendars";
const davNamespace = "DAV:";
const calNamespace = "urn:ietf:params:xml:ns:caldav";

function requireValue(condition, message) {
  if (!condition) throw new Error(`native fixture ${message}`);
}

function ownResult(result, user) {
  requireValue(
    result?.accountId === user.accountId,
    "response account mismatch",
  );
  return result;
}

function nativeUrl(value, origin) {
  let url;
  try {
    url = new URL(value, origin);
  } catch {
    throw new Error("native fixture invalid DAV URL");
  }
  requireValue(
    url.origin === origin.origin &&
      url.protocol === "https:" &&
      !url.username &&
      !url.password &&
      !url.search &&
      !url.hash &&
      url.pathname.startsWith("/dav/") &&
      !/%2f|%5c|%00/i.test(url.pathname),
    "invalid DAV URL",
  );
  return url;
}

async function boundedText(response) {
  let text = "";
  let size = 0;
  const decoder = new TextDecoder();
  for await (const chunk of response.body) {
    size += chunk.byteLength;
    requireValue(size <= 1024 * 1024, "DAV response too large");
    text += decoder.decode(chunk, { stream: true });
  }
  return text + decoder.decode();
}

// Only native, prefixed PROPFIND responses are accepted. Never expand XML entities.
function propertyHref(xml, property, namespace) {
  requireValue(!/<!DOCTYPE|<!ENTITY/i.test(xml), "unsupported DAV XML");
  const prefixes = new Map(
    [...xml.matchAll(/xmlns:([\w-]+)=["']([^"']+)["']/g)].map((match) => [
      match[1],
      match[2],
    ]),
  );
  const hrefs = [];
  for (const stat of xml.matchAll(
    /<([\w-]+):propstat\b[^>]*>([\s\S]*?)<\/\1:propstat>/g,
  )) {
    if (prefixes.get(stat[1]) !== davNamespace) continue;
    const body = stat[2];
    if (
      !/<[\w-]+:status>HTTP\/\d(?:\.\d)? 200 [^<]*<\/[\w-]+:status>/.test(body)
    )
      continue;
    const pattern = new RegExp(
      `<([\\w-]+):${property}\\b[^>]*>([\\s\\S]*?)<\\/\\1:${property}>`,
      "g",
    );
    for (const match of body.matchAll(pattern)) {
      if (prefixes.get(match[1]) !== namespace) continue;
      for (const href of match[2].matchAll(
        /<([\w-]+):href>([^<]+)<\/\1:href>/g,
      )) {
        if (prefixes.get(href[1]) !== davNamespace) continue;
        requireValue(
          !/&(?!(?:amp|lt|gt|quot|apos);)/.test(href[2]),
          "unsupported DAV href entity",
        );
        hrefs.push(
          href[2]
            .replace(
              /&(amp|lt|gt|quot|apos);/g,
              (_, entity) =>
                ({ amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" })[entity],
            )
            .trim(),
        );
      }
    }
  }
  requireValue(
    hrefs.length === 1 && hrefs[0],
    `missing or ambiguous DAV ${property}`,
  );
  return hrefs[0];
}

async function davRequest(fetchImpl, user, url, method, headers = {}, body) {
  try {
    return await fetchImpl(url, {
      method,
      headers: { ...headers, authorization: `Bearer ${user.accessToken}` },
      body,
      redirect: "manual",
      signal: AbortSignal.timeout(15_000),
    });
  } catch {
    // Do not expose request headers, OAuth material, or transport causes.
    throw new Error("native fixture DAV request failed");
  }
}

async function discoverCalendar(origin, organizer, fetchImpl) {
  const discovery = await davRequest(
    fetchImpl,
    organizer,
    new URL("/.well-known/caldav", origin),
    "GET",
  );
  requireValue(
    discovery.status === 307,
    `CalDAV discovery HTTP ${discovery.status}`,
  );
  const root = nativeUrl(discovery.headers.get("location"), origin);
  async function propfind(url, property, namespace) {
    const response = await davRequest(
      fetchImpl,
      organizer,
      url,
      "PROPFIND",
      { "content-type": "application/xml; charset=utf-8", depth: "0" },
      `<?xml version="1.0"?><D:propfind xmlns:D="DAV:" xmlns:C="${calNamespace}"><D:prop><${namespace === davNamespace ? "D" : "C"}:${property}/></D:prop></D:propfind>`,
    );
    requireValue(response.status === 207, `PROPFIND HTTP ${response.status}`);
    return nativeUrl(
      propertyHref(await boundedText(response), property, namespace),
      origin,
    );
  }
  const principal = await propfind(
    root,
    "current-user-principal",
    davNamespace,
  );
  const inbox = await propfind(principal, "schedule-inbox-URL", calNamespace);
  return propfind(inbox, "schedule-default-calendar-URL", calNamespace);
}

function compactDate(date) {
  return date
    .toISOString()
    .replace(/[-:]/g, "")
    .replace(/\.\d{3}Z$/, "Z");
}

function importFailure(error) {
  // Native errors may contain blob IDs or input. Only pinned, constant diagnostics
  // are safe to expose; never forward arbitrary descriptions or unknown types.
  const types = new Set([
    "invalidEmail",
    "invalidProperties",
    "blobNotFound",
    "forbidden",
    "overQuota",
    "tooLarge",
    "serverFail",
  ]);
  const descriptions = new Set([
    "Blob does not contain a valid RFC 5322 message.",
    "Message must belong to at least one mailbox.",
    "Invalid blob id.",
  ]);
  return `mail import not confirmed: type=${types.has(error?.type) ? error.type : "unknown"}; description=${descriptions.has(error?.description) ? error.description : "withheld"}`;
}

async function importInbound(user, sender, date, call, upload) {
  const subject = "Fixture inbound message";
  const mime = [
    `From: Fixture Sender <${sender.email}>`,
    `To: Fixture Recipient <${user.email}>`,
    `Date: ${date.toUTCString()}`,
    `Message-ID: <${randomUUID()}@example.com>`,
    `Subject: ${subject}`,
    "MIME-Version: 1.0",
    'Content-Type: multipart/mixed; boundary="fixture-inbound"',
    "",
    "--fixture-inbound",
    "Content-Type: text/plain; charset=utf-8",
    "Content-Transfer-Encoding: 7bit",
    "",
    "Public isolated inbound fixture message.",
    "",
    "--fixture-inbound",
    "Content-Type: text/plain; charset=utf-8",
    'Content-Disposition: attachment; filename="fixture-note.txt"',
    "Content-Transfer-Encoding: 7bit",
    "",
    "Public isolated attachment fixture.",
    "--fixture-inbound--",
    "",
  ].join("\r\n");
  const blob = ownResult(
    await upload(user, { contentType: "message/rfc822", data: mime }),
    user,
  );
  requireValue(
    typeof blob.blobId === "string" && blob.blobId,
    "mail upload not confirmed",
  );
  const imported = ownResult(
    await call(user, "Email/import", {
      accountId: user.accountId,
      emails: {
        inbound: {
          blobId: blob.blobId,
          mailboxIds: { [user.mailboxIds.inbox]: true },
          keywords: {},
          receivedAt: date.toISOString(),
        },
      },
    }),
    user,
  );
  const messageId = imported.created?.inbound?.id;
  requireValue(
    typeof messageId === "string" && messageId,
    importFailure(imported.notCreated?.inbound),
  );
  const read = ownResult(
    await call(user, "Email/get", {
      accountId: user.accountId,
      ids: [messageId],
      properties: ["id", "mailboxIds", "from", "to", "subject"],
    }),
    user,
  );
  const message = read.list?.[0];
  requireValue(
    read.list?.length === 1 &&
      message?.id === messageId &&
      message.mailboxIds?.[user.mailboxIds.inbox] === true &&
      message.subject === subject &&
      message.from?.some((address) => address.email === sender.email) &&
      message.to?.some((address) => address.email === user.email),
    "own inbound message not observed",
  );
  return { accountId: user.accountId, messageId };
}

async function observeEvent(user, uid, isOrigin, call, attendee) {
  const queried = ownResult(
    await call(user, "CalendarEvent/query", {
      accountId: user.accountId,
      filter: { uid },
      limit: 2,
    }),
    user,
  );
  requireValue(
    Array.isArray(queried.ids) && queried.ids.length <= 1,
    "ambiguous scheduled event",
  );
  if (queried.ids.length === 0) return null;
  const read = ownResult(
    await call(user, "CalendarEvent/get", {
      accountId: user.accountId,
      ids: queried.ids,
    }),
    user,
  );
  const event = read.list?.[0];
  requireValue(
    read.list?.length === 1 &&
      event?.id === queried.ids[0] &&
      event.uid === uid &&
      event.calendarIds?.[user.calendarId] === true &&
      event.isOrigin === isOrigin &&
      Object.values(event.participants ?? {}).some(
        (participant) =>
          participant.calendarAddress === `mailto:${attendee.email}` &&
          participant.participationStatus === "needs-action",
      ),
    "scheduled event ownership mismatch",
  );
  return event.id;
}

/** One native observation; suitable for an owner-supplied bounded wait predicate. */
export async function observeInvitation({ users, uid, call }) {
  requireValue(
    Array.isArray(users) &&
      users.length === 2 &&
      typeof uid === "string" &&
      /^[a-f0-9-]+@example\.com$/.test(uid) &&
      typeof call === "function",
    "invalid invitation observation",
  );
  const [attendee, organizer] = users;
  const organizerEventId = await observeEvent(
    organizer,
    uid,
    true,
    call,
    attendee,
  );
  const attendeeEventId = await observeEvent(
    attendee,
    uid,
    false,
    call,
    attendee,
  );
  return organizerEventId && attendeeEventId
    ? { organizerEventId, attendeeEventId }
    : null;
}

/**
 * users: [attendee, organizer], each with accountId, email, accessToken, calendarId,
 * mailboxIds.inbox. call(user, method, args) returns a native JMAP method result;
 * upload(user, {contentType: "message/rfc822", data: RFC5322String}) returns
 * {accountId, blobId}. Both use only that user's
 * bearer and actual personal primary account, with mail/calendars capabilities.
 *
 * Invitation observe() is ONE query/get attempt per principal, returning null until
 * both native events exist. The owner runs that predicate through a bounded canonical
 * wait before publishing context; it must never publish a null invitationId.
 */
export async function seedMessagesAndInvitation({
  nativeOrigin,
  users,
  seedDate,
  call,
  upload,
  fetchImpl = fetch,
}) {
  let origin;
  try {
    origin = new URL(nativeOrigin);
  } catch {
    throw new Error("native fixture invalid origin");
  }
  requireValue(
    origin.protocol === "https:" &&
      !origin.username &&
      !origin.password &&
      !origin.search &&
      !origin.hash &&
      origin.pathname === "/",
    "invalid origin",
  );
  requireValue(
    Array.isArray(users) &&
      users.length === 2 &&
      typeof call === "function" &&
      typeof upload === "function" &&
      typeof fetchImpl === "function",
    "invalid seed callbacks",
  );
  for (const user of users) {
    requireValue(
      user &&
        [user.accountId, user.calendarId, user.mailboxIds?.inbox].every(
          (value) => typeof value === "string" && value.length > 0,
        ) &&
        typeof user.accessToken === "string" &&
        user.accessToken.length > 0 &&
        !/[\s:\0]/.test(user.accessToken) &&
        typeof user.email === "string" &&
        /^[A-Za-z0-9._+-]+@example\.(com|org)$/.test(user.email),
      "invalid personal seed user",
    );
  }
  const [attendee, organizer] = users;
  requireValue(
    attendee.accountId !== organizer.accountId &&
      attendee.email !== organizer.email,
    "seed users must be distinct",
  );
  const now = new Date();
  requireValue(
    typeof seedDate === "string" &&
      /^\d{4}-\d{2}-\d{2}$/.test(seedDate) &&
      !Number.isNaN(Date.parse(`${seedDate}T00:00:00Z`)) &&
      new Date(`${seedDate}T00:00:00Z`).toISOString().slice(0, 10) ===
        seedDate &&
      seedDate >= now.toISOString().slice(0, 10),
    "seed date must be current or future UTC day",
  );
  const start =
    seedDate === now.toISOString().slice(0, 10)
      ? new Date(now.getTime() + 60_000)
      : new Date(`${seedDate}T14:00:00Z`);
  requireValue(
    start.toISOString().slice(0, 10) === seedDate,
    "use next UTC seed day near midnight",
  );

  // Verify both actual primary-account bindings before any write.
  for (const user of users) {
    const response = await davRequest(
      fetchImpl,
      user,
      new URL("/jmap/session", origin),
      "GET",
    );
    requireValue(response.status === 200, `session HTTP ${response.status}`);
    let session;
    try {
      session = JSON.parse(await boundedText(response));
    } catch {
      throw new Error("native fixture invalid session");
    }
    requireValue(
      session.primaryAccounts?.[mail] === user.accountId &&
        session.primaryAccounts?.[calendars] === user.accountId &&
        session.accounts?.[user.accountId]?.isPersonal === true,
      "personal primary account mismatch",
    );
    const calendar = ownResult(
      await call(user, "Calendar/get", {
        accountId: user.accountId,
        ids: [user.calendarId],
        properties: ["id", "isDefault"],
      }),
      user,
    );
    requireValue(
      calendar.list?.length === 1 &&
        calendar.list[0].id === user.calendarId &&
        calendar.list[0].isDefault === true,
      "seed requires own default calendar",
    );
  }
  const messages = [
    await importInbound(attendee, organizer, now, call, upload),
    await importInbound(organizer, attendee, now, call, upload),
  ];
  const calendarUrl = await discoverCalendar(origin, organizer, fetchImpl);
  requireValue(
    calendarUrl.pathname.endsWith("/"),
    "invalid default calendar collection URL",
  );
  const uid = `${randomUUID()}@example.com`;
  const eventUrl = nativeUrl(
    new URL(`${randomUUID()}.ics`, calendarUrl),
    origin,
  );
  const ical = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//Example//Native Fixture//EN",
    "BEGIN:VEVENT",
    `UID:${uid}`,
    "SEQUENCE:0",
    `DTSTAMP:${compactDate(now)}`,
    `DTSTART:${compactDate(start)}`,
    `DTEND:${compactDate(new Date(start.getTime() + 30 * 60_000))}`,
    "SUMMARY:Fixture Invitation",
    `ORGANIZER:mailto:${organizer.email}`,
    `ATTENDEE;CUTYPE=INDIVIDUAL;RSVP=TRUE;PARTSTAT=NEEDS-ACTION:mailto:${attendee.email}`,
    "END:VEVENT",
    "END:VCALENDAR",
    "",
  ].join("\r\n");
  const scheduled = await davRequest(
    fetchImpl,
    organizer,
    eventUrl,
    "PUT",
    { "content-type": "text/calendar; charset=utf-8", "if-none-match": "*" },
    ical,
  );
  requireValue(
    scheduled.status === 201,
    `organizer scheduling HTTP ${scheduled.status}`,
  );
  const observe = () => observeInvitation({ users, uid, call });
  return {
    messages,
    invitation: {
      uid,
      organizerAccountId: organizer.accountId,
      attendeeAccountId: attendee.accountId,
      eventUrl: eventUrl.href,
      observe,
    },
  };
}
