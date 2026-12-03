#!/usr/bin/env node
/**
 * Isolated native acceptance fixture controller.
 *
 * Owns the complete lifecycle with one bounded startup wait:
 *   {bootstrap}  render runtime files (unique dir, generated secrets, local CA, config.json);
 *   {verify}     confirm every image is the pinned `name@sha256:<digest>` before start;
 *   {up}         `docker compose up -d --wait --wait-timeout` (built-in healthcheck wait);
 *   {provision}  `provision.mjs` (x:Bootstrap, OIDC, users, public client);
 *   {context}    write the protected context file the browser worker consumes;
 *   {down}       `docker compose down -v` for this project only.
 *
 * Services use only the internal Compose network. Private material lives only in owner-only
 * runtime files; inherited production configuration never enters the fixture environment.
 */
import { spawn } from "node:child_process";
import {
  mkdir,
  writeFile,
  chmod,
  readFile,
  lstat,
  realpath,
  readdir,
  open,
} from "node:fs/promises";
import { existsSync, constants } from "node:fs";
import { createHash, randomBytes } from "node:crypto";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { nativeSource, nativeImageLabels } from "../stalwart/source.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..");
const composeFile = join(repo, "deploy", "compose.fixture.yaml");

/** All mounted fixture services share the controller's nonroot identity. Root drops to 1000. */
export function fixtureIdentity(
  uid = process.getuid(),
  gid = process.getgid(),
) {
  if (
    ![uid, gid].every(
      (id) => Number.isInteger(id) && id >= 0 && id < 2 ** 31,
    ) ||
    (uid !== 0 && gid === 0)
  )
    throw new Error("Fixture identity must use valid nonroot UID/GID values");
  return uid === 0 ? { uid: 1000, gid: 1000 } : { uid, gid };
}

export function isFixtureOwned(info) {
  const owner = fixtureIdentity();
  return info.uid === owner.uid && info.gid === owner.gid;
}

/** Adopt only explicitly generated assets inside the freshly reserved runtime, never a tree walk. */
async function ownGenerated(path, dir, mode) {
  const owner = fixtureIdentity();
  if (
    resolve(path) !== path ||
    !(path === dir || path.startsWith(`${dir}/`)) ||
    (await realpath(dir)) !== dir ||
    (await realpath(path)) !== path
  )
    throw new Error(
      "Fixture ownership changes must remain inside the canonical runtime",
    );
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW);
  try {
    const info = await file.stat();
    if (
      (!info.isFile() && !info.isDirectory()) ||
      ![process.getuid(), owner.uid].includes(info.uid)
    )
      throw new Error("Fixture refuses foreign asset ownership");
    await file.chmod(mode);
    if (!isFixtureOwned(info)) {
      if (process.getuid() !== 0)
        throw new Error(
          "Only the root controller can transfer fresh assets to the fixture identity",
        );
      await file.chown(owner.uid, owner.gid);
    }
  } finally {
    await file.close();
  }
}

export const DEFAULTS = Object.freeze({
  stalwartImage: nativeSource.fixtureImage,
  postgresImage:
    "postgres@sha256:86c951e05bf56c93d95d397747fb8820ac76cc3bedb78f43abd83eedbe3666ae",
  sinkImage:
    "axllent/mailpit@sha256:c96991d9bef73594c246d89ca81411d4e916f03e76a7d2d72fa2ab5dd3c9ce24",
  nodeImage:
    "node@sha256:715e55e4b84e4bb0ff48e49b398a848f08e55daed8eb6a0ea1839ae53bc57583",
  hostname: "mail.example.com",
});
const plumbingKeys = [
  "PATH",
  "HOME",
  "TMPDIR",
  "LANG",
  "LC_ALL",
  "SYSTEMROOT",
  "DOCKER_HOST",
  "DOCKER_CONTEXT",
  "DOCKER_CONFIG",
  "DOCKER_TLS_VERIFY",
  "DOCKER_CERT_PATH",
  "DOCKER_TLS_CERTDIR",
  "BUILDKIT_PROGRESS",
];

export function plumbingEnvironment(settings = process.env) {
  return Object.fromEntries(
    plumbingKeys
      .filter((key) => settings[key] !== undefined)
      .map((key) => [key, settings[key]]),
  );
}

export function env(name, fallback) {
  const value = process.env[name];
  return value === undefined || value === "" ? fallback : value;
}

export function runtimeDir() {
  const configured = process.env.STARMIN_FIXTURE_RUNTIME_DIR;
  if (configured) return resolve(configured);
  const stamp = new Date().toISOString().slice(0, 10).replaceAll("-", "");
  return `/data/artifacts/starmin-native-fixture-${stamp}-${Date.now().toString(36)}`;
}

export function projectName(dir) {
  return `starmin-native-${createHash("sha1").update(dir).digest("hex").slice(0, 10)}`;
}

export async function assertFreshRuntime(dir) {
  fixtureIdentity();
  if (resolve(dir) !== dir || dir === "/" || dir === repo) {
    throw new Error("Fixture runtime must be a dedicated absolute directory");
  }
  for (const name of [
    "fixture.json",
    "config.json",
    "etc",
    "certs",
    "postgres.env",
    "stalwart.env",
  ]) {
    const entry = await lstat(join(dir, name)).catch((error) => {
      if (error.code === "ENOENT") return null;
      throw new Error("Cannot inspect fixture runtime state");
    });
    if (entry)
      throw new Error("Fresh bootstrap refuses existing fixture state");
  }
  if (existsSync(dir) && (await realpath(dir)) !== dir) {
    throw new Error("Fixture runtime must not use symlink directories");
  }
  let ancestor = dir;
  while (!existsSync(ancestor)) ancestor = dirname(ancestor);
  if ((await realpath(ancestor)) !== ancestor)
    throw new Error("Fixture runtime must not use symlink directories");
  if (existsSync(dir)) {
    const info = await lstat(dir);
    if (
      !info.isDirectory() ||
      ![process.getuid(), fixtureIdentity().uid].includes(info.uid)
    )
      throw new Error(
        "Fresh fixture directory must belong to its controller or fixture identity",
      );
    if ((await readdir(dir)).length)
      throw new Error("Fresh bootstrap refuses existing fixture state");
  }
}

export function fixtureAcceptance(settings = process.env) {
  const mode = settings.STARMIN_NATIVE_MODE ?? "stock";
  if (
    mode !== "stock" ||
    settings.STARMIN_APP_IMAGE ||
    settings.STARMIN_NATIVE_IMAGE
  ) {
    throw new Error(
      "Fixture requires the pinned official native image and pipeline artifacts",
    );
  }
  return Object.freeze({ mode });
}

export function validateAcceptance(acceptance) {
  const canonical = fixtureAcceptance({
    STARMIN_NATIVE_MODE: acceptance?.mode,
  });
  if (
    !acceptance ||
    Object.keys(acceptance).length !== Object.keys(canonical).length ||
    !Object.entries(canonical).every(
      ([key, value]) => acceptance[key] === value,
    )
  ) {
    throw new Error("Fixture acceptance identity must be canonical");
  }
  return canonical;
}

export function validateSummary(summary, dir) {
  const acceptance = validateAcceptance(summary?.acceptance);
  const expected = {
    dir,
    identity: fixtureIdentity(),
    etcDir: join(dir, "etc"),
    project: projectName(dir),
    hostname: DEFAULTS.hostname,
    domain: "example.com",
    adminUser: "fixture-admin",
    nativeOrigin: "https://mail.example.com",
    userOrigin: "https://webmail.example.com",
    adminOrigin: "https://admin.example.com",
    sinkUrl: "http://sink:8025",
    aliases: {
      native: "mail.example.com",
      user: "webmail.example.com",
      admin: "admin.example.com",
    },
    users: { user1: "user1@mail.example.com", user2: "user2@mail.example.com" },
    database: { name: "stalwart", user: "stalwart", application: "starmin" },
    certificates: {
      caCrt: join(dir, "certs", "ca.crt"),
      serverCrt: join(dir, "certs", "server.crt"),
      serverKey: join(dir, "certs", "server.key"),
    },
    acceptance,
    images: fixtureImages(acceptance),
  };
  const matches = (actual, wanted) => {
    if (wanted === null || typeof wanted !== "object") return actual === wanted;
    return (
      actual !== null &&
      typeof actual === "object" &&
      Object.keys(actual).length === Object.keys(wanted).length &&
      Object.entries(wanted).every(([key, value]) =>
        matches(actual[key], value),
      )
    );
  };
  if (resolve(dir) !== dir || dir === "/" || !matches(summary, expected)) {
    throw new Error(
      "Fixture metadata does not match its own canonical runtime",
    );
  }
  return summary;
}

export async function loadSummary(dir) {
  fixtureIdentity();
  if ((await realpath(dir)) !== dir)
    throw new Error("Fixture runtime must not use symlink directories");
  for (const path of [
    dir,
    ...["etc", "certs", "data", "secrets", "evidence"].map((name) =>
      join(dir, name),
    ),
  ]) {
    const info = await lstat(path);
    if (
      !info.isDirectory() ||
      (info.mode & 0o777) !== 0o700 ||
      !isFixtureOwned(info)
    ) {
      throw new Error("Fixture runtime directories must be owner-only");
    }
  }
  const metadata = join(dir, "fixture.json");
  const info = await lstat(metadata);
  if (
    !info.isFile() ||
    (info.mode & 0o777) !== 0o600 ||
    !isFixtureOwned(info) ||
    info.size > 16_384
  ) {
    throw new Error(
      "Fixture metadata must be a bounded owner-only regular file",
    );
  }
  const summary = validateSummary(
    JSON.parse(await readFile(metadata, "utf8")),
    dir,
  );
  return summary;
}

const commandNamespace = randomBytes(6).toString("hex");
let commandSequence = 0;

/** Only fixed classifications leave private process logs, never native output or argv. */
const commandPhases = new Set([
  "startup",
  "provisioning",
  "app-start",
  "policy",
  "browser-build",
  "browser",
  "cleanup",
]);

function validateCommandPhase(phase) {
  if (phase !== undefined && !commandPhases.has(phase))
    throw new Error("Unknown fixture command phase");
}

function browserBuildStage(output) {
  const stages = [
    ["definition", "load build definition"],
    ["base-metadata", "load metadata for mcr.microsoft.com/playwright"],
    ["base-image", "FROM mcr.microsoft.com/playwright"],
    ["system-packages", "RUN apt-get update"],
    ["browser-packages", "RUN npm ci"],
    ["source-copy", "COPY "],
    ["spec-discovery", "RUN npx --no-install playwright test --list"],
    ["image-export", "exporting to image"],
    ["image-unpack", "unpacking to "],
  ];
  let stage = "unknown";
  let last = -1;
  for (const [name, marker] of stages) {
    const position = output.lastIndexOf(marker);
    if (position > last) {
      stage = name;
      last = position;
    }
  }
  return stage;
}

export function commandFailure(
  command,
  args,
  output,
  exitCode,
  signal,
  { phase, timedOut = false, outputLimited = false, timeoutMs, elapsedMs } = {},
) {
  validateCommandPhase(phase);
  const action =
    command === "docker"
      ? args[0] === "compose"
        ? "compose"
        : ["pull", "image", "run", "rm", "ps"].includes(args[0])
          ? args[0]
          : "other"
      : "other";
  const classifications = [
    ...(action === "compose"
      ? [
          [
            "daemon-permission-denied",
            /permission denied while trying to connect to (?:the )?docker daemon|dial unix .*docker\.sock.*permission denied/i,
          ],
          [
            "port-bind-failed",
            /port is already allocated|address already in use|failed to bind.*(?:port|address)/i,
          ],
          [
            "mount-failed",
            /invalid mount config|bind source path does not exist|error while creating mount source path|error while mounting|error mounting|mounts denied/i,
          ],
          [
            "healthcheck-timeout",
            /timed out waiting for .*healthy|health(?:check| check).*timed out|healthcheck timeout/i,
          ],
          [
            "image-pull-network-failed",
            /^(?=[\s\S]*(?:failed to resolve reference|failed to do request|pulling image))(?=[\s\S]*(?:network is unreachable|no route to host|connection refused|connection reset|no such host|i\/o timeout|TLS handshake timeout|connection timed out|Client\.Timeout exceeded))/i,
          ],
        ]
      : []),
    ["disk-full", /no space left on device/i],
    ["permission-denied", /permission denied|operation not permitted/i],
    [
      "daemon-unavailable",
      /cannot connect to the docker daemon|connection refused/i,
    ],
    [
      "dns-failed",
      /no such host|temporary failure in name resolution|server misbehaving/i,
    ],
    ["registry-rate-limit", /toomanyrequests|pull rate limit/i],
    [
      "registry-unauthorized",
      /unauthorized|authentication required|pull access denied/i,
    ],
    [
      "image-unavailable",
      /manifest unknown|manifest.*not found|no matching manifest/i,
    ],
    ["tls-failed", /x509:|certificate verify failed/i],
    [
      "network-timeout",
      /i\/o timeout|context deadline exceeded|connection timed out/i,
    ],
    ["unhealthy-service", /unhealthy|didn't complete successfully/i],
  ];
  return {
    schema: "fixture-command-failure/v1",
    ...(phase === undefined ? {} : { phase }),
    ...(phase === "browser-build"
      ? { lastObservedBuildStage: browserBuildStage(output) }
      : {}),
    program: ["docker", "openssl"].includes(command) ? command : "process",
    action,
    classification: outputLimited
      ? "output-limit"
      : timedOut
        ? "command-timeout"
        : (classifications.find(([, pattern]) => pattern.test(output))?.[0] ??
          "command-failed"),
    exitCode: Number.isInteger(exitCode) ? exitCode : null,
    signal: ["SIGTERM", "SIGKILL", "SIGABRT"].includes(signal) ? signal : null,
    timedOut: timedOut === true,
    outputLimited: outputLimited === true,
    timeoutMs:
      Number.isSafeInteger(timeoutMs) && timeoutMs >= 0 ? timeoutMs : null,
    elapsedMs:
      Number.isSafeInteger(elapsedMs) && elapsedMs >= 0 ? elapsedMs : null,
  };
}

/** Publish only fixed failure categories and counts; the input remains a private log. */
export function runtimeDiagnostics(output) {
  const clean = output.replace(/\u001b\[[0-9;]*m/g, "");
  const categories = {
    upstreamErrors: "Stalwart is unavailable or returned an error",
    sessionUnavailable: "JMAP Session is unavailable",
    requestOutcomeUnknown: "JMAP request outcome is unknown",
    responseInterrupted: "JMAP response interrupted",
    invalidJson: "invalid JMAP JSON response",
    responseTooLarge: "JMAP response exceeds limit",
    nativeServerFail: "JMAP serverFail:",
    gatewayBadGateway: "Fixture gateway upstream failure (status 502)",
    gatewayTimeout: "Fixture gateway upstream failure (status 504)",
  };
  const counts = Object.fromEntries(
    Object.keys(categories).map((key) => [key, 0]),
  );
  const rejected = new Map();
  const oauthFailures = new Map();
  for (const line of clean.split("\n")) {
    for (const [key, text] of Object.entries(categories)) {
      if (line.includes(text)) counts[key]++;
    }
    const match = line.match(
      /JMAP HTTP request rejected \(status ([1-5][0-9]{2}), limit (none|other|requests|concurrent-requests|concurrent-uploads)\)/,
    );
    if (match) {
      const key = `${match[1]}:${match[2]}`;
      const entry = rejected.get(key) ?? {
        status: Number(match[1]),
        limit: match[2],
        count: 0,
      };
      entry.count++;
      rejected.set(key, entry);
    }
    // Compose prefixes structured application logs; discard every non-allowlisted field.
    try {
      const fields = JSON.parse(line.slice(line.indexOf("{"))).fields;
      if (
        fields?.message === "personal_auth_callback_failed" &&
        [
          "metadata",
          "proof",
          "pending",
          "exchange",
          "identity",
          "binding",
          "session",
        ].includes(fields.phase) &&
        [
          "unauthorized",
          "forbidden",
          "rate-limited",
          "upstream",
          "internal",
          "rejected",
        ].includes(fields.kind)
      ) {
        const key = `${fields.phase}:${fields.kind}`;
        const entry = oauthFailures.get(key) ?? {
          phase: fields.phase,
          kind: fields.kind,
          count: 0,
        };
        entry.count++;
        oauthFailures.set(key, entry);
      }
    } catch {
      // Native and gateway log lines need not be structured application events.
    }
  }
  return {
    schema: "fixture-runtime-diagnostics/v1",
    tailLinesPerService: 200,
    counts,
    httpRejections: [...rejected.values()],
    oauthFailures: [...oauthFailures.values()],
  };
}

export async function captureRuntimeDiagnostics(summary) {
  validateSummary(summary, summary.dir);
  await loadSummary(summary.dir);
  const environment = composeEnvironment(summary);
  const output = await capture(
    "docker",
    composeArguments(
      [
        "logs",
        "--no-color",
        "--tail",
        "200",
        "candidate",
        "gateway",
        "stalwart",
      ],
      environment,
    ),
    { env: environment, phase: "cleanup" },
  );
  const report = runtimeDiagnostics(output);
  const evidence = join(summary.dir, "evidence");
  await mkdir(evidence, { recursive: true, mode: 0o700 });
  const path = join(evidence, `runtime-diagnostics-${commandNamespace}.json`);
  await writeFile(path, `${JSON.stringify(report)}\n`, {
    mode: 0o600,
    flag: "wx",
  });
  await ownGenerated(path, summary.dir, 0o600);
  console.error(`fixture runtime diagnostics: ${JSON.stringify(report)}`);
}

function capture(command, args, options = {}) {
  const { phase, ...spawnOptions } = options;
  validateCommandPhase(phase);
  if (command === "docker" && args[0] === "compose" && phase === undefined)
    throw new Error("Compose requires a fixture command phase");
  const sequence = ++commandSequence;
  const timeoutMs = options.timeout ?? 120_000;
  const startedAt = performance.now();
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {
      ...spawnOptions,
      env: options.env ?? plumbingEnvironment(),
      stdio: ["ignore", "pipe", "pipe"],
      timeout: timeoutMs,
      killSignal: "SIGKILL",
    });
    let out = "";
    let err = "";
    let bytes = 0;
    let overflow = false;
    child.stdout.on("data", (chunk) => {
      bytes += chunk.length;
      if (bytes > 1024 * 1024) {
        overflow = true;
        child.kill("SIGKILL");
      } else out += chunk;
    });
    child.stderr.on("data", (chunk) => {
      bytes += chunk.length;
      if (bytes > 1024 * 1024) {
        overflow = true;
        child.kill("SIGKILL");
      } else err += chunk;
    });
    child.on("error", () => reject(new Error(`${command} could not start`)));
    child.on("close", async (code, signal) => {
      const elapsedMs = Math.round(performance.now() - startedAt);
      // Only the output cap and Node's configured deadline call kill() here.
      const timedOut =
        timeoutMs > 0 && child.killed && !overflow && elapsedMs >= timeoutMs;
      // Private diagnostics are never part of published browser evidence or console output.
      const dir = options.env?.STARMIN_FIXTURE_RUNTIME_DIR;
      let diagnostics = "";
      if (dir) {
        const path = join(dir, `command-${commandNamespace}-${sequence}.log`);
        try {
          await writeFile(path, `${out}\n${err}`, { mode: 0o600, flag: "wx" });
          await ownGenerated(path, dir, 0o600);
          diagnostics = `; private diagnostics ${path}`;
          if (code !== 0 || overflow) {
            const report = commandFailure(
              command,
              args,
              `${out}\n${err}`,
              code,
              signal,
              {
                phase,
                timedOut,
                outputLimited: overflow,
                timeoutMs,
                elapsedMs,
              },
            );
            const evidence = join(dir, "evidence");
            await mkdir(evidence, { recursive: true, mode: 0o700 });
            const reportPath = join(
              evidence,
              `command-error-${commandNamespace}-${sequence}.json`,
            );
            await writeFile(reportPath, `${JSON.stringify(report)}\n`, {
              mode: 0o600,
              flag: "wx",
            });
            await ownGenerated(reportPath, dir, 0o600);
            console.error(`fixture command failure: ${JSON.stringify(report)}`);
          }
        } catch {
          reject(
            new Error("Could not retain private fixture command diagnostics"),
          );
          return;
        }
      }
      if (code === 0 && !overflow) resolve(out.trim());
      else
        reject(
          new Error(
            `${command} failed (${overflow ? "output limit" : timedOut ? "timeout" : (signal ?? code)})${diagnostics}`,
          ),
        );
    });
  });
}

export async function run(command, args, options = {}) {
  await capture(command, args, options);
}

export function validateImageMetadata(name, image, metadata) {
  if (
    !/^[a-z0-9][a-z0-9._:/-]*@sha256:[a-f0-9]{64}$/.test(image) ||
    !Array.isArray(metadata?.RepoDigests) ||
    !metadata.RepoDigests.includes(image)
  ) {
    throw new Error(`${name} does not contain the pinned repository digest`);
  }
  if (name === "stalwart") {
    const labels = nativeImageLabels();
    for (const [key, value] of Object.entries(labels)) {
      if (metadata.Config?.Labels?.[key] !== value) {
        throw new Error(
          `stalwart OCI ${key.split(".").at(-1)} does not match the pinned source`,
        );
      }
    }
  }
}

export function fixtureImages(acceptance = { mode: "stock" }) {
  validateAcceptance(acceptance);
  return {
    stalwart: DEFAULTS.stalwartImage,
    postgres: DEFAULTS.postgresImage,
    sink: DEFAULTS.sinkImage,
    node: DEFAULTS.nodeImage,
  };
}

/** Pull exact references before inspecting: fresh CI daemons have no local image cache. */
export async function verifyImages(
  images,
  environment = plumbingEnvironment(),
  acceptance = { mode: "stock" },
) {
  const pinned = fixtureImages(acceptance);
  if (
    !images ||
    Object.keys(images).length !== Object.keys(pinned).length ||
    !Object.entries(pinned).every(([name, image]) => images[name] === image)
  ) {
    throw new Error("Fixture images must equal the pinned defaults");
  }
  for (const [name, image] of Object.entries(images)) {
    await run("docker", ["pull", image], {
      env: environment,
      phase: "startup",
      timeout: 300_000,
    });
    const metadata = JSON.parse(
      await capture("docker", ["image", "inspect", image], {
        env: environment,
        phase: "startup",
      }),
    );
    validateImageMetadata(name, image, metadata[0]);
    console.log(`${name}: pinned image verified`);
  }
}

/** OpenSSL local CA + server certificate whose SANs cover the three fixture DNS names. */
async function certificates(certsDir, hostname, dir) {
  await mkdir(certsDir, { recursive: true, mode: 0o700 });
  await ownGenerated(certsDir, dir, 0o700);
  const caKey = join(certsDir, "ca.key");
  const caCrt = join(certsDir, "ca.crt");
  const serverKey = join(certsDir, "server.key");
  const serverCsr = join(certsDir, "server.csr");
  const serverCrt = join(certsDir, "server.crt");
  const ext = join(certsDir, "server.ext");
  if (!existsSync(caCrt)) {
    await run("openssl", [
      "req",
      "-x509",
      "-newkey",
      "rsa:2048",
      "-nodes",
      "-days",
      "2",
      "-keyout",
      caKey,
      "-out",
      caCrt,
      "-subj",
      "/CN=Starmin fixture CA",
    ]);
    await run("openssl", [
      "req",
      "-newkey",
      "rsa:2048",
      "-nodes",
      "-keyout",
      serverKey,
      "-out",
      serverCsr,
      "-subj",
      `/CN=${hostname}`,
    ]);
    // The certificate must verify for the native host and both gateway hosts.
    const sans = [
      "mail.example.com",
      "webmail.example.com",
      "admin.example.com",
    ]
      .map((name) => `DNS:${name}`)
      .join(",");
    await writeFile(
      ext,
      [
        "basicConstraints=CA:FALSE",
        "keyUsage=digitalSignature,keyEncipherment",
        "extendedKeyUsage=serverAuth",
        `subjectAltName=${sans}`,
        "",
      ].join("\n"),
    );
    await run("openssl", [
      "x509",
      "-req",
      "-in",
      serverCsr,
      "-CA",
      caCrt,
      "-CAkey",
      caKey,
      "-CAcreateserial",
      "-days",
      "2",
      "-extfile",
      ext,
      "-out",
      serverCrt,
    ]);
    await chmod(caKey, 0o600);
    await chmod(serverKey, 0o600);
  }
  for (const name of [
    "ca.key",
    "ca.crt",
    "server.key",
    "server.csr",
    "server.crt",
    "server.ext",
    "ca.srl",
  ])
    await ownGenerated(join(certsDir, name), dir, 0o600);
  return { caCrt, serverCrt, serverKey };
}

/** Render runtime files into an owner-only directory and return the passed-in summary values. */
export async function bootstrap(acceptance = fixtureAcceptance()) {
  validateAcceptance(acceptance);
  const dir = runtimeDir();
  await assertFreshRuntime(dir);
  await mkdir(dir, { recursive: true, mode: 0o700 });
  if ((await realpath(dir)) !== dir)
    throw new Error("Fixture runtime must not use symlink directories");
  await ownGenerated(dir, dir, 0o700);
  const hostname = DEFAULTS.hostname;
  await mkdir(join(dir, "certs"), { mode: 0o700 });
  const certs = await certificates(join(dir, "certs"), hostname, dir);
  const database = "stalwart";
  const dbUser = "stalwart";
  const adminUser = "fixture-admin";
  const dbPassword = randomBytes(24).toString("base64url");
  const adminPassword = randomBytes(24).toString("base64url");
  const user1Password = randomBytes(24).toString("base64url");
  const user2Password = randomBytes(24).toString("base64url");

  // Native bootstrap mode requires the config file to be ABSENT at first start: Stalwart then
  // starts with an ephemeral store (`is_bootstrap_mode`) and is allowed to `x:Bootstrap/set`.
  // Compose runs native and Node services as the canonical fixture UID/GID, never controller root.
  const etcDir = join(dir, "etc");
  await mkdir(etcDir, { mode: 0o700 });
  await mkdir(join(dir, "data"), { mode: 0o700 });
  for (const name of ["secrets", "evidence"])
    await mkdir(join(dir, name), { mode: 0o700 });
  for (const name of ["etc", "data", "secrets", "evidence"])
    await ownGenerated(join(dir, name), dir, 0o700);

  await writeFile(
    join(dir, "postgres.env"),
    `POSTGRES_DB=${database}\nPOSTGRES_USER=${dbUser}\nPOSTGRES_PASSWORD=${dbPassword}\n`,
    { mode: 0o600, flag: "wx" },
  );
  await writeFile(
    join(dir, "stalwart.env"),
    [
      `STARMIN_FIXTURE_DB_PASSWORD=${dbPassword}`,
      `STALWART_RECOVERY_ADMIN=${adminUser}:${adminPassword}`,
      `STARMIN_FIXTURE_USER1_PASSWORD=${user1Password}`,
      `STARMIN_FIXTURE_USER2_PASSWORD=${user2Password}`,
      "",
    ].join("\n"),
    { mode: 0o600, flag: "wx" },
  );
  const summary = {
    dir,
    identity: fixtureIdentity(),
    etcDir,
    project: projectName(dir),
    hostname,
    domain: hostname.split(".").slice(1).join("."),
    // Generic reserved names only; they exist inside the fixture network as Compose aliases.
    aliases: {
      native: "mail.example.com",
      user: "webmail.example.com",
      admin: "admin.example.com",
    },
    certificates: certs,
    adminUser,
    database: { name: database, user: dbUser, application: "starmin" },
    users: { user1: `user1@${hostname}`, user2: `user2@${hostname}` },
    // Canonical in-network origins: default HTTPS port 443, resolved by Compose DNS aliases.
    nativeOrigin: "https://mail.example.com",
    userOrigin: "https://webmail.example.com",
    adminOrigin: "https://admin.example.com",
    sinkUrl: "http://sink:8025",
    acceptance,
    images: fixtureImages(acceptance),
  };
  await writeFile(
    join(dir, "fixture.json"),
    `${JSON.stringify(summary, null, 2)}\n`,
    { mode: 0o600, flag: "wx" },
  );
  for (const name of ["fixture.json", "postgres.env", "stalwart.env"])
    await ownGenerated(join(dir, name), dir, 0o600);
  return summary;
}

/** Only Docker plumbing and generated fixture values reach Compose. */
export function composeEnvironment(summary) {
  validateSummary(summary, summary.dir);
  return {
    ...plumbingEnvironment(),
    STARMIN_FIXTURE_PROJECT: summary.project,
    STARMIN_FIXTURE_RUNTIME_DIR: summary.dir,
    STARMIN_FIXTURE_UID: String(summary.identity.uid),
    STARMIN_FIXTURE_GID: String(summary.identity.gid),
    STARMIN_FIXTURE_SCRIPT_DIR: here,
    STARMIN_STALWART_IMAGE: summary.images.stalwart,
    STARMIN_FIXTURE_POSTGRES_IMAGE: summary.images.postgres,
    STARMIN_SMTP_SINK_IMAGE: summary.images.sink,
    STARMIN_FIXTURE_NODE_IMAGE: summary.images.node,
    STARMIN_FIXTURE_BROWSER_IMAGE: "starmin-native-browser:acceptance",
    STARMIN_FIXTURE_REPO_ROOT: repo,
    STARMIN_FIXTURE_SERVICE_ACCOUNT: summary.adminUser,
    STARMIN_FIXTURE_DB_USER: summary.database.user,
    STARMIN_FIXTURE_NATIVE_ALIAS: summary.aliases.native,
    STARMIN_FIXTURE_USER_ALIAS: summary.aliases.user,
    STARMIN_FIXTURE_ADMIN_ALIAS: summary.aliases.admin,
    STARMIN_FIXTURE_NATIVE_ORIGIN: summary.nativeOrigin,
    STARMIN_FIXTURE_USER_ORIGIN: summary.userOrigin,
    STARMIN_FIXTURE_ADMIN_ORIGIN: summary.adminOrigin,
    STARMIN_EXPECTED_SOURCE_SHA: env("STARMIN_EXPECTED_SOURCE_SHA", ""),
    STARMIN_CANDIDATE_DIR: env("STARMIN_CANDIDATE_DIR", ""),
    STARMIN_NATIVE_MODE: summary.acceptance.mode,
  };
}

/** Browser acceptance runs the complete suite, not a service-readiness probe. */
export function composeTimeout(args) {
  if (args.includes("build")) return 600_000;
  const exitCodeFrom = args.indexOf("--exit-code-from");
  if (
    args[0] === "up" &&
    exitCodeFrom >= 0 &&
    args[exitCodeFrom + 1] === "browser"
  )
    return 900_000;
  return 300_000;
}

export function composeArguments(args, environment) {
  fixtureAcceptance(environment);
  return ["compose", "-f", composeFile, ...args];
}

/** Check the effective Compose object, not just an override compared with its own renderer. */
export function validateComposeExecution(summary, configuration) {
  validateSummary(summary, summary.dir);
  const services = configuration?.services;
  if (
    !services ||
    Object.keys(configuration.networks ?? {}).length !== 1 ||
    configuration.networks.fixture?.internal !== true ||
    configuration.networks.fixture?.name !== summary.project ||
    !Object.values(services).every(
      (service) =>
        !service.network_mode &&
        !service.ports?.length &&
        Object.keys(service.networks ?? {}).length === 1 &&
        Object.hasOwn(service.networks, "fixture"),
    )
  ) {
    throw new Error(
      "Effective Compose must keep every service on this fixture's internal network without published ports",
    );
  }
  if (
    services?.stalwart?.image !== summary.images.stalwart ||
    JSON.stringify(services?.stalwart?.entrypoint) !==
      JSON.stringify(["/usr/local/bin/stalwart"]) ||
    JSON.stringify(services?.stalwart?.command) !==
      JSON.stringify(["--config", "/etc/stalwart/config.json"]) ||
    services?.stalwart?.environment?.HOME !== "/var/lib/stalwart" ||
    services?.["native-ready"]?.depends_on?.stalwart?.condition !==
      "service_started"
  ) {
    throw new Error(
      "Effective Compose native identity or readiness is not canonical",
    );
  }
}

export async function verifyComposeExecution(
  summary,
  environment = composeEnvironment(summary),
) {
  const text = await capture(
    "docker",
    composeArguments(["config", "--format", "json"], environment),
    { env: environment, phase: "startup" },
  );
  validateComposeExecution(summary, JSON.parse(text));
}

export function compose(args, environment, { phase } = {}) {
  if (!commandPhases.has(phase))
    throw new Error("Compose requires a fixture command phase");
  return run("docker", composeArguments(args, environment), {
    phase,
    env: environment,
    timeout: composeTimeout(args),
  });
}

/** Bounded SQL access to this fixture's existing native database, never a second client path. */
export async function fixturePostgres(summary, sql) {
  await loadSummary(summary.dir);
  if (typeof sql !== "string" || sql.length > 16_384 || sql.includes("\0"))
    throw new Error("Invalid fixture SQL boundary");
  const environment = composeEnvironment(summary);
  return capture(
    "docker",
    composeArguments(
      [
        "exec",
        "-T",
        "postgres",
        "psql",
        "-X",
        "-qAt",
        "-U",
        summary.database.user,
        "-d",
        summary.database.name,
        "-v",
        "ON_ERROR_STOP=1",
        "-c",
        sql,
      ],
      environment,
    ),
    { env: environment, phase: "policy", timeout: 30_000 },
  );
}

/**
 * Create the application database `starmin` owned by the EXISTING fixture PostgreSQL role. No new
 * role and no password: the candidate connects with that role's own credential file, so no secret
 * ever reaches SQL text, argv, stdout or stderr. Probe before issuing standalone SQL, not a
 * mixture of SQL and psql meta-commands.
 */
export async function createStarminDatabase(summary, environment) {
  const owner = summary.database.user;
  const args = composeArguments(
    [
      "-p",
      summary.project,
      "exec",
      "-T",
      "postgres",
      "psql",
      "-U",
      owner,
      "-d",
      summary.database.name,
      "-v",
      "ON_ERROR_STOP=1",
    ],
    environment,
  );
  const existing = await capture(
    "docker",
    [
      ...args,
      "-tAc",
      `SELECT 1 FROM pg_database WHERE datname = '${summary.database.application}'`,
    ],
    { env: environment, phase: "provisioning" },
  );
  if (existing === "1") return;
  if (existing !== "")
    throw new Error("Unexpected application database probe result");
  await run(
    "docker",
    [
      ...args,
      "-c",
      `CREATE DATABASE ${summary.database.application} OWNER "${owner}"`,
    ],
    { env: environment, phase: "provisioning" },
  );
}

/**
 * Remove exactly one of our own service containers, resolved by the compose project label, so a
 * following `up` recreates it (needed after bootstrap writes the config). Never touches another
 * project's containers: the label filter pins both project and service.
 */
export async function removeOwnContainer(project, service, environment) {
  if (
    project !== projectName(environment.STARMIN_FIXTURE_RUNTIME_DIR) ||
    service !== "stalwart"
  ) {
    throw new Error(
      "Container removal must target this fixture's native service",
    );
  }
  const ids = await capture(
    "docker",
    [
      "ps",
      "-aq",
      "--filter",
      `label=com.docker.compose.project=${project}`,
      "--filter",
      `label=com.docker.compose.service=${service}`,
    ],
    { env: environment, phase: "provisioning" },
  );
  const list = ids
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  if (list.length === 0) return;
  if (!list.every((id) => /^[a-f0-9]{12,64}$/.test(id)))
    throw new Error("Invalid fixture container IDs");
  await run("docker", ["rm", "-f", ...list], {
    env: environment,
    phase: "provisioning",
  });
}

async function main() {
  const command = process.argv[2] ?? "up";
  if (!["up", "print", "down"].includes(command))
    throw new Error("Unknown fixture command");
  const dir = runtimeDir();
  let summary;
  if (existsSync(join(dir, "fixture.json"))) {
    summary = await loadSummary(dir);
  } else {
    if (command !== "up")
      throw new Error("Existing fixture metadata is required");
    process.env.STARMIN_FIXTURE_RUNTIME_DIR = dir;
    summary = await bootstrap();
  }
  if (command === "print") {
    console.log(JSON.stringify(summary, null, 2));
    return;
  }
  if (command === "down") {
    await downFixture(summary);
    return;
  }
  await runFixture(summary);
}

export async function fixtureNeedsBootstrap(summary) {
  const info = await lstat(join(summary.etcDir, "config.json")).catch(
    (error) => {
      if (error.code === "ENOENT") return null;
      throw new Error("Cannot inspect native fixture config");
    },
  );
  if (
    info &&
    (!info.isFile() || !isFixtureOwned(info) || (info.mode & 0o777) !== 0o600)
  )
    throw new Error(
      "Native fixture config must be a fixture-owned private regular file",
    );
  return info === null;
}

export async function finishInvitationSeed(environment, runCompose = compose) {
  await runCompose(
    ["up", "-d", "--wait", "--wait-timeout", "40", "invitation-ready"],
    environment,
    { phase: "provisioning" },
  );
  // This observes seed completion, not runtime health. Leaving it alive spends
  // both users' native request budgets and rewrites their context during tests.
  await runCompose(
    ["stop", "--timeout", "10", "invitation-ready"],
    environment,
    { phase: "provisioning" },
  );
}

/**
 * Phased native calendar transfer acceptance. The seed stage runs the deterministic
 * import/export/DST proof and the single scheduling REQUEST; the bounded Compose healthcheck
 * wait observes the recipient's positive state; the cancel stage issues the single native
 * DELETE; the same bounded wait observes the cancelled recipient. No in-process poll exists.
 */
export async function finishCalendarTransfer(
  environment,
  runCompose = compose,
) {
  await runCompose(
    [
      "run",
      "--rm",
      "--no-deps",
      "-e",
      "STARMIN_FIXTURE_TRANSFER_PHASE=seed",
      "provisioner",
    ],
    environment,
    { phase: "provisioning" },
  );
  await runCompose(
    ["up", "-d", "--wait", "--wait-timeout", "40", "invitation-ready"],
    environment,
    { phase: "provisioning" },
  );
  await runCompose(
    ["stop", "--timeout", "10", "invitation-ready"],
    environment,
    { phase: "provisioning" },
  );
  await runCompose(
    [
      "run",
      "--rm",
      "--no-deps",
      "-e",
      "STARMIN_FIXTURE_TRANSFER_PHASE=cancel",
      "provisioner",
    ],
    environment,
    { phase: "provisioning" },
  );
  await runCompose(
    ["up", "-d", "--wait", "--wait-timeout", "40", "invitation-ready"],
    environment,
    { phase: "provisioning" },
  );
  await runCompose(
    ["stop", "--timeout", "10", "invitation-ready"],
    environment,
    { phase: "provisioning" },
  );
}

/**
 * The complete fixture lifecycle. Idempotent: an already-running project is brought up with the
 * same bounded Compose wait, and each phase reuses existing state (accounts, client, seeds).
 */
export async function runFixture(summary) {
  validateSummary(summary, summary.dir);
  await loadSummary(summary.dir);
  const needsBootstrap = await fixtureNeedsBootstrap(summary);
  const composeEnv = composeEnvironment(summary);
  await verifyComposeExecution(summary, composeEnv);
  await verifyImages(summary.images, composeEnv, summary.acceptance);
  // Native services first; every step below runs INSIDE the fixture network.
  await compose(
    [
      "up",
      "-d",
      "--wait",
      "--wait-timeout",
      "90",
      "postgres",
      "stalwart",
      "sink",
      "native-ready",
    ],
    composeEnv,
    { phase: "startup" },
  );
  // Resume provisioned runtimes without invoking the bootstrap-only native method again.
  if (needsBootstrap) {
    await compose(
      [
        "run",
        "--rm",
        "--no-deps",
        "-e",
        "STARMIN_FIXTURE_PHASE=bootstrap",
        "provisioner",
      ],
      composeEnv,
      { phase: "provisioning" },
    );
    // Native writes remain inside owner-only directories; seal its generated config
    // explicitly rather than depending on a shell wrapper's inherited umask.
    await ownGenerated(join(summary.etcDir, "config.json"), summary.dir, 0o600);
    await fixtureNeedsBootstrap(summary);
    // Phase 2: the config is now on disk; recreate ONLY our own stalwart container, then wait.
    await removeOwnContainer(summary.project, "stalwart", composeEnv);
    await compose(
      [
        "up",
        "-d",
        "--no-deps",
        "--force-recreate",
        "--wait",
        "--wait-timeout",
        "90",
        "stalwart",
        "native-ready",
      ],
      composeEnv,
      { phase: "provisioning" },
    );
  }
  // Phase 3: provision OIDC/users/public client and the application database over native HTTPS.
  await compose(
    [
      "run",
      "--rm",
      "--no-deps",
      "-e",
      "STARMIN_FIXTURE_PHASE=normal",
      "provisioner",
    ],
    composeEnv,
    { phase: "provisioning" },
  );
  await createStarminDatabase(summary, composeEnv);
  await finishInvitationSeed(composeEnv);
  await finishCalendarTransfer(composeEnv);
  // Normal provisioning replaces the context; candidate startup publishes matching admin paths.
  await startCandidate(composeEnv);
  return summary;
}

/** Reload generated credentials on resume without recreating native services or their stores. */
export async function startCandidate(environment, composeImpl = compose) {
  await composeImpl(
    [
      "up",
      "-d",
      "--no-deps",
      "--force-recreate",
      "--wait",
      "--wait-timeout",
      "90",
      "candidate",
    ],
    environment,
    { phase: "app-start" },
  );
  await composeImpl(
    ["up", "-d", "--wait", "--wait-timeout", "90", "gateway"],
    environment,
    { phase: "app-start" },
  );
}

/** Tear down exactly this project and its volumes; used by every owner in a `finally`. */
export async function downFixture(summary) {
  validateSummary(summary, summary.dir);
  await loadSummary(summary.dir);
  // A timed-out docker-run hash process is an owned Compose-labelled orphan.
  await compose(
    ["down", "-v", "--remove-orphans"],
    composeEnvironment(summary),
    { phase: "cleanup" },
  );
}

export { main };

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  main().catch((error) => {
    console.error(`runtime failed: ${error.message}`);
    process.exitCode = 1;
  });
}
