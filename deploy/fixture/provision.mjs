#!/usr/bin/env node
/**
 * Native fixture provisioning through the Stalwart management API, run INSIDE the
 * fixture network by the `provisioner` Compose service.
 *
 * Native bootstrap semantics (verified in the pinned source):
 *   * Stalwart starts in bootstrap mode only when no `config.json` exists — the store is then
 *     ephemeral (`crates/store/src/build/registry.rs:112-114`, `crates/store/src/registry/local.rs:75-90`).
 *   * `x:Bootstrap/get` returns `notFound` and `x:Bootstrap/set` is refused once the registry is no
 *     longer in bootstrap mode (`crates/jmap/src/registry/mapping/bootstrap.rs:47-53, 80-84`).
 *   * Therefore provisioning never renders `config.json`: it starts with the file absent, discovers
 *     the singleton with `x:Bootstrap/get` (ids omitted), then `x:Bootstrap/set` sets the real
 *     PostgreSQL data store, and the server writes `config.json` itself into the writable mount.
 *
 * Only documented native surfaces are used: `x:Bootstrap/get`+`set`, `x:OidcProvider/set`,
 * `x:Account/set`, `POST /auth/register` (public `none`, S256), `x:Action/set` reload. Values are
 * read from the runtime env files and never printed.
 */
import { readFile, writeFile, mkdir } from "node:fs/promises";
import { dirname, join } from "node:path";

const here = dirname(new URL(import.meta.url).pathname);

function log(message) {
  console.log(message);
}

export async function envFile(path) {
  const text = await readFile(path, "utf8");
  const values = {};
  for (const line of text.split("\n")) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const separator = trimmed.indexOf("=");
    if (separator <= 0) continue;
    values[trimmed.slice(0, separator)] = trimmed.slice(separator + 1);
  }
  return values;
}

/** A JMAP call against `base` with an explicit credential; the credential is never logged. */
export async function jmap(
  base,
  auth,
  methodCalls,
  using = ["urn:ietf:params:jmap:core", "urn:stalwart:jmap"],
) {
  const headers = { "content-type": "application/json" };
  if (auth.basic)
    headers.authorization = `Basic ${Buffer.from(auth.basic).toString("base64")}`;
  else headers.authorization = `Bearer ${auth.bearer}`;
  const response = await fetch(new URL("/jmap/", base), {
    method: "POST",
    headers,
    body: JSON.stringify({ using, methodCalls }),
  });
  const body = await response.json().catch(() => null);
  if (!response.ok || !body)
    throw new Error(`JMAP call failed with HTTP ${response.status}`);
  const [tuple] = body.methodResponses ?? [];
  if (!tuple) throw new Error("JMAP response is missing methodResponses");
  if (tuple[0] === "error")
    throw new Error(`JMAP error: ${tuple[1]?.type ?? "unknown"}`);
  if (
    methodCalls.length !== 1 ||
    tuple[0] !== methodCalls[0][0] ||
    tuple[2] !== methodCalls[0][2] ||
    !tuple[1] ||
    typeof tuple[1] !== "object" ||
    Array.isArray(tuple[1])
  )
    throw new Error("JMAP response did not acknowledge the requested method");
  return tuple[1];
}

/**
 * Per-user native JMAP client: `call(user, method, args)` and
 * `upload(user, {contentType, data})`. Used by every fixture stage that acts as a user.
 */
export function nativePersonalClient(base) {
  const calendars = [
    "urn:ietf:params:jmap:core",
    "urn:ietf:params:jmap:calendars",
  ];
  const mail = ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"];
  const call = (user, method, args) =>
    jmap(
      base,
      { bearer: user.accessToken },
      [[method, args, "0"]],
      method.startsWith("Calendar") ? calendars : mail,
    );
  const upload = async (user, { contentType, data }) => {
    const session = await fetch(new URL("/jmap/session", base), {
      headers: { authorization: `Bearer ${user.accessToken}` },
    }).then((response) => response.json());
    const url = session.uploadUrl.replace(
      "{accountId}",
      encodeURIComponent(user.accountId),
    );
    const response = await fetch(url, {
      method: "POST",
      headers: {
        authorization: `Bearer ${user.accessToken}`,
        "content-type": contentType,
      },
      body: data,
    });
    if (!response.ok) throw new Error("native fixture upload failed");
    return response.json();
  };
  return { call, upload };
}

/**
 * One phased stage of the native calendar transfer proof, run as the provisioner service and
 * gated by the runtime's bounded Compose healthcheck waits. The seed stage proves import,
 * native export and the DST recurrence and issues the single scheduling REQUEST; the cancel
 * stage issues the single native CANCEL. Each stage persists the private expectation the
 * readiness healthcheck consumes. No stage polls and no mutation is retried.
 */
async function runCalendarTransferPhase(runtimeDir, base, stage) {
  const context = JSON.parse(
    await readFile(join(runtimeDir, "context.json"), "utf8"),
  );
  const users = [];
  for (const user of context.users) {
    const accessToken = (
      await readFile(join(runtimeDir, `${user.login}.bearer`), "utf8")
    ).trim();
    users.push({
      accountId: user.accountId,
      calendarId: user.calendarId,
      email: user.email,
      accessToken,
    });
  }
  const [attendee, organizer] = users;
  const { call, upload } = nativePersonalClient(base);
  const collection = (
    await readFile(join(runtimeDir, "calendar-collection"), "utf8")
  ).trim();
  const transfer = await import("./calendar-transfer.mjs");
  const statePath = join(runtimeDir, transfer.TRANSFER_STATE_FILE);
  const persist = (state) =>
    writeFile(statePath, `${JSON.stringify(state, null, 2)}\n`, {
      mode: 0o600,
    });

  if (stage === "seed") {
    log(
      "provisioning: proving native calendar import, export and DST recurrence",
    );
    const checks = await transfer.runImportedEventChecks({
      owner: organizer,
      call,
      upload,
      fetchImpl: fetch,
      calendarUrl: collection,
    });
    log(
      `provisioning: native calendar import/export proven ${JSON.stringify(transfer.protocolReport(checks))}`,
    );
    const request = await transfer.seedSchedulingRequest({
      organizer,
      attendee,
      fetchImpl: fetch,
      calendarUrl: collection,
    });
    await persist({
      uid: request.uid,
      eventUrl: request.eventUrl,
      expect: "pending",
    });
    log("provisioning: native scheduling REQUEST seeded once");
    return;
  }
  if (stage === "cancel") {
    const state = transfer.parseTransferState(
      await readFile(statePath, "utf8"),
    );
    await transfer.cancelSchedulingRequest({
      organizer,
      fetchImpl: fetch,
      eventUrl: state.eventUrl,
    });
    await persist({
      uid: state.uid,
      eventUrl: state.eventUrl,
      expect: "cancelled",
    });
    log("provisioning: native scheduling CANCEL issued once");
    return;
  }
  throw new Error("unknown native calendar transfer stage");
}

/** Discover the actual Bootstrap singleton id (ids omitted), then write the PostgreSQL datastore. */
export async function writeBootstrap(base, admin, summary) {
  const discovered = await jmap(base, admin, [
    ["x:Bootstrap/get", { ids: null }, "0"],
  ]);
  if (discovered?.list?.length !== 1 || discovered.list[0]?.id !== "singleton")
    throw new Error("Native bootstrap singleton discovery was not confirmed");
  const singleton = discovered.list[0].id;
  const datastore = {
    "@type": "PostgreSql",
    host: "postgres",
    port: 5432,
    database: summary.database.name,
    authUsername: summary.database.user,
    authSecret: {
      "@type": "EnvironmentVariable",
      variableName: "STARMIN_FIXTURE_DB_PASSWORD",
    },
    useTls: false,
  };
  const set = await jmap(base, admin, [
    [
      "x:Bootstrap/set",
      {
        update: {
          [singleton]: {
            defaultHostname: summary.hostname,
            defaultDomain: summary.domain,
            requestTlsCertificate: false,
            generateDkimKeys: false,
            dnsServer: { "@type": "Manual" },
            directory: { "@type": "Internal" },
            dataStore: datastore,
          },
        },
      },
      "0",
    ],
  ]);
  if (!Object.hasOwn(set?.updated ?? {}, singleton))
    throw new Error("Native bootstrap update was not confirmed");
  const updated = set.updated[singleton];
  if (!permanentAdmin(updated))
    throw new Error(
      "Native bootstrap administrator creation was not confirmed",
    );
  return { singleton, updated };
}

function permanentAdmin(updated) {
  const username = updated?.username;
  const secret = updated?.secret;
  if (
    typeof username === "string" &&
    username.length > 0 &&
    typeof secret === "string" &&
    secret.length > 0
  )
    return { username, secret };
  return null;
}

/**
 * Idempotent account creation: reuse the existing native account when the fixture already created
 * one with the same name and User role in this domain; otherwise create it. Never touches an
 * account that does not match the fixture's own configured generic identity.
 */
export async function createUser(base, admin, domainId, name, password) {
  const existing = await jmap(base, admin, [
    [
      "x:Account/get",
      { ids: null, properties: ["id", "@type", "name", "domainId", "roles"] },
      "0",
    ],
  ]);
  if (!Array.isArray(existing?.list))
    throw new Error("Native fixture account discovery was not confirmed");
  const matches = existing.list.filter(
    (account) => account.name === name && account.domainId === domainId,
  );
  if (matches.length > 1)
    throw new Error("Native fixture account identity is ambiguous");
  if (matches.length) {
    const account = matches[0];
    if (
      account["@type"] !== "User" ||
      account.roles?.["@type"] !== "User" ||
      typeof account.id !== "string" ||
      !account.id
    )
      throw new Error(
        "Existing native fixture account is not the expected user",
      );
    return account.id;
  }

  const response = await jmap(base, admin, [
    [
      "x:Account/set",
      {
        create: {
          account: {
            "@type": "User",
            name,
            domainId,
            credentials: { 0: { "@type": "Password", secret: password } },
            memberGroupIds: {},
            roles: { "@type": "User" },
            permissions: { "@type": "Inherit" },
            quotas: {},
            aliases: {},
            encryptionAtRest: { "@type": "Disabled" },
          },
        },
      },
      "0",
    ],
  ]);
  const created = response?.created?.account;
  if (typeof created?.id !== "string" || !created.id)
    throw new Error(`creating ${name} was not confirmed`);
  return created.id;
}

/** Register the fixture's public HTTPS callback through the administrative registry. */
export async function ensureClient(
  runtimeDir,
  base,
  redirectUri,
  clientName,
  adminAuth,
) {
  const clientId = "starmin-fixture-webmail";
  const properties = ["id", "clientId", "redirectUris", "grantTypes", "scopes"];
  const discover = async () => {
    const response = await jmap(base, adminAuth, [
      ["x:OAuthClient/get", { ids: null, properties }, "0"],
    ]);
    if (!Array.isArray(response?.list))
      throw new Error("Native OAuth client discovery was not confirmed");
    const matches = response.list.filter(
      (client) => client.clientId === clientId,
    );
    if (matches.length > 1)
      throw new Error("Native OAuth client identity is ambiguous");
    return matches[0];
  };
  let client = await discover();
  if (!client) {
    const response = await jmap(base, adminAuth, [
      [
        "x:OAuthClient/set",
        {
          create: {
            fixture: {
              clientId,
              description: clientName,
              redirectUris: { [redirectUri]: true },
              grantTypes: { authorizationCode: true, refreshToken: true },
              scopes: { mail: true, contacts: true, calendars: true },
            },
          },
        },
        "0",
      ],
    ]);
    if (!response?.created?.fixture?.id) {
      const type = response?.notCreated?.fixture?.type;
      const known = [
        "invalidProperties",
        "forbidden",
        "alreadyExists",
        "notFound",
        "validationFailed",
        "primaryKeyViolation",
        "invalidForeignKey",
        "overQuota",
        "rateLimit",
        "singleton",
      ];
      const state = response?.notCreated?.fixture
        ? "notCreated"
        : response?.created?.fixture
          ? "createdWithoutId"
          : "missingResult";
      const props = response?.notCreated?.fixture?.properties;
      const fields = [
        "clientId",
        "description",
        "redirectUris",
        "grantTypes",
        "scopes",
      ].filter((field) => Array.isArray(props) && props.includes(field));
      throw new Error(
        `Native OAuth client creation was not confirmed (${state}${known.includes(type) ? `, ${type}` : ""}${fields.length ? `, ${fields.join(",")}` : ""})`,
      );
    }
    client = await discover();
  }
  const values = (field) =>
    Object.keys(field ?? {}).filter((key) => field[key] === true);
  if (
    !client?.id ||
    client.clientId !== clientId ||
    values(client.redirectUris).length !== 1 ||
    values(client.redirectUris)[0] !== redirectUri ||
    !["authorizationCode", "refreshToken"].every((grant) =>
      values(client.grantTypes).includes(grant),
    ) ||
    !["mail", "contacts", "calendars"].every((scope) =>
      values(client.scopes).includes(scope),
    )
  ) {
    throw new Error("Native OAuth client readback was not confirmed");
  }
  await writeFile(
    join(runtimeDir, "client.json"),
    `${JSON.stringify({ clientId, redirectUri, clientName }, null, 2)}\n`,
    { mode: 0o600 },
  );
  log("provisioning: native registered public OAuth client readback confirmed");
  return clientId;
}

/** Finite HTTP budgets for the full native integration workload.
 * Repeated cold logins share a fixture IP; pagination, bulk operations and native
 * verification share two principals. Permissions and concurrency limits are
 * untouched. The existing TLS reload activates these settings before acceptance.
 */
export async function configureFixtureHttp(base, admin) {
  const rates = {
    rateLimitAnonymous: { count: 1000, period: 60000 },
    rateLimitAuthenticated: { count: 5000, period: 60000 },
    clientIpSource: "peer",
  };
  const update = await jmap(base, admin, [
    ["x:Http/set", { update: { singleton: rates } }, "0"],
  ]);
  if (!Object.hasOwn(update?.updated ?? {}, "singleton")) {
    throw new Error("Fixture HTTP budget update was not confirmed");
  }
  const read = await jmap(base, admin, [
    [
      "x:Http/get",
      { ids: ["singleton"], properties: ["id", ...Object.keys(rates)] },
      "0",
    ],
  ]);
  if (
    read?.list?.length !== 1 ||
    read.list[0].id !== "singleton" ||
    read.list[0].clientIpSource !== rates.clientIpSource ||
    Object.entries(rates)
      .filter(([key]) => key !== "clientIpSource")
      .some(
        ([key, rate]) =>
          read.list[0][key]?.count !== rate.count ||
          read.list[0][key]?.period !== rate.period,
      )
  ) {
    throw new Error("Fixture HTTP budget readback was not confirmed");
  }
}

/** Disable remote OAuth client metadata documents and confirm native readback. */
export async function configureFixtureOidc(base, admin) {
  const oidc = await jmap(base, admin, [
    [
      "x:OidcProvider/set",
      { update: { singleton: { clientMetadataDocuments: "disabled" } } },
      "0",
    ],
  ]);
  if (!Object.hasOwn(oidc?.updated ?? {}, "singleton"))
    throw new Error("Native OAuth metadata policy update was not confirmed");
  const oidcRead = await jmap(base, admin, [
    [
      "x:OidcProvider/get",
      { ids: ["singleton"], properties: ["id", "clientMetadataDocuments"] },
      "0",
    ],
  ]);
  if (
    oidcRead?.list?.length !== 1 ||
    oidcRead.list[0].id !== "singleton" ||
    oidcRead.list[0].clientMetadataDocuments !== "disabled"
  )
    throw new Error("Native OAuth metadata policy readback was not confirmed");
}

export async function main() {
  const runtimeDir = process.env.STARMIN_FIXTURE_RUNTIME_DIR;
  if (!runtimeDir) throw new Error("STARMIN_FIXTURE_RUNTIME_DIR is required");
  const summary = JSON.parse(
    await readFile(join(runtimeDir, "fixture.json"), "utf8"),
  );
  const environment = await envFile(join(runtimeDir, "stalwart.env"));
  const recovery = environment.STALWART_RECOVERY_ADMIN ?? "";
  if (recovery.indexOf(":") <= 0)
    throw new Error("the recovery administrator value is missing");
  const admin = { basic: recovery };
  const phase = process.env.STARMIN_FIXTURE_PHASE ?? "bootstrap";

  const recoveryBase =
    process.env.STARMIN_FIXTURE_RECOVERY_BASE ?? "http://stalwart:8080";
  const base =
    process.env.STARMIN_FIXTURE_NATIVE_ORIGIN ?? summary.nativeOrigin;

  // Phased native calendar transfer stages run as this same service, driven by the runtime's
  // bounded Compose healthcheck waits between them. They never poll here.
  const transferStage = process.env.STARMIN_FIXTURE_TRANSFER_PHASE;
  if (transferStage) {
    await runCalendarTransferPhase(runtimeDir, base, transferStage);
    return;
  }

  let permanent = null;
  if (phase === "bootstrap") {
    log("provisioning: writing the native bootstrap datastore (PostgreSQL)");
    const { updated } = await writeBootstrap(recoveryBase, admin, summary);
    permanent = permanentAdmin(updated);
    await writeFile(
      join(runtimeDir, "permanent-admin.json"),
      `${JSON.stringify(permanent, null, 2)}\n`,
      { mode: 0o600 },
    );
    log(
      "provisioning: bootstrap datastore written; the runner restarts Stalwart next",
    );
    return;
  }

  // Normal mode starts on the internal plain-HTTP recovery listener; install the real TLS
  // certificate there BEFORE any HTTPS fetch, then continue over the native HTTPS origin.
  const internalBase =
    process.env.STARMIN_FIXTURE_RECOVERY_BASE ?? "http://stalwart:8080";
  permanent = JSON.parse(
    await readFile(join(runtimeDir, "permanent-admin.json"), "utf8").catch(
      () => "null",
    ),
  );
  if (!permanentAdmin(permanent))
    throw new Error("Native fixture administrator identity was not confirmed");
  const adminAuth = { basic: `${permanent.username}:${permanent.secret}` };

  log(
    "provisioning: disabling DNS-dependent spam lookups for the isolated network",
  );
  // The internal network has no DNS, so a Pyzor lookup fails and blocks ReloadSettings. Singleton
  // enumeration returns an empty list here, so the canonical singleton id is used explicitly.
  const pyzor = await jmap(internalBase, adminAuth, [
    ["x:SpamPyzor/set", { update: { singleton: { enable: false } } }, "0"],
  ]);
  if (!Object.hasOwn(pyzor?.updated ?? {}, "singleton"))
    throw new Error("Native fixture spam lookup update was not confirmed");

  log("provisioning: setting the finite full-suite HTTP fixture budgets");
  await configureFixtureHttp(internalBase, adminAuth);

  log(
    "provisioning: installing the fixture TLS certificate into the native store",
  );
  const { configureNativeTls } = await import("./tls.mjs");
  await configureNativeTls({
    call: (method, args) =>
      jmap(internalBase, adminAuth, [[method, args, "0"]]),
    certFile: join(runtimeDir, "certs", "server.crt"),
    keyFile: join(runtimeDir, "certs", "server.key"),
  });

  log("provisioning: creating the two generic mail users");
  const domains = await jmap(base, adminAuth, [
    ["x:Domain/get", { ids: null }, "0"],
  ]);
  const matchingDomains = domains?.list?.filter(
    (domain) => domain.name === summary.domain,
  );
  if (matchingDomains?.length !== 1 || !matchingDomains[0]?.id)
    throw new Error("the default domain identity was not confirmed");
  const domainObject = matchingDomains[0];
  const user1 = await createUser(
    base,
    adminAuth,
    domainObject.id,
    "user1",
    environment.STARMIN_FIXTURE_USER1_PASSWORD,
  );
  const user2 = await createUser(
    base,
    adminAuth,
    domainObject.id,
    "user2",
    environment.STARMIN_FIXTURE_USER2_PASSWORD,
  );

  // Public dynamic registration rejects HTTPS callbacks; the administrator registers this client.
  log("provisioning: registering the public OAuth client");
  const callbackOrigin = summary.userOrigin;
  const clientId = await ensureClient(
    runtimeDir,
    base,
    `${callbackOrigin}/api/v1/auth/sso/callback`,
    "starmin webmail",
    adminAuth,
  );

  log("provisioning: disabling remote OAuth client metadata documents");
  await configureFixtureOidc(base, adminAuth);

  // The application database is created by the controller (it has the docker CLI); here only the
  // password file the candidate reads is written.
  await mkdir(join(runtimeDir, "secrets"), { recursive: true, mode: 0o700 });
  await writeFile(
    "/fixture/secrets/db_password",
    `${environment.STARMIN_FIXTURE_DB_PASSWORD}\n`,
    {
      mode: 0o600,
    },
  );
  // The candidate's own service-account password and a 32-byte session key (fixture-private).
  const { randomBytes } = await import("node:crypto");
  await writeFile(
    "/fixture/secrets/stalwart_password",
    `${environment.STALWART_RECOVERY_ADMIN.split(":").slice(1).join(":")}\n`,
    { mode: 0o600 },
  );
  await writeFile("/fixture/secrets/user_token_key", randomBytes(32), {
    mode: 0o600,
  });

  // Capture-only routing: the fixture relays mail only to the sink's SMTP port; nothing external.
  log("provisioning: configuring the capture-only SMTP relay");
  await configureSinkRelay(base, adminAuth);

  // User-owned native access tokens persist the seeded resources, never the administrator.
  log(
    "provisioning: seeding user resources with their own native OAuth tokens",
  );
  // Native scheduling intentionally skips past meetings. Use the next UTC day so
  // every browser scenario remains schedulable even when CI starts late today.
  const seedDate = new Date(Date.now() + 86_400_000).toISOString().slice(0, 10);
  const redirectUri = `${callbackOrigin}/api/v1/auth/sso/callback`;
  await writeFile(
    join(runtimeDir, "user1.password"),
    `${environment.STARMIN_FIXTURE_USER1_PASSWORD}\n`,
    { mode: 0o600 },
  );
  await writeFile(
    join(runtimeDir, "user2.password"),
    `${environment.STARMIN_FIXTURE_USER2_PASSWORD}\n`,
    { mode: 0o600 },
  );
  const user1Seed = await seedUser(base, "user1", seedDate, redirectUri, user1);
  const user2Seed = await seedUser(base, "user2", seedDate, redirectUri, user2);

  // Native messages and an organizer-owned invitation, seeded as the users themselves.
  log(
    "provisioning: seeding native messages and an organizer-owned invitation",
  );
  const { seedMessagesAndInvitation } = await import("./messages.mjs");
  const { call, upload } = nativePersonalClient(base);
  const seeded = await seedMessagesAndInvitation({
    nativeOrigin: base,
    users: [user1Seed, user2Seed],
    seedDate,
    call,
    upload,
  });
  // The organizer's default CalDAV collection, persisted for the phased transfer stages so
  // they never re-run DAV discovery.
  await writeFile(
    join(runtimeDir, "calendar-collection"),
    `${new URL(".", seeded.invitation.eventUrl).href}\n`,
    { mode: 0o600 },
  );

  // Prove the native VTODO (JSCalendar Task) contract with each principal's own bearer:
  // upload, parse, set, read back, foreign isolation and cleanup. This exercises the exact
  // native protocol the client does not yet wrap; it is not a client Task API.
  log(
    "provisioning: proving the native VTODO task protocol with the users' own tokens",
  );
  const { runCalendarTaskProtocol, protocolReport } =
    await import("./calendar-tasks.mjs");
  const taskProtocol = await runCalendarTaskProtocol({
    owner: user1Seed,
    stranger: user2Seed,
    call,
    upload,
  });
  log(
    `provisioning: native task protocol proven ${JSON.stringify(protocolReport(taskProtocol))}`,
  );
  const context = {
    hostname: summary.hostname,
    domain: summary.domain,
    origins: {
      native: summary.nativeOrigin,
      user: summary.userOrigin,
      admin: summary.adminOrigin,
      sink: summary.sinkUrl,
    },
    aliases: summary.aliases,
    caFile: join(runtimeDir, "certs", "ca.crt"),
    clientId,
    seedDate,
    invitationUid: seeded.invitation.uid,
    users: [
      {
        login: "user1",
        email: user1Seed.email,
        accountId: user1,
        passwordFile: join(runtimeDir, "user1.password"),
        nativeOwnBearerFile: join(runtimeDir, "user1.bearer"),
        messageId:
          seeded.messages.find((item) => item.accountId === user1)?.messageId ??
          null,
        mailboxIds: user1Seed.mailboxIds,
        contactId: user1Seed.contactId,
        calendarId: user1Seed.calendarId,
        eventId: user1Seed.eventId,
        invitationId: null,
      },
      {
        login: "user2",
        email: user2Seed.email,
        accountId: user2,
        passwordFile: join(runtimeDir, "user2.password"),
        nativeOwnBearerFile: join(runtimeDir, "user2.bearer"),
        messageId:
          seeded.messages.find((item) => item.accountId === user2)?.messageId ??
          null,
        mailboxIds: user2Seed.mailboxIds,
        contactId: user2Seed.contactId,
        calendarId: user2Seed.calendarId,
        eventId: user2Seed.eventId,
        invitationId: null,
      },
    ],
    permanentAdmin: permanent ? { username: permanent.username } : null,
  };
  await writeFile(
    join(runtimeDir, "user1.password"),
    `${environment.STARMIN_FIXTURE_USER1_PASSWORD}\n`,
    { mode: 0o600 },
  );
  await writeFile(
    join(runtimeDir, "user2.password"),
    `${environment.STARMIN_FIXTURE_USER2_PASSWORD}\n`,
    { mode: 0o600 },
  );
  // The protected context the browser worker consumes: names and ids, credential paths only.
  await writeFile(
    join(runtimeDir, "context.json"),
    `${JSON.stringify(context, null, 2)}\n`,
    { mode: 0o600 },
  );
  log(
    "provisioning: complete (credentials remain only in the owner-only runtime files)",
  );
}

/** Create the application database and role via psql inside the PostgreSQL container. */
async function createStarminDatabase(environment) {
  const { execFileSync } = await import("node:child_process");
  const password = environment.STARMIN_FIXTURE_DB_PASSWORD;
  const sql = [
    `DO $$ BEGIN IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'starmin') THEN CREATE ROLE starmin LOGIN PASSWORD '${password}'; END IF; END $$;`,
    `SELECT 'CREATE DATABASE starmin OWNER starmin' WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'starmin')\\gexec`,
  ].join("\n");
  const project = process.env.STARMIN_FIXTURE_PROJECT;
  execFileSync(
    "docker",
    [
      "compose",
      "-p",
      project,
      "exec",
      "-T",
      "-e",
      `PGPASSWORD=${password}`,
      "postgres",
      "psql",
      "-U",
      "stalwart",
      "-d",
      "stalwart",
      "-v",
      "ON_ERROR_STOP=1",
      "-c",
      sql,
    ],
    { stdio: "ignore" },
  );
  await writeFile("/fixture/secrets/db_password", `${password}\n`, {
    mode: 0o600,
  });
}

/**
 * Capture-only routing: add one relay MtaRoute pointing at the sink's SMTP port and remove MX
 * routing, so no message can leave the isolated network. The sink container answers SMTP on 1025
 * (the pinned image's 8025 is only its read-only web UI).
 */
export async function configureSinkRelay(
  base,
  admin,
  sinkHost = "sink",
  sinkPort = 1025,
) {
  if (sinkHost !== "sink" || sinkPort !== 1025)
    throw new Error("Capture-only relay requires the fixture sink");
  const routes = await jmap(base, admin, [
    [
      "x:MtaRoute/get",
      {
        ids: null,
        properties: [
          "id",
          "name",
          "@type",
          "host",
          "port",
          "protocol",
          "implicitTls",
        ],
      },
      "0",
    ],
  ]);
  if (!Array.isArray(routes?.list))
    throw new Error("Native route discovery was not confirmed");
  const matching = routes.list.filter((route) => route.name === "fixture-sink");
  if (
    matching.length > 1 ||
    (matching.length &&
      (matching[0]["@type"] !== "Relay" ||
        matching[0].host !== sinkHost ||
        matching[0].port !== sinkPort ||
        matching[0].protocol !== "smtp" ||
        matching[0].implicitTls !== false))
  )
    throw new Error(
      "Existing capture-only relay does not match the fixture target",
    );
  const existing = matching[0];
  if (!existing) {
    const created = await jmap(base, admin, [
      [
        "x:MtaRoute/set",
        {
          create: {
            fixtureSink: {
              "@type": "Relay",
              name: "fixture-sink",
              host: sinkHost,
              port: sinkPort,
              protocol: "smtp",
              implicitTls: false,
              allowInvalidCerts: false,
            },
          },
        },
        "0",
      ],
    ]);
    if (!created?.created?.fixtureSink?.id) {
      throw new Error("the capture-only relay route was not created");
    }
  }
  // No MX route may remain, so an external recipient cannot be resolved.
  const mx = (routes?.list ?? []).filter((route) => route["@type"] === "Mx");
  if (mx.length > 0) {
    const removed = await jmap(base, admin, [
      ["x:MtaRoute/set", { destroy: mx.map((route) => route.id) }, "0"],
    ]);
    if (mx.some((route) => !removed?.destroyed?.includes(route.id)))
      throw new Error("Capture-only MX route removal was not confirmed");
  }
  // Creating a named relay does not select it: the native default still chooses
  // 'mx' for external recipients. Keep local delivery and select only our sink.
  const strategy = await jmap(base, admin, [
    [
      "x:MtaOutboundStrategy/set",
      {
        update: {
          singleton: {
            route: {
              match: {
                0: { if: "is_local_domain(rcpt_domain)", then: "'local'" },
              },
              else: "'fixture-sink'",
            },
          },
        },
      },
      "0",
    ],
  ]);
  if (!Object.hasOwn(strategy?.updated ?? {}, "singleton"))
    throw new Error("Capture-only outbound strategy update was not confirmed");
  const reload = await jmap(base, admin, [
    [
      "x:Action/set",
      {
        create: { reload: { "@type": "ReloadSettings" } },
      },
      "0",
    ],
  ]);
  if (!Object.hasOwn(reload?.created ?? {}, "reload"))
    throw new Error("Capture-only route reload was not confirmed");
}

/**
 * Seed one contact and one calendar event with the user's OWN bearer token, so the resources are
 * natively owned by that principal (never the administrator, never impersonation). Returns the
 * ids the browser worker needs; a missing bearer or resource is an error, not a silent skip.
 */
export async function seedUser(
  base,
  user,
  seedDate,
  redirectUri,
  expectedAccountId,
) {
  const accountName = user;

  const session = await authenticateUser(
    base,
    process.env.STARMIN_FIXTURE_RUNTIME_DIR,
    accountName,
    redirectUri,
    expectedAccountId,
  );
  const auth = { bearer: session.accessToken };
  await writeFile(
    join(process.env.STARMIN_FIXTURE_RUNTIME_DIR, `${user}.bearer`),
    `${session.accessToken}\n`,
    { mode: 0o600 },
  );
  const accountId = session.accountId;
  if (!accountId)
    throw new Error(
      `native OAuth did not resolve a primary account for ${user}`,
    );
  const userJmap = (method, args, using) =>
    jmap(base, auth, [[method, { accountId, ...args }, "0"]], using);

  const mailboxes =
    (
      await userJmap(
        "Mailbox/get",
        { ids: null, properties: ["id", "role", "name"] },
        ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"],
      )
    )?.list ?? [];
  const inbox = mailboxes.find((box) => box.role === "inbox")?.id;
  const sent = mailboxes.find((box) => box.role === "sent")?.id;
  if (!inbox || !sent)
    throw new Error(`native mailbox roles are missing for ${user}`);

  const contacts = await userJmap(
    "AddressBook/get",
    { ids: null, properties: ["id", "name"] },
    ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:contacts"],
  );
  const bookId = contacts?.list?.[0]?.id;
  if (!bookId) throw new Error(`no native address book for ${user}`);
  const contact = await userJmap(
    "ContactCard/set",
    {
      create: {
        card: {
          "@type": "Card",
          version: "1.0",
          kind: "individual",
          addressBookIds: { [bookId]: true },
          name: {
            full: "Fixture Contact",
            components: [
              { kind: "given", value: "Fixture" },
              { kind: "surname", value: "Contact" },
            ],
          },
          emails: { one: { address: `contact-${user}@example.com` } },
        },
      },
    },
    ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:contacts"],
  );
  const contactId = contact?.created?.card?.id;
  if (!contactId)
    throw new Error(`contact seeding was not confirmed for ${user}`);

  const calendars = await userJmap(
    "Calendar/get",
    { ids: null, properties: ["id", "name"] },
    ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:calendars"],
  );
  const calendarId = calendars?.list?.[0]?.id;
  if (!calendarId) throw new Error(`no native calendar for ${user}`);
  const event = await userJmap(
    "CalendarEvent/set",
    {
      create: {
        fixture: {
          "@type": "Event",
          uid: `fixture-event-${user}@example.com`,
          calendarIds: { [calendarId]: true },
          title: "Fixture Event",
          start: `${seedDate}T10:00:00`,
          duration: "PT1H",
          timeZone: "Etc/UTC",
        },
      },
    },
    ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:calendars"],
  );
  const eventId = event?.created?.fixture?.id;
  if (!eventId)
    throw new Error(`calendar event seeding was not confirmed for ${user}`);

  return {
    accountId,
    email: session.email,
    accessToken: session.accessToken,
    contactId,
    calendarId,
    eventId,
    invitationId: null,
    messageId: null,
    mailboxIds: { inbox, sent },
  };
}

/**
 * Authenticate a fixture user with real native OAuth (authorization code + S256 PKCE) through the
 * AUTH worker's helper. The private HTTP administrator setup above is a different authority and
 * keeps Basic; every user resource call below must use this real native access token.
 */
async function authenticateUser(
  base,
  runtimeDir,
  accountName,
  redirectUri,
  expectedAccountId,
) {
  const { authenticateFixtureUser } = await import("./user-auth.mjs");
  const client = JSON.parse(
    await readFile(join(runtimeDir, "client.json"), "utf8"),
  );
  const login = accountName;
  const password = (
    await readFile(join(runtimeDir, `${accountName}.password`), "utf8")
  ).trim();
  const result = await authenticateFixtureUser({
    nativeOrigin: base,
    clientId: client.clientId,
    redirectUri,
    login,
    password,
    expectedAccountId,
  });
  if (!result?.accessToken)
    throw new Error("native OAuth did not return an access token");
  return result;
}

if (
  process.argv[1] &&
  import.meta.url === new URL(`file://${process.argv[1]}`).href
) {
  main().catch((error) => {
    console.error(`provision failed: ${error.message}`);
    process.exitCode = 1;
  });
}
