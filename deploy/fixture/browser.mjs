#!/usr/bin/env node
/** Run the repository's browser acceptance inside the isolated fixture network. */
import { spawn } from "node:child_process";
import { X509Certificate } from "node:crypto";
import { constants } from "node:fs";
import { access, lstat, mkdir, readFile, realpath } from "node:fs/promises";
import { createRequire } from "node:module";
import { isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";

const web = fileURLToPath(new URL("../../web/", import.meta.url));
const fixture = "/fixture";
const contextFile = "/fixture/context.json";
const runtime = "/browser-runtime";
const evidence = "/evidence";
let stage = "arguments";

async function fixtureFile(path, privateMode = false) {
  if (
    typeof path !== "string" ||
    !isAbsolute(path) ||
    !path.startsWith(`${fixture}/`)
  ) {
    throw new Error("Context paths must name canonical files inside /fixture");
  }
  const stat = await lstat(path).catch(() => null);
  if (
    !stat?.isFile() ||
    stat.uid !== process.getuid() ||
    stat.gid !== process.getgid() ||
    (privateMode && (stat.mode & 0o777) !== 0o600)
  ) {
    throw new Error(
      "Required fixture file missing or invalid; private files require mode 0600",
    );
  }
  if (!(await realpath(path)).startsWith(`${fixture}/`)) {
    throw new Error("Fixture paths must not escape the read-only mount");
  }
  return path;
}

async function prerequisites() {
  stage = "identity";
  if (process.getuid() === 0 || process.getgid() === 0)
    throw new Error("Browser requires a nonroot fixture UID/GID");
  process.umask(0o077);
  stage = "browser-package";
  if (process.env.NODE_TLS_REJECT_UNAUTHORIZED === "0") {
    throw new Error("Native browser acceptance requires TLS verification");
  }
  for (const [name, expected] of Object.entries({
    STARMIN_NATIVE_CONTEXT_FILE: contextFile,
    STARMIN_NATIVE_BROWSER_HOME_DIR: runtime,
    STARMIN_NATIVE_EVIDENCE_DIR: evidence,
  })) {
    if (process.env[name] && process.env[name] !== expected) {
      throw new Error(`${name} must use the canonical browser-container path`);
    }
  }
  const require = createRequire(join(web, "package.json"));
  const lock = JSON.parse(
    await readFile(join(web, "package-lock.json"), "utf8"),
  );
  const version = lock.packages?.["node_modules/@playwright/test"]?.version;
  if (typeof version !== "string" || !/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error(
      "Browser lockfile must declare an exact Playwright version",
    );
  }
  for (const name of ["@playwright/test", "playwright", "playwright-core"]) {
    if (
      lock.packages[`node_modules/${name}`]?.version !== version ||
      require(`${name}/package.json`).version !== version
    ) {
      throw new Error(
        "Installed browser packages must match the committed Playwright lockfile",
      );
    }
  }
  await access(
    require("playwright").chromium.executablePath(),
    constants.X_OK,
  ).catch(() => {
    throw new Error("Pinned Chromium executable is unavailable");
  });
  stage = "context";
  const directory = await lstat(fixture);
  if (
    !directory.isDirectory() ||
    directory.uid !== process.getuid() ||
    directory.gid !== process.getgid() ||
    (directory.mode & 0o777) !== 0o700 ||
    (await realpath(fixture)) !== fixture
  )
    throw new Error("Browser fixture mount must be private and fixture-owned");
  await fixtureFile(contextFile, true);
  let context;
  try {
    context = JSON.parse(await readFile(contextFile, "utf8"));
  } catch {
    throw new Error("Native context must contain valid JSON");
  }
  if (!context || typeof context !== "object")
    throw new Error("Native context is invalid");
  stage = "CA";
  const caFile = await fixtureFile(context.caFile);
  let ca;
  try {
    ca = new X509Certificate(await readFile(caFile));
  } catch {
    throw new Error("Fixture CA must contain a valid certificate");
  }
  if (
    !ca.ca ||
    !ca.verify(ca.publicKey) ||
    Date.now() < Date.parse(ca.validFrom) ||
    Date.now() >= Date.parse(ca.validTo)
  ) {
    throw new Error("Fixture CA must be a currently valid self-signed CA");
  }
  if (
    process.env.NODE_EXTRA_CA_CERTS &&
    process.env.NODE_EXTRA_CA_CERTS !== caFile
  ) {
    throw new Error("NODE_EXTRA_CA_CERTS must match the fixture context CA");
  }
  stage = "credentials";
  if (
    typeof context.localAdmin?.username !== "string" ||
    !context.localAdmin.username
  )
    throw new Error("Native browser context requires the local administrator");
  await fixtureFile(context.localAdmin.passwordFile, true);
  if (!Array.isArray(context.users) || context.users.length !== 2) {
    throw new Error("Native browser context requires two users");
  }
  for (const user of context.users) {
    if (typeof user.login !== "string" || !user.login)
      throw new Error(
        "Native browser context requires an explicit principal login",
      );
    await fixtureFile(user.passwordFile, true);
    await fixtureFile(user.nativeOwnBearerFile, true);
  }
  stage = "writable-directories";
  for (const path of [
    runtime,
    evidence,
    join(runtime, "tmp"),
    join(runtime, "cache"),
  ]) {
    await mkdir(path, { recursive: true, mode: 0o700 });
    const info = await lstat(path);
    if (
      !info.isDirectory() ||
      info.uid !== process.getuid() ||
      info.gid !== process.getgid() ||
      (info.mode & 0o777) !== 0o700 ||
      (await realpath(path)) !== path
    )
      throw new Error(
        "Browser runtime and evidence directories must be private and fixture-owned",
      );
    await access(path, constants.W_OK);
  }
  // Full origins/resource validation belongs to native-context.ts, loaded by Playwright.
  return { caFile, version };
}

async function main() {
  const args = process.argv.slice(2);
  if (args.length > 1 || (args.length === 1 && args[0] !== "--list")) {
    throw new Error(
      "Browser runner accepts only the optional --list discovery argument",
    );
  }
  const { caFile, version } = await prerequisites();
  console.log(
    `browser: Playwright ${version}; private fixture CA configured; running repository acceptance`,
  );
  const child = spawn("npx", ["--no-install", "playwright", "test", ...args], {
    cwd: web,
    stdio: "inherit",
    env: {
      PATH: process.env.PATH ?? "",
      LANG: "C.UTF-8",
      LC_ALL: "C.UTF-8",
      HOME: runtime,
      TMPDIR: join(runtime, "tmp"),
      XDG_CACHE_HOME: join(runtime, "cache"),
      npm_config_cache: join(runtime, "npm-cache"),
      npm_config_offline: "true",
      PLAYWRIGHT_BROWSERS_PATH:
        process.env.PLAYWRIGHT_BROWSERS_PATH ?? "/ms-playwright",
      NODE_EXTRA_CA_CERTS: caFile,
      STARMIN_NATIVE_CONTEXT_FILE: contextFile,
      STARMIN_NATIVE_BROWSER_HOME_DIR: runtime,
      STARMIN_NATIVE_EVIDENCE_DIR: evidence,
      ...(process.env.CI ? { CI: "true" } : {}),
    },
  });
  for (const signal of ["SIGINT", "SIGTERM"])
    process.on(signal, () => child.kill(signal));
  child.on("error", () => {
    console.error("browser: could not start the repository Playwright runner");
    process.exitCode = 1;
  });
  child.on("exit", (code, signal) => {
    if (signal)
      console.error("browser: repository runner terminated by signal");
    process.exitCode = code ?? 1;
  });
}

main().catch(() => {
  // Filesystem, certificate and JSON exceptions can contain private context content.
  console.error(
    `browser: ${stage} prerequisite validation failed; no tests skipped`,
  );
  process.exitCode = 1;
});
