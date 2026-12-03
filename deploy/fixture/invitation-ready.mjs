#!/usr/bin/env node
/** Docker health readiness for native asynchronous invitation scheduling. */
import { constants } from "node:fs";
import { open, rename, unlink, lstat } from "node:fs/promises";
import { createServer } from "node:http";
import { randomUUID } from "node:crypto";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { observeInvitation } from "./messages.mjs";
import {
  TRANSFER_STATE_FILE,
  observeScheduledEvent,
  parseTransferState,
} from "./calendar-transfer.mjs";

const nativeOrigin = "https://mail.example.com";
const core = "urn:ietf:params:jmap:core";
const mail = "urn:ietf:params:jmap:mail";
const calendars = "urn:ietf:params:jmap:calendars";
const maxBytes = 1024 * 1024;
const reasons = new Set([
  "context.invalid",
  "context.json",
  "context.changed",
  "file.private",
  "bearer.invalid",
  "session.username",
  "session.primary",
  "session.personal",
  "session.capabilities",
  "session.api",
  "native.http",
  "native.request",
  "native.deadline",
  "native.response",
  "jmap.binding",
  "invitation.invalid",
  "invitation.pending",
  "transfer.invalid",
  "transfer.pending",
  "probe.failed",
  "check.failed",
]);

class ReadinessError extends Error {
  constructor(reason) {
    super(reason);
    this.reason = reason;
  }
}

function requireValue(condition, reason = "context.invalid") {
  if (!condition) throw new ReadinessError(reason);
}

async function privateFile(path, limit = maxBytes) {
  try {
    const before = await lstat(path);
    requireValue(
      before.isFile() &&
        (before.mode & 0o7777) === 0o600 &&
        before.size <= limit,
    );
    const file = await open(
      path,
      constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK,
    );
    try {
      const stat = await file.stat();
      requireValue(
        stat.isFile() &&
          stat.dev === before.dev &&
          stat.ino === before.ino &&
          (stat.mode & 0o7777) === 0o600 &&
          stat.size <= limit,
      );
      const text = await file.readFile("utf8");
      requireValue(Buffer.byteLength(text) <= limit);
      return text;
    } finally {
      await file.close();
    }
  } catch {
    // Filesystem exceptions include private paths; expose only a constant reason.
    throw new ReadinessError("file.private");
  }
}

/** Read a private fixture state file, or `null` when it does not exist yet. */
async function optionalPrivateFile(path, limit = maxBytes) {
  try {
    await lstat(path);
  } catch {
    return null;
  }
  return privateFile(path, limit);
}

/**
 * Native scheduling readiness for the phased transfer proof. Pending needs the owner's own
 * `isOrigin:false` event with `needs-action`; cancelled needs the event absent or explicitly
 * `status:"cancelled"`. A participant-status change alone is never accepted.
 */
export function transferExpectation(state, observed) {
  if (state?.expect === "pending")
    return Boolean(
      observed &&
      observed.isOrigin === false &&
      observed.participationStatus === "needs-action",
    );
  if (state?.expect === "cancelled")
    return observed === null || observed.status === "cancelled";
  return false;
}

function validateContext(context, runtimeDir) {
  requireValue(
    context?.origins?.native === nativeOrigin &&
      context.origins.user === "https://webmail.example.com" &&
      context.origins.admin === "https://admin.example.com" &&
      typeof context.clientId === "string" &&
      context.clientId.length > 0 &&
      context.clientId.length <= 16384 &&
      typeof context.seedDate === "string" &&
      /^\d{4}-\d{2}-\d{2}$/.test(context.seedDate) &&
      !Number.isNaN(Date.parse(`${context.seedDate}T00:00:00Z`)) &&
      new Date(`${context.seedDate}T00:00:00Z`).toISOString().slice(0, 10) ===
        context.seedDate &&
      typeof context.invitationUid === "string" &&
      /^[a-f0-9-]+@example\.com$/.test(context.invitationUid) &&
      Array.isArray(context.users) &&
      context.users.length === 2,
  );
  for (const [index, user] of context.users.entries()) {
    const login = `user${index + 1}`;
    requireValue(
      user?.login === login &&
        typeof user.email === "string" &&
        /^[A-Za-z0-9._+-]+@example\.(com|org)$/.test(user.email) &&
        [
          user.accountId,
          user.calendarId,
          user.mailboxIds?.inbox,
          user.mailboxIds?.sent,
          user.messageId,
        ].every(
          (value) =>
            typeof value === "string" &&
            value.length > 0 &&
            value.length <= 256,
        ) &&
        user.nativeOwnBearerFile === join(runtimeDir, `${login}.bearer`) &&
        user.passwordFile === join(runtimeDir, `${login}.password`),
    );
  }
  requireValue(
    context.users[0].accountId !== context.users[1].accountId &&
      context.users[0].email !== context.users[1].email,
  );
}

async function nativeJson(fetchImpl, url, options, signal) {
  try {
    const response = await fetchImpl(url, {
      ...options,
      redirect: "error",
      signal,
    });
    requireValue(response.status === 200, "native.http");
    let size = 0;
    let text = "";
    const decoder = new TextDecoder();
    for await (const chunk of response.body) {
      size += chunk.byteLength;
      requireValue(size <= maxBytes, "native.response");
      text += decoder.decode(chunk, { stream: true });
    }
    try {
      return JSON.parse(text + decoder.decode());
    } catch {
      throw new ReadinessError("native.response");
    }
  } catch (error) {
    // Native bodies, URLs and transport causes can contain credentials: never forward them.
    if (error instanceof ReadinessError) throw error;
    throw new ReadinessError(
      signal.aborted ? "native.deadline" : "native.request",
    );
  }
}

async function observeContext(runtimeDir, fetchImpl) {
  requireValue((await lstat(runtimeDir)).isDirectory());
  const contextPath = join(runtimeDir, "context.json");
  const original = await privateFile(contextPath);
  let context;
  try {
    context = JSON.parse(original);
  } catch {
    throw new ReadinessError("context.json");
  }
  validateContext(context, runtimeDir);
  // One aggregate deadline covers all native requests, below Docker's health timeout.
  const signal = AbortSignal.timeout(6000);
  const users = [];
  for (const user of context.users) {
    await privateFile(user.passwordFile, 8192);
    const contents = await privateFile(user.nativeOwnBearerFile, 16385);
    const accessToken = contents.endsWith("\n")
      ? contents.slice(0, -1)
      : contents;
    requireValue(
      accessToken.length > 0 &&
        accessToken.length <= 16384 &&
        !/[\s:\x00-\x1f\x7f]/.test(accessToken),
      "bearer.invalid",
    );
    const headers = { authorization: `Bearer ${accessToken}` };
    const session = await nativeJson(
      fetchImpl,
      new URL("/jmap/session", nativeOrigin),
      { headers },
      signal,
    );
    // Native Session.username is the principal's full native identity address,
    // not the short credential login used by the fixture's sign-in form.
    requireValue(session.username === user.email, "session.username");
    requireValue(
      session.primaryAccounts?.[mail] === user.accountId &&
        session.primaryAccounts?.[calendars] === user.accountId,
      "session.primary",
    );
    requireValue(
      session.accounts?.[user.accountId]?.isPersonal === true,
      "session.personal",
    );
    requireValue(
      session.accounts[user.accountId].accountCapabilities?.[mail] &&
        session.accounts[user.accountId].accountCapabilities?.[calendars] &&
        session.capabilities?.[core] &&
        session.capabilities?.[calendars],
      "session.capabilities",
    );
    requireValue(session.apiUrl === `${nativeOrigin}/jmap/`, "session.api");
    users.push({ ...user, accessToken, apiUrl: session.apiUrl });
  }
  const call = async (user, method, args) => {
    requireValue(
      (method === "CalendarEvent/query" || method === "CalendarEvent/get") &&
        args.accountId === user.accountId,
      "jmap.binding",
    );
    const tag = "invitation-readiness";
    const response = await nativeJson(
      fetchImpl,
      new URL(user.apiUrl),
      {
        method: "POST",
        headers: {
          authorization: `Bearer ${user.accessToken}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({
          using: [core, calendars],
          methodCalls: [[method, args, tag]],
        }),
      },
      signal,
    );
    const tuple = response.methodResponses?.[0];
    requireValue(
      response.methodResponses?.length === 1 &&
        tuple?.length === 3 &&
        tuple[0] === method &&
        tuple[2] === tag &&
        tuple[1]?.accountId === user.accountId,
      "jmap.binding",
    );
    return tuple[1];
  };
  // A transfer-phase expectation takes precedence. It is written only for the phased
  // scheduling proof, after the invitation seed completed and stopped, and never rewrites
  // the browser seed's context.json.
  const transferText = await optionalPrivateFile(
    join(runtimeDir, TRANSFER_STATE_FILE),
    4096,
  );
  if (transferText !== null) {
    let state;
    try {
      state = parseTransferState(transferText);
    } catch {
      throw new ReadinessError("transfer.invalid");
    }
    let transferObserved;
    try {
      transferObserved = await observeScheduledEvent({
        user: users[0],
        uid: state.uid,
        call,
      });
    } catch (error) {
      if (error instanceof ReadinessError) throw error;
      throw new ReadinessError("transfer.invalid");
    }
    if (!transferExpectation(state, transferObserved))
      throw new ReadinessError("transfer.pending");
    return true;
  }
  let observed;
  try {
    observed = await observeInvitation({
      users,
      uid: context.invitationUid,
      call,
    });
  } catch (error) {
    // The shared observer can throw; never forward its response-derived diagnostics.
    if (error instanceof ReadinessError) throw error;
    throw new ReadinessError("invitation.invalid");
  }
  if (!observed) return false;
  context.users[0].invitationId = observed.attendeeEventId;
  context.users[1].invitationId = observed.organizerEventId;
  context.invitationObserved = observed;
  // Do not overwrite a context rewritten by another fixture owner during observation.
  requireValue(
    (await privateFile(contextPath)) === original,
    "context.changed",
  );
  const temporary = join(
    runtimeDir,
    `.invitation-context-${randomUUID()}.json`,
  );
  const file = await open(temporary, "wx", 0o600);
  let renamed = false;
  try {
    await file.writeFile(`${JSON.stringify(context, null, 2)}\n`);
    await file.sync();
    await file.close();
    await rename(temporary, contextPath);
    renamed = true;
  } finally {
    await file.close();
    // Remove only this operation's incomplete private temporary file.
    if (!renamed) await unlink(temporary);
  }
  return true;
}

/** Requests share one in-flight observation/write; Docker owns bounded retrying. */
export function createInvitationReadyServer({
  runtimeDir = "/fixture",
  fetchImpl = fetch,
} = {}) {
  requireValue(
    typeof runtimeDir === "string" &&
      resolve(runtimeDir) === runtimeDir &&
      typeof fetchImpl === "function",
  );
  let pending;
  const server = createServer(async (request, response) => {
    if (request.method !== "GET" || request.url !== "/ready") {
      response.writeHead(404).end("not found\n");
      return;
    }
    pending ??= observeContext(runtimeDir, fetchImpl)
      .then((ready) => ({
        ready,
        reason: ready ? "ready" : "invitation.pending",
      }))
      .catch((error) => ({
        ready: false,
        reason:
          error instanceof ReadinessError && reasons.has(error.reason)
            ? error.reason
            : "probe.failed",
      }))
      .finally(() => {
        pending = undefined;
      });
    const { ready, reason } = await pending;
    response
      .writeHead(ready ? 200 : 503, {
        "content-type": "text/plain",
        "cache-control": "no-store",
      })
      .end(ready ? "ready\n" : `not ready: ${reason}\n`);
  });
  server.requestTimeout = 7000;
  server.headersTimeout = 7000;
  return server;
}

/** A single loopback request: no application-side retry or scheduling loop. */
export async function checkInvitationReady({ fetchImpl = fetch } = {}) {
  try {
    const response = await fetchImpl("http://127.0.0.1:8082/ready", {
      redirect: "error",
      signal: AbortSignal.timeout(7000),
    });
    let text = "";
    let bytes = 0;
    const decoder = new TextDecoder();
    for await (const chunk of response.body) {
      bytes += chunk.byteLength;
      if (bytes > 256) return { ready: false, reason: "check.failed" };
      text += decoder.decode(chunk, { stream: true });
    }
    text += decoder.decode();
    if (response.status === 200 && text === "ready\n")
      return { ready: true, reason: "ready" };
    const reason = /^not ready: ([a-z.]+)\n$/.exec(text)?.[1];
    return {
      ready: false,
      reason: reasons.has(reason) ? reason : "check.failed",
    };
  } catch {
    // Only enum reasons enter healthcheck output, never arbitrary loopback content.
    return { ready: false, reason: "check.failed" };
  }
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  if (process.argv[2] === "check") {
    const { ready, reason } = await checkInvitationReady();
    if (!ready) console.error(`Native invitation is not ready: ${reason}`);
    process.exitCode = ready ? 0 : 1;
  } else if (process.argv[2] === "serve") {
    try {
      const server = createInvitationReadyServer({
        runtimeDir: process.env.STARMIN_FIXTURE_RUNTIME_DIR ?? "/fixture",
      });
      server.on("error", () => {
        console.error("Invitation readiness server failed");
        process.exitCode = 1;
      });
      server.listen(8082, "127.0.0.1");
      for (const signal of ["SIGINT", "SIGTERM"])
        process.on(signal, () => {
          server.close();
          server.closeAllConnections();
        });
    } catch {
      console.error("Invalid invitation readiness configuration");
      process.exitCode = 1;
    }
  } else {
    console.error("Use invitation-ready.mjs serve or check");
    process.exitCode = 1;
  }
}
