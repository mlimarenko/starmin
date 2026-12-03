#!/usr/bin/env node
/**
 * Candidate app service: runs the EXACT CI pipeline binary and serves the two CI SPA builds.
 *
 * Nothing here rebuilds or re-links the application. The CI artifact directory is mounted
 * read-only at `/ci`; the binary `/ci/.ci-artifacts/starmin` is executed with a generated config
 * whose `static_dir` values point at the CI `admin`/`user` trees (each with `index.html`), and
 * whose public origins are the in-network HTTPS aliases. TLS is trusted through the fixture CA
 * (`SSL_CERT_FILE`), never bypassed.
 *
 * The backend refuses to start when neither a local administrator nor SSO could sign in
 * (`backend/src/app.rs`), so the fixture configures the canonical local recovery admin: a fresh
 * random password retained only in an owner-only fixture file, hashed by the exact CI binary (`starmin hash-password`)
 * over a private pipe, and stored as a 0600 argon2 PHC file inside the fixture secrets directory.
 *
 * This process also records the CI provenance contract (`backend.source-sha`,
 * `frontend.source-sha`, `backend.sha256`) so the runner can assert `STARMIN_EXPECTED_SOURCE_SHA`.
 */
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { readFile, writeFile, mkdir } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const runtime = process.env.STARMIN_FIXTURE_RUNTIME_DIR ?? "/fixture";
const ciDir = "/ci";
const artifacts = join(ciDir, ".ci-artifacts");

/** Fixture-only example local administrator name; it never leaves the isolated fixture. */
export const LOCAL_ADMIN_USERNAME = "fixture-local-admin";
/** Owner-only argon2 PHC file name inside the fixture secrets directory. */
export const LOCAL_ADMIN_HASH_NAME = "local_admin_password_hash";
/** Owner-only browser sign-in credential; the context contains its path, never its contents. */
export const LOCAL_ADMIN_PASSWORD_NAME = "local_admin_password";
/** `starmin hash-password` bound: output bytes and wall-clock for one bounded child. */
const HASH_OUTPUT_LIMIT = 4096;
const HASH_TIMEOUT_MS = 10_000;
/** argon2id PHC as printed by `starmin hash-password`. */
const PHC =
  /^\$argon2id\$v=\d+\$m=\d+,t=\d+,p=\d+\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+$/;

function required(name) {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is required`);
  return value;
}

async function provenance() {
  const value = async (file) =>
    (await readFile(join(artifacts, file), "utf8").catch(() => "")).trim();
  return {
    binary: join(artifacts, "starmin"),
    adminIndex: join(artifacts, "admin", "index.html"),
    userIndex: join(artifacts, "user", "index.html"),
    backendSha: await value("backend.source-sha"),
    frontendSha: await value("frontend.source-sha"),
    binarySha256: await value("backend.sha256"),
  };
}

/**
 * Pure renderer for the generated fixture config. `auth.localAdmin` is either an object with
 * `username` and `passwordHashFile`, or null; exactly one sign-in path must end up in the TOML
 * because the backend cannot start with neither (see `backend/src/app.rs`).
 */
export function renderConfig(spec) {
  const { origin, clientId, serviceAccount, dbUser, localAdmin } = spec;
  const staticRoots = {
    admin: join(artifacts, "admin"),
    user: join(artifacts, "user"),
  };
  const lines = [
    "[server.admin]",
    'bind = "0.0.0.0:8080"',
    `public_origin = "${origin.admin}"`,
    `static_dir = "${staticRoots.admin}"`,
    "trusted_proxies = []",
    "",
    "[server.user]",
    'bind = "0.0.0.0:8081"',
    `public_origin = "${origin.user}"`,
    `static_dir = "${staticRoots.user}"`,
    "trusted_proxies = []",
    "",
    "[user.upstream]",
    `base_url = "${origin.native}"`,
    "",
    "[user.auth]",
    `issuer_url = "${origin.native}"`,
    `client_id = "${clientId}"`,
    'token_key_file = "/fixture/secrets/user_token_key"',
    'token_key_id = "primary"',
    "session_ttl_seconds = 28800",
    "idle_ttl_seconds = 3600",
    "",
    "[database]",
    'host = "postgres"',
    "port = 5432",
    'name = "starmin"',
    `user = "${dbUser}"`,
    'password_file = "/fixture/secrets/db_password"',
    "",
    "[stalwart]",
    `base_url = "${origin.native}"`,
    `username = "${serviceAccount}"`,
    'password_file = "/fixture/secrets/stalwart_password"',
    "",
    "[auth]",
    "session_ttl_seconds = 28800",
    "",
  ];
  if (localAdmin) {
    // The recovery path the backend requires: local admin username plus the argon2 PHC file.
    lines.push(
      "[auth.local_admin]",
      `username = "${localAdmin.username}"`,
      `password_hash_file = "${localAdmin.passwordHashFile}"`,
      "",
    );
  }
  return lines.join("\n");
}

/** True when the rendered config carries the local-admin or OIDC sign-in path app.rs demands. */
export function signInConfigured(config) {
  return config
    .split("\n")
    .some(
      (line) =>
        line.trim() === "[auth.local_admin]" || line.trim() === "[auth.oidc]",
    );
}

/**
 * Hash one password with the exact CI binary over a private pipe: the plain password reaches the
 * child only on stdin, output is bounded and validated as a single argon2id PHC line, and a
 * non-zero exit, malformed output or timeout is rejected without echoing any secret.
 */
export function hashPassword({
  binary,
  environment,
  password,
  timeoutMs = HASH_TIMEOUT_MS,
  spawnProcess = spawn,
}) {
  const invocation = hashInvocation({ binary });
  return new Promise((resolve, reject) => {
    const child = spawnProcess(invocation.command, invocation.args, {
      stdio: ["pipe", "pipe", "pipe"],
      timeout: timeoutMs,
      killSignal: "SIGKILL",
      ...(environment ? { env: environment } : {}),
    });
    let out = "";
    let bytes = 0;
    let overflow = false;
    let settled = false;
    const fail = (message) => {
      if (settled) return;
      settled = true;
      reject(new Error(message));
    };
    child.stdout.on("data", (chunk) => {
      bytes += chunk.length;
      if (bytes > HASH_OUTPUT_LIMIT) {
        overflow = true;
        child.kill("SIGKILL");
      } else out += chunk;
    });
    // Drain stderr without retaining or printing arbitrary child diagnostics.
    child.stderr.resume();
    child.on("error", () => fail("hash-password could not start"));
    child.on("close", (code, signal) => {
      if (overflow) return fail("hash-password produced too much output");
      if (code !== 0) return fail(`hash-password failed (${signal ?? code})`);
      const value = out.trim();
      if (!PHC.test(value)) return fail("hash-password produced no argon2 PHC");
      if (settled) return;
      settled = true;
      resolve(value);
    });
    child.stdin.on("error", () => {});
    child.stdin.end(`${password}\n`);
  });
}

/** Hash with the exact pipeline artifact. */
export function hashInvocation({ binary }) {
  if (typeof binary !== "string" || !binary)
    throw new Error("Artifact hashing requires an explicit binary");
  return { command: binary, args: ["hash-password"] };
}

/**
 * Generate a fresh random recovery password, hash it with the given binary and write the owner-only
 * PHC and browser password files. The plain password is never returned or logged.
 */
export async function prepareLocalAdmin({ secretsDir, ...execution }) {
  await mkdir(secretsDir, { recursive: true, mode: 0o700 });
  const password = randomBytes(32).toString("base64url");
  const passwordHash = await hashPassword({ ...execution, password });
  const passwordHashFile = join(secretsDir, LOCAL_ADMIN_HASH_NAME);
  await writeFile(passwordHashFile, `${passwordHash}\n`, { mode: 0o600 });
  const passwordFile = join(secretsDir, LOCAL_ADMIN_PASSWORD_NAME);
  await writeFile(passwordFile, `${password}\n`, { mode: 0o600 });
  return { username: LOCAL_ADMIN_USERNAME, passwordHashFile, passwordFile };
}

/** Prepare the config for the pipeline artifact service. */
export async function prepareCandidateConfig({
  runtimeDirectory,
  origin,
  serviceAccount,
  dbUser,
  execution,
  provenance: identity,
}) {
  const contextFile = join(runtimeDirectory, "context.json");
  const context = JSON.parse(await readFile(contextFile, "utf8"));
  if (
    typeof context?.clientId !== "string" ||
    context.clientId.length > 16_384 ||
    !/^[^\s"\\\x00-\x1f\x7f]+$/.test(context.clientId)
  ) {
    throw new Error(
      "context.json does not carry the registered public client id",
    );
  }
  const localAdmin = await prepareLocalAdmin({
    ...execution,
    secretsDir: join(runtimeDirectory, "secrets"),
  });
  await publishLocalAdminContext({
    contextFile,
    context,
    localAdmin: {
      ...localAdmin,
      passwordFile: `/fixture/secrets/${LOCAL_ADMIN_PASSWORD_NAME}`,
    },
  });
  const confDir = join(runtimeDirectory, "config");
  await mkdir(confDir, { recursive: true, mode: 0o700 });
  const config = renderConfig({
    origin,
    clientId: context.clientId,
    serviceAccount,
    dbUser,
    localAdmin: {
      username: localAdmin.username,
      passwordHashFile: `/fixture/secrets/${LOCAL_ADMIN_HASH_NAME}`,
    },
  });
  if (!signInConfigured(config))
    throw new Error("generated fixture config leaves nobody able to sign in");
  await writeFile(join(confDir, "default.toml"), config, { mode: 0o600 });
  await writeFile(
    join(runtimeDirectory, "provenance.json"),
    `${JSON.stringify(identity, null, 2)}\n`,
    { mode: 0o600 },
  );
  return confDir;
}

/** Preserve native/OIDC resource metadata, adding only recovery sign-in names and private paths. */
export async function publishLocalAdminContext({
  contextFile,
  context,
  localAdmin,
}) {
  await writeFile(
    contextFile,
    `${JSON.stringify(
      {
        ...context,
        localAdmin: {
          username: localAdmin.username,
          passwordFile: localAdmin.passwordFile,
        },
      },
      null,
      2,
    )}\n`,
    { mode: 0o600 },
  );
}

async function main() {
  const origin = {
    native: required("STARMIN_FIXTURE_NATIVE_ORIGIN"),
    user: required("STARMIN_FIXTURE_USER_ORIGIN"),
    admin: required("STARMIN_FIXTURE_ADMIN_ORIGIN"),
  };
  const expected = required("STARMIN_EXPECTED_SOURCE_SHA");

  const files = await provenance();
  if (!existsSync(files.binary))
    throw new Error("the CI binary is missing from the artifact mount");
  if (!existsSync(files.adminIndex) || !existsSync(files.userIndex)) {
    throw new Error("both CI SPA roots must contain index.html");
  }
  if (files.backendSha && files.backendSha !== expected) {
    throw new Error(
      `CI artifact backend source sha ${files.backendSha} != ${expected}`,
    );
  }
  if (files.frontendSha && files.frontendSha !== expected) {
    throw new Error(
      `CI artifact frontend source sha ${files.frontendSha} != ${expected}`,
    );
  }

  const serviceAccount = required("STARMIN_FIXTURE_SERVICE_ACCOUNT");
  const dbUser = required("STARMIN_FIXTURE_DB_USER");
  const confDir = await prepareCandidateConfig({
    runtimeDirectory: runtime,
    origin,
    serviceAccount,
    dbUser,
    execution: { binary: files.binary },
    provenance: { expected, ...files },
  });
  console.log(
    "candidate: starting the exact CI binary with the generated fixture config",
  );
  const child = spawn(files.binary, ["serve"], {
    stdio: "inherit",
    env: {
      PATH: process.env.PATH ?? "",
      HOME: process.env.HOME ?? "/tmp",
      STARMIN_CONFIG_DIR: confDir,
      SSL_CERT_FILE: process.env.SSL_CERT_FILE ?? "",
    },
  });
  child.on("exit", (code) => {
    console.error(`candidate: the CI binary exited with code ${code}`);
    process.exit(code ?? 1);
  });
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  main().catch((error) => {
    console.error(`candidate failed: ${error.message}`);
    process.exitCode = 1;
  });
}
