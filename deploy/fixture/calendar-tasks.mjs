/**
 * Native VTODO (JSCalendar `Task`) protocol proof for the pinned Stalwart fixture.
 *
 * The personal client currently writes only `@type: "Event"` with `start`/`duration`;
 * that is a client gap, not a native limitation. This module exercises the exact native
 * contract the client does not yet wrap, against the real fixture server with the user's
 * own OAuth bearer:
 *
 *   1. upload one well-formed `VCALENDAR`/`VTODO` with `UID`, `DTSTAMP`, `DUE`,
 *      `STATUS:IN-PROCESS`, `PERCENT-COMPLETE:25` and `RRULE:FREQ=WEEKLY;COUNT=3`;
 *   2. `CalendarEvent/parse` must return exactly one `@type: "Task"` entry carrying the
 *      complete JSCalendar object (`recurrenceRule` singular, `progress`, `percentComplete`,
 *      `due`, `uid`, `title`);
 *   3. feed that complete parsed object back through `CalendarEvent/set` (attaching only the
 *      owner's `calendarIds`) and require the native create acknowledgement;
 *   4. `CalendarEvent/get` must return the persisted task with the same semantics;
 *   5. a second principal must not be able to read or destroy the owner's task;
 *   6. the owner destroys their own task and the deletion is confirmed.
 *
 * Only structured, allowlisted protocol facts leave this module; credentials, uploaded
 * content and raw native responses are never returned, logged or embedded in an error.
 */

const CALENDAR_TASK_SCHEMA = "native-calendar-task-protocol/v1";
const CALENDAR_TASK_TYPE = "Task";
const CALENDAR_TASK_TITLE = "Fixture task — Ünïcode ✓";
const CALENDAR_TASK_PROGRESS = "in-process";
const CALENDAR_TASK_PERCENT = 25;
const CALENDAR_TASK_FREQUENCY = "weekly";
const CALENDAR_TASK_COUNT = 3;
const CALENDAR_TASK_DTSTAMP = "20260101T000000Z";

/** Fixed, non-reflective errors: no credential, upload content or raw native response. */
function fail(detail) {
  throw new Error(`native task protocol: ${detail}`);
}

function requireValue(condition, detail) {
  if (!condition) fail(detail);
}

function isNonEmptyString(value) {
  return typeof value === "string" && value.length > 0;
}

/** `20260115T120000Z` -> `2026-01-15T12:00:00`; the wall clock the server must preserve. */
export function icalUtcToLocal(value) {
  const match = /^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})Z$/.exec(value);
  requireValue(match, "invalid due stamp");
  return `${match[1]}-${match[2]}-${match[3]}T${match[4]}:${match[5]}:${match[6]}`;
}

/** JSCalendar date-times serialize as a bare wall clock, optionally with a UTC `Z`. */
function sameWallClock(actual, expectedLocal) {
  if (typeof actual !== "string") return false;
  const normalized = actual.replace(/\.\d+/, "").replace(/Z$/, "");
  return normalized === expectedLocal;
}

/** One well-formed VCALENDAR/VTODO line set; CRLF per RFC 5545. */
export function buildTaskIcalendar({
  uid,
  due,
  title = CALENDAR_TASK_TITLE,
  percentComplete = CALENDAR_TASK_PERCENT,
  count = CALENDAR_TASK_COUNT,
}) {
  requireValue(isNonEmptyString(uid), "invalid task uid");
  requireValue(isNonEmptyString(due), "invalid task due");
  requireValue(isNonEmptyString(title), "invalid task title");
  return [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//Starmin//Native task protocol fixture 1.0//EN",
    "BEGIN:VTODO",
    `UID:${uid}`,
    `DTSTAMP:${CALENDAR_TASK_DTSTAMP}`,
    `DTSTART:${due}`,
    `DUE:${due}`,
    `SUMMARY:${title}`,
    "STATUS:IN-PROCESS",
    `PERCENT-COMPLETE:${percentComplete}`,
    `RRULE:FREQ=WEEKLY;COUNT=${count}`,
    "END:VTODO",
    "END:VCALENDAR",
    "",
  ].join("\r\n");
}

function requirePersonalUser(user) {
  requireValue(
    user &&
      isNonEmptyString(user.accountId) &&
      isNonEmptyString(user.calendarId) &&
      isNonEmptyString(user.email) &&
      isNonEmptyString(user.accessToken) &&
      !/[\s:\0]/.test(user.accessToken),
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

/**
 * The pinned server's RRULE conversion emits the singular `recurrenceRule` object with exactly
 * `frequency` and `count` and no `@type` discriminator (calcard `jscalendar/import/convert.rs`).
 * Feeding the parsed object straight back is what the local client cannot do yet.
 */
function recurrenceMatches(rule) {
  if (rule === null || typeof rule !== "object" || Array.isArray(rule))
    return false;
  const keys = Object.keys(rule).sort();
  return (
    keys.length === 2 &&
    keys[0] === "count" &&
    keys[1] === "frequency" &&
    rule.frequency === CALENDAR_TASK_FREQUENCY &&
    rule.count === CALENDAR_TASK_COUNT
  );
}

function requireTaskFields(task, expectedLocalDue, expectedUid) {
  requireValue(
    task["@type"] === CALENDAR_TASK_TYPE,
    "parsed entry is not a Task",
  );
  requireValue(task.uid === expectedUid, "task uid changed");
  requireValue(task.title === CALENDAR_TASK_TITLE, "task title missing");
  requireValue(
    sameWallClock(task.due, expectedLocalDue),
    "task due missing or changed",
  );
  requireValue(
    sameWallClock(task.start, expectedLocalDue),
    "task start missing or changed",
  );
  requireValue(task.timeZone === "Etc/UTC", "task timeZone changed");
  requireValue(
    task.progress === CALENDAR_TASK_PROGRESS,
    "task progress missing or changed",
  );
  requireValue(
    task.percentComplete === CALENDAR_TASK_PERCENT,
    "task percentComplete missing or changed",
  );
  if (!recurrenceMatches(task.recurrenceRule)) {
    const value = task.recurrenceRule;
    const kind = Array.isArray(value)
      ? "array"
      : value === null
        ? "null"
        : typeof value;
    const fields =
      value && typeof value === "object" && !Array.isArray(value)
        ? ["@type", "frequency", "count", "interval", "firstDayOfWeek"]
            .filter((key) => Object.hasOwn(value, key))
            .join(",")
        : "";
    throw new Error(
      `native task protocol: task recurrence changed (${kind}; fields=${fields}; plural=${Object.hasOwn(task, "recurrenceRules")})`,
    );
  }
  requireValue(
    Object.hasOwn(task, "recurrenceRule") &&
      !Object.hasOwn(task, "recurrenceRules"),
    "task recurrence schema is not the singular native contract",
  );
}

/** Build the create object from the fixture's verified task fields and calendar membership. */
export function taskCreateObject(task, calendarId) {
  requireValue(
    task && typeof task === "object" && !Array.isArray(task),
    "invalid parsed task object",
  );
  const fields = [
    "@type",
    "uid",
    "title",
    "start",
    "due",
    "timeZone",
    "progress",
    "percentComplete",
    "recurrenceRule",
  ];
  const create = Object.fromEntries(
    fields.map((field) => [field, task[field]]),
  );
  create.calendarIds = { [calendarId]: true };
  return create;
}

/**
 * Run the bounded protocol probe with the user's own bearer. `call(user, method, args)`
 * returns one native JMAP method result; `upload(user, {contentType, data})` returns
 * `{accountId, blobId}`. No mutating call is retried.
 */
export async function runCalendarTaskProtocol({
  owner,
  stranger,
  call,
  upload,
  due = "20260215T120000Z",
}) {
  requirePersonalUser(owner);
  requirePersonalUser(stranger);
  requireValue(typeof call === "function", "missing call helper");
  requireValue(typeof upload === "function", "missing upload helper");
  requireValue(
    owner.accountId !== stranger.accountId,
    "principals must differ",
  );

  const uid = `fixture-task-${owner.accountId}@example.com`;
  const expectedLocalDue = icalUtcToLocal(due);
  const ics = buildTaskIcalendar({ uid, due });
  const blob = await upload(owner, {
    contentType: "text/calendar",
    data: ics,
  });
  requireValue(
    nativeResult(blob, owner) && isNonEmptyString(blob.blobId),
    "upload not confirmed",
  );

  const parsed = nativeResult(
    await call(owner, "CalendarEvent/parse", {
      accountId: owner.accountId,
      blobIds: [blob.blobId],
    }),
    owner,
  );
  const entries = parsed.parsed?.[blob.blobId];
  requireValue(
    Array.isArray(entries) && entries.length === 1,
    "expected exactly one parsed entry",
  );
  const task = entries[0];
  requireTaskFields(task, expectedLocalDue, uid);
  requireValue(
    task.updated === "2026-01-01T00:00:00Z",
    "parsed task timestamp changed",
  );

  let createdId = null;
  let destroyAttempted = false;
  try {
    // The isolated server shares the host clock and stamps DTSTAMP at whole-second
    // precision on create. Readback must reflect that server write, not the upload.
    const createdAfter = Math.floor(Date.now() / 1000) * 1000;
    const created = nativeResult(
      await call(owner, "CalendarEvent/set", {
        accountId: owner.accountId,
        create: { task: taskCreateObject(task, owner.calendarId) },
      }),
      owner,
    );
    const createdBefore = Math.ceil(Date.now() / 1000) * 1000;
    createdId = created.created?.task?.id;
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
      Array.isArray(read.list) &&
        read.list.length === 1 &&
        persisted?.id === createdId,
      "created task not readable",
    );
    requireTaskFields(persisted, expectedLocalDue, uid);
    const nativeUpdated = Date.parse(persisted.updated);
    requireValue(
      typeof persisted.updated === "string" &&
        persisted.updated.endsWith("Z") &&
        nativeUpdated >= createdAfter &&
        nativeUpdated <= createdBefore,
      "task server timestamp not confirmed",
    );
    requireValue(
      persisted.calendarIds?.[owner.calendarId] === true,
      "task calendar membership changed",
    );

    // A second principal must not observe or remove the owner's task.
    let strangerRead = null;
    try {
      strangerRead = await call(stranger, "CalendarEvent/get", {
        accountId: stranger.accountId,
        ids: [createdId],
      });
    } catch (error) {
      requireValue(
        /^JMAP error: (notFound|forbidden)$/.test(error?.message ?? ""),
        "foreign task read failed unclearly",
      );
    }
    if (strangerRead !== null)
      requireValue(
        nativeResult(strangerRead, stranger).list?.length === 0,
        "foreign principal can read the task",
      );

    const strangerDestroy = nativeResult(
      await call(stranger, "CalendarEvent/set", {
        accountId: stranger.accountId,
        destroy: [createdId],
      }),
      stranger,
    );
    requireValue(
      !(strangerDestroy.destroyed ?? []).includes(createdId),
      "foreign principal can destroy the task",
    );
    requireValue(
      ["notFound", "forbidden"].includes(
        strangerDestroy.notDestroyed?.[createdId]?.type,
      ),
      "foreign task destroy denial not confirmed",
    );

    destroyAttempted = true;
    const cleanup = nativeResult(
      await call(owner, "CalendarEvent/set", {
        accountId: owner.accountId,
        destroy: [createdId],
      }),
      owner,
    );
    requireValue(
      (cleanup.destroyed ?? []).includes(createdId),
      "cleanup not confirmed",
    );
    const gone = nativeResult(
      await call(owner, "CalendarEvent/get", {
        accountId: owner.accountId,
        ids: [createdId],
      }),
      owner,
    );
    requireValue(
      Array.isArray(gone.list) && gone.list.length === 0,
      "destroyed task still readable",
    );

    return {
      schema: CALENDAR_TASK_SCHEMA,
      type: CALENDAR_TASK_TYPE,
      parsedFieldCount: Object.keys(task).length,
      created: true,
      strangerCannotRead: true,
      strangerCannotDestroy: true,
      destroyed: true,
    };
  } finally {
    // Clean up after an earlier failure, but never replay an attempted mutation
    // whose outcome is unconfirmed. The isolated fixture teardown removes its store.
    if (isNonEmptyString(createdId) && !destroyAttempted) {
      await call(owner, "CalendarEvent/set", {
        accountId: owner.accountId,
        destroy: [createdId],
      }).catch(() => {});
    }
  }
}

/** Allowlisted, non-secret summary for fixture logs; no identifier, bearer or content. */
export function protocolReport(result) {
  return {
    schema: result.schema,
    type: result.type,
    parsedFieldCount: result.parsedFieldCount,
    progress: CALENDAR_TASK_PROGRESS,
    percentComplete: CALENDAR_TASK_PERCENT,
    recurrenceFrequency: CALENDAR_TASK_FREQUENCY,
    recurrenceCount: CALENDAR_TASK_COUNT,
    created: result.created,
    strangerCannotRead: result.strangerCannotRead,
    strangerCannotDestroy: result.strangerCannotDestroy,
    destroyed: result.destroyed,
  };
}
