/**
 * Native calendar transfer protocol proof for the pinned Stalwart fixture.
 *
 * The personal client wraps none of these native contracts yet; each is proven directly
 * against the real fixture server with the user's own OAuth bearer, in explicit stages
 * driven by the runtime (never by an in-process poll):
 *
 *   * import/export/recurrence stage — upload one well-formed `VCALENDAR`/`VEVENT`
 *     (named `TZID`, three weekly instances across a DST boundary), `CalendarEvent/parse`
 *     -> complete JSCalendar `Event` -> `CalendarEvent/set` (`sendSchedulingMessages:false`)
 *     -> `CalendarEvent/get` preserves `uid`/`title`/`timeZone`/`recurrenceRule`; the owned
 *     event is read back as native iCalendar through CalDAV `PROPFIND` `calendar-data`
 *     (the fixture never serializes the native exported event); expanding the stored
 *     recurrence with `CalendarEvent/query` `expandRecurrences` then `CalendarEvent/get`
 *     proves `utcStart` shifts one hour while the local wall-clock hour stays constant.
 *   * scheduling seed stage — organizer PUTs a CalDAV `VEVENT` with `ORGANIZER`/`ATTENDEE`.
 *     CalDAV scheduling is implicit (RFC 6638): no `METHOD` line is added; the server
 *     derives the iTIP `REQUEST` from the stored organizer/attendee pair.
 *   * cancel stage — organizer DELETE of that same resource issues the native iTIP `CANCEL`.
 *
 * Readiness between the stages is the caller's bounded Compose healthcheck wait; this module
 * never sleeps, never retries a mutation and never trusts a participant-only status change.
 * Only structured, allowlisted facts leave this module; credentials, uploaded content and raw
 * native responses are never returned, logged or embedded in an error.
 */
import { randomUUID } from "node:crypto";

const TRANSFER_SCHEMA = "native-calendar-transfer-protocol/v1";
export const TRANSFER_STATE_FILE = "calendar-transfer.json";
const EVENT_TYPE = "Event";
const EVENT_TIME_ZONE = "America/New_York";
const EVENT_TITLE = "Fixture Event — Ünïcode ✓";
const EVENT_DTSTART = "20270301T090000";
const EVENT_DTEND = "20270301T100000";
const EVENT_COUNT = 3;
const EVENT_DTSTAMP = "20270101T000000Z";
const DST_AFTER = "2027-02-28T00:00:00Z";
const DST_BEFORE = "2027-03-20T00:00:00Z";
const REQUEST_TITLE = "Fixture Invitation Request";
const REQUEST_DTSTART = "20270320T090000";
const REQUEST_DTEND = "20270320T093000";

/** Fixed, non-reflective errors: no credential, upload content or raw native response. */
function fail(detail) {
  throw new Error(`native calendar transfer: ${detail}`);
}

function requireValue(condition, detail) {
  if (!condition) fail(detail);
}

function isNonEmptyString(value) {
  return typeof value === "string" && value.length > 0;
}

/** One well-formed VCALENDAR/VEVENT line set; CRLF per RFC 5545. No METHOD line: CalDAV
 *  scheduling (RFC 6638) is implicit for an organizer-owned PUT of an attendee-bearing event. */
export function buildEventIcalendar({
  uid,
  title,
  timeZone,
  dtstart,
  dtend,
  rrule,
  organizer,
  attendee,
}) {
  requireValue(isNonEmptyString(uid), "invalid event uid");
  requireValue(isNonEmptyString(title), "invalid event title");
  requireValue(isNonEmptyString(timeZone), "invalid event timeZone");
  requireValue(isNonEmptyString(dtstart), "invalid event start");
  requireValue(isNonEmptyString(dtend), "invalid event end");
  requireValue(!/[\r\n]/.test(title), "invalid event title characters");
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//Starmin//Native calendar transfer protocol fixture 1.0//EN",
    "BEGIN:VEVENT",
    `UID:${uid}`,
    "SEQUENCE:0",
    `DTSTAMP:${EVENT_DTSTAMP}`,
    `DTSTART;TZID=${timeZone}:${dtstart}`,
    `DTEND;TZID=${timeZone}:${dtend}`,
    `SUMMARY:${title}`,
  ];
  if (isNonEmptyString(rrule)) lines.push(`RRULE:${rrule}`);
  if (isNonEmptyString(organizer)) lines.push(`ORGANIZER:mailto:${organizer}`);
  if (isNonEmptyString(attendee))
    lines.push(
      `ATTENDEE;CUTYPE=INDIVIDUAL;RSVP=TRUE;PARTSTAT=NEEDS-ACTION:mailto:${attendee}`,
    );
  lines.push("END:VEVENT", "END:VCALENDAR", "");
  return lines.join("\r\n");
}

/** The local wall clock carried by an expanded JSCalendar start. */
function localHour(value) {
  if (typeof value !== "string") return null;
  const match = /T(\d{2}):(\d{2}):(\d{2})/.exec(value.replace(/Z$/, ""));
  return match ? `${match[1]}:${match[2]}:${match[3]}` : null;
}

/** Native RRULE conversion emits one singular `recurrenceRule` object. */
function recurrenceMatches(rule, expected) {
  if (rule === null || typeof rule !== "object" || Array.isArray(rule))
    return false;
  const keys = Object.keys(rule).sort();
  const expectedKeys = Object.keys(expected).sort();
  return (
    keys.length === expectedKeys.length &&
    keys.every((key, index) => key === expectedKeys[index]) &&
    expectedKeys.every((key) => rule[key] === expected[key])
  );
}

function requirePersonalUser(user) {
  requireValue(
    user &&
      isNonEmptyString(user.accountId) &&
      isNonEmptyString(user.calendarId) &&
      isNonEmptyString(user.email) &&
      isNonEmptyString(user.accessToken) &&
      !/[\s:\x00-\x1f\x7f]/.test(user.accessToken),
    "invalid personal principal",
  );
}

function nativeResult(result, user) {
  requireValue(
    result?.accountId === user.accountId,
    "response account mismatch",
  );
  return result;
}

function uploadResult(result, user) {
  requireValue(
    result?.accountId === user.accountId && isNonEmptyString(result.blobId),
    "upload not confirmed",
  );
  return result;
}

async function parseSingleEvent({ user, expected, call, blobId }) {
  const parsed = nativeResult(
    await call(user, "CalendarEvent/parse", {
      accountId: user.accountId,
      blobIds: [blobId],
    }),
    user,
  );
  const entries = parsed.parsed?.[blobId];
  requireValue(
    Array.isArray(entries) && entries.length === 1,
    "expected exactly one parsed entry",
  );
  const event = entries[0];
  requireValue(event?.["@type"] === EVENT_TYPE, "parsed entry is not an Event");
  requireValue(event.uid === expected.uid, "event uid changed");
  requireValue(event.title === expected.title, "event title changed");
  requireValue(event.timeZone === expected.timeZone, "event timeZone changed");
  requireValue(
    localHour(event.start) === localHour(expected.start),
    "event start changed",
  );
  requireValue(
    recurrenceMatches(event.recurrenceRule, expected.recurrence),
    "event recurrence changed",
  );
  return event;
}

/** Build the create object: the complete parsed Event plus the owner's calendar membership. */
export function eventCreateObject(event, calendarId) {
  requireValue(
    event && typeof event === "object" && !Array.isArray(event),
    "invalid parsed event object",
  );
  const create = { ...event, calendarIds: { [calendarId]: true } };
  // Server-assigned identifiers never belong in a create request.
  delete create.id;
  return create;
}

function boundedText(response) {
  return (async () => {
    let text = "";
    let size = 0;
    const decoder = new TextDecoder();
    for await (const chunk of response.body) {
      size += chunk.byteLength;
      requireValue(size <= 4 * 1024 * 1024, "native DAV response too large");
      text += decoder.decode(chunk, { stream: true });
    }
    return text + decoder.decode();
  })();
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
    // Never expose request headers, OAuth material, or transport causes.
    throw new Error("native calendar transfer: DAV request failed");
  }
}

function xmlUnescape(value) {
  return value.replace(
    /&(amp|lt|gt|quot|apos|#13|#10);/g,
    (_, entity) =>
      ({
        amp: "&",
        lt: "<",
        gt: ">",
        quot: '"',
        apos: "'",
        "#13": "\r",
        "#10": "\n",
      })[entity],
  );
}

/** Extract the native iCalendar payload CalDAV reports for `uid`; never parse XML entities. */
export function nativeCalendarData(xml, uid) {
  requireValue(!/<!DOCTYPE|<!ENTITY/i.test(xml), "unsupported DAV XML");
  requireValue(
    !/&(?!(?:amp|lt|gt|quot|apos|#13|#10);)/.test(xml),
    "unsupported DAV XML entity",
  );
  for (const match of xml.matchAll(
    /<([\w-]+:)?calendar-data\b[^>]*>([\s\S]*?)<\/\1?calendar-data>/g,
  )) {
    const text = xmlUnescape(match[2]);
    if (text.includes(`UID:${uid}`)) return text;
  }
  return null;
}

function validateCollection(value) {
  let url;
  try {
    url = new URL(value);
  } catch {
    fail("invalid calendar collection URL");
  }
  requireValue(
    url.protocol === "https:" &&
      !url.username &&
      !url.password &&
      !url.search &&
      !url.hash &&
      url.pathname.startsWith("/dav/") &&
      url.pathname.endsWith("/") &&
      !/%2f|%5c|%00/i.test(url.pathname),
    "invalid calendar collection URL",
  );
  return url;
}

function eventUrl(collection, name) {
  const url = new URL(name, collection);
  requireValue(
    url.origin === collection.origin &&
      url.pathname.startsWith(collection.pathname) &&
      !url.search &&
      !url.hash &&
      !/%2f|%5c|%00/i.test(url.pathname),
    "invalid calendar event URL",
  );
  return url;
}

/**
 * One native observation of a scheduled event for `uid`. Returns the owned fields of the
 * event, or `null` when the principal has no event with that UID. Never polls by itself.
 */
export async function observeScheduledEvent({ user, uid, call }) {
  requirePersonalUser(user);
  requireValue(isNonEmptyString(uid), "invalid observed uid");
  requireValue(typeof call === "function", "missing call helper");
  const queried = nativeResult(
    await call(user, "CalendarEvent/query", {
      accountId: user.accountId,
      filter: { uid },
      limit: 2,
    }),
    user,
  );
  if (!Array.isArray(queried.ids)) fail("scheduled event query malformed");
  if (queried.ids.length === 0) return null;
  requireValue(queried.ids.length === 1, "ambiguous scheduled event");
  const read = nativeResult(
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
      event.uid === uid,
    "scheduled event ownership mismatch",
  );
  const participant = Object.values(event.participants ?? {}).find(
    (entry) => entry?.calendarAddress === `mailto:${user.email}`,
  );
  return {
    id: event.id,
    uid: event.uid,
    isOrigin: event.isOrigin === true,
    status: typeof event.status === "string" ? event.status : null,
    participationStatus:
      typeof participant?.participationStatus === "string"
        ? participant.participationStatus
        : null,
  };
}

/**
 * Import/export/recurrence stage. Uploads one three-weekly named-zone event, proves the
 * complete JSCalendar round trip, reads the owned event back through native CalDAV
 * `calendar-data`, and expands the stored recurrence across a DST boundary. The created
 * event is always destroyed through one `finally` cleanup that never repeats a mutation.
 */
export async function runImportedEventChecks({
  owner,
  call,
  upload,
  fetchImpl,
  calendarUrl,
}) {
  requirePersonalUser(owner);
  requireValue(typeof call === "function", "missing call helper");
  requireValue(typeof upload === "function", "missing upload helper");
  requireValue(typeof fetchImpl === "function", "missing fetch helper");
  const collection = validateCollection(calendarUrl);
  const uid = `${randomUUID()}@example.com`;
  const expected = {
    uid,
    title: EVENT_TITLE,
    timeZone: EVENT_TIME_ZONE,
    start: "2027-03-01T09:00:00",
    recurrence: { frequency: "weekly", count: EVENT_COUNT },
  };
  const ics = buildEventIcalendar({
    uid,
    title: EVENT_TITLE,
    timeZone: EVENT_TIME_ZONE,
    dtstart: EVENT_DTSTART,
    dtend: EVENT_DTEND,
    rrule: `FREQ=WEEKLY;COUNT=${EVENT_COUNT}`,
  });
  const blob = uploadResult(
    await upload(owner, { contentType: "text/calendar", data: ics }),
    owner,
  );
  const parsed = await parseSingleEvent({
    user: owner,
    expected,
    call,
    blobId: blob.blobId,
  });

  let createdId = null;
  let destroyAttempted = false;
  try {
    const created = nativeResult(
      await call(owner, "CalendarEvent/set", {
        accountId: owner.accountId,
        sendSchedulingMessages: false,
        create: { event: eventCreateObject(parsed, owner.calendarId) },
      }),
      owner,
    );
    createdId = created.created?.event?.id;
    requireValue(isNonEmptyString(createdId), "create not confirmed");

    const read = nativeResult(
      await call(owner, "CalendarEvent/get", {
        accountId: owner.accountId,
        ids: [createdId],
      }),
      owner,
    );
    const persisted = read.list?.[0];
    requireValue(
      read.list?.length === 1 && persisted?.id === createdId,
      "created event not readable",
    );
    requireValue(
      persisted["@type"] === EVENT_TYPE,
      "persisted entry changed type",
    );
    requireValue(persisted.uid === expected.uid, "persisted uid changed");
    requireValue(persisted.title === expected.title, "persisted title changed");
    requireValue(
      persisted.timeZone === expected.timeZone,
      "persisted timeZone changed",
    );
    requireValue(
      recurrenceMatches(persisted.recurrenceRule, expected.recurrence),
      "persisted recurrence changed",
    );

    // Native CalDAV export: PROPFIND the owned collection and read the server's own
    // iCalendar serialization back. The fixture never serializes the exported event.
    const response = await davRequest(
      fetchImpl,
      owner,
      collection,
      "PROPFIND",
      { "content-type": "application/xml; charset=utf-8", depth: "1" },
      '<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><D:prop><D:getetag/><C:calendar-data/></D:prop></D:propfind>',
    );
    requireValue(
      response.status === 207,
      `native calendar export HTTP ${response.status}`,
    );
    const native = nativeCalendarData(await boundedText(response), uid);
    requireValue(isNonEmptyString(native), "owned event not in native export");
    requireValue(
      native.includes("BEGIN:VCALENDAR") &&
        native.includes("BEGIN:VEVENT") &&
        native.includes(`UID:${uid}`) &&
        native.includes(`SUMMARY:${expected.title}`) &&
        native.includes(`TZID=${EVENT_TIME_ZONE}`) &&
        native.includes("RRULE:"),
      "native calendar export does not carry the owned event",
    );

    // Recurrence across the named-zone DST boundary: expand the stored recurrence and
    // read the actual native `start`/`utcStart` fields, not a guessed schema.
    const queried = nativeResult(
      await call(owner, "CalendarEvent/query", {
        accountId: owner.accountId,
        filter: {
          inCalendar: owner.calendarId,
          after: DST_AFTER,
          before: DST_BEFORE,
        },
        expandRecurrences: true,
      }),
      owner,
    );
    requireValue(
      Array.isArray(queried.ids) && queried.ids.length > 0,
      "expanded recurrence query empty",
    );
    const expanded = nativeResult(
      await call(owner, "CalendarEvent/get", {
        accountId: owner.accountId,
        ids: queried.ids,
        properties: [
          "@type",
          "id",
          "uid",
          "start",
          "timeZone",
          "utcStart",
          "utcEnd",
        ],
      }),
      owner,
    );
    const instances = (expanded.list ?? [])
      .filter((entry) => entry?.uid === uid)
      .sort((a, b) => Date.parse(a.utcStart) - Date.parse(b.utcStart));
    requireValue(
      instances.length === EVENT_COUNT,
      `expected ${EVENT_COUNT} expanded instances, saw ${instances.length}`,
    );
    for (const instance of instances)
      requireValue(
        instance["@type"] === EVENT_TYPE &&
          instance.timeZone === EVENT_TIME_ZONE,
        "expanded instance schema changed",
      );
    requireValue(
      instances.map((entry) => localHour(entry.start)).join(",") ===
        "09:00:00,09:00:00,09:00:00",
      "local wall-clock hour did not stay constant",
    );
    const utcHours = instances.map((entry) =>
      typeof entry.utcStart === "string"
        ? (/T(\d{2}):/.exec(entry.utcStart)?.[1] ?? null)
        : null,
    );
    requireValue(
      utcHours.join(",") === "14,14,13",
      "UTC start did not shift one hour across the DST boundary",
    );

    destroyAttempted = true;
    const cleanup = nativeResult(
      await call(owner, "CalendarEvent/set", {
        accountId: owner.accountId,
        sendSchedulingMessages: false,
        destroy: [createdId],
      }),
      owner,
    );
    requireValue(
      (cleanup.destroyed ?? []).includes(createdId),
      "cleanup not confirmed",
    );

    return {
      parsedFieldCount: Object.keys(parsed).length,
      imported: true,
      exported: true,
      nativeIcsExported: true,
      instances: instances.length,
      localHourConstant: true,
      utcShiftHours: 1,
    };
  } finally {
    // Best effort after an earlier failure; never replay an attempted mutation.
    if (isNonEmptyString(createdId) && !destroyAttempted) {
      await call(owner, "CalendarEvent/set", {
        accountId: owner.accountId,
        sendSchedulingMessages: false,
        destroy: [createdId],
      }).catch(() => {});
    }
  }
}

/**
 * Scheduling seed stage: one organizer CalDAV PUT of an attendee-bearing event. CalDAV
 * scheduling is implicit, so the server schedules the iTIP `REQUEST` itself. Returns the
 * owned UID and the created resource URL for the later cancel stage.
 */
export async function seedSchedulingRequest({
  organizer,
  attendee,
  fetchImpl,
  calendarUrl,
}) {
  requirePersonalUser(organizer);
  requirePersonalUser(attendee);
  requireValue(
    organizer.accountId !== attendee.accountId,
    "principals must differ",
  );
  const collection = validateCollection(calendarUrl);
  const uid = `${randomUUID()}@example.com`;
  const ics = buildEventIcalendar({
    uid,
    title: REQUEST_TITLE,
    timeZone: EVENT_TIME_ZONE,
    dtstart: REQUEST_DTSTART,
    dtend: REQUEST_DTEND,
    rrule: null,
    organizer: organizer.email,
    attendee: attendee.email,
  });
  const url = eventUrl(collection, `${randomUUID()}.ics`);
  const put = await davRequest(
    fetchImpl,
    organizer,
    url,
    "PUT",
    { "content-type": "text/calendar; charset=utf-8", "if-none-match": "*" },
    ics,
  );
  requireValue(put.status === 201, `organizer scheduling HTTP ${put.status}`);
  return { uid, eventUrl: url.href };
}

/**
 * Cancel stage: one organizer DELETE of the seeded resource. The server issues the native
 * iTIP `CANCEL`; the mutation is never retried.
 */
export async function cancelSchedulingRequest({
  organizer,
  fetchImpl,
  eventUrl: href,
}) {
  requirePersonalUser(organizer);
  requireValue(isNonEmptyString(href), "invalid calendar event URL");
  let url;
  try {
    url = new URL(href);
  } catch {
    fail("invalid calendar event URL");
  }
  const deleted = await davRequest(fetchImpl, organizer, url, "DELETE", {});
  requireValue(
    deleted.status === 204 || deleted.status === 200,
    `organizer cancel HTTP ${deleted.status}`,
  );
  return true;
}

/**
 * Validate the private transfer state the readiness healthcheck consumes. Keeps a single
 * format owner: `{ uid, eventUrl, expect: "pending" | "cancelled" }`.
 */
export function parseTransferState(text) {
  let state;
  try {
    state = JSON.parse(text);
  } catch {
    fail("invalid transfer state");
  }
  requireValue(
    state && typeof state === "object" && !Array.isArray(state),
    "invalid transfer state",
  );
  requireValue(
    /^[a-f0-9-]+@example\.com$/.test(state.uid),
    "invalid transfer uid",
  );
  requireValue(
    state.expect === "pending" || state.expect === "cancelled",
    "invalid transfer expectation",
  );
  requireValue(isNonEmptyString(state.eventUrl), "invalid transfer event URL");
  return { uid: state.uid, expect: state.expect, eventUrl: state.eventUrl };
}

/** Allowlisted, non-secret summary for fixture logs; no identifier, bearer or content. */
export function protocolReport(result) {
  return {
    schema: TRANSFER_SCHEMA,
    importExport: {
      parsedFieldCount: result.parsedFieldCount,
      imported: result.imported,
      exported: result.exported,
      nativeIcsExported: result.nativeIcsExported,
    },
    recurrence: {
      instances: result.instances,
      localHourConstant: result.localHourConstant,
      utcShiftHours: result.utcShiftHours,
    },
  };
}
