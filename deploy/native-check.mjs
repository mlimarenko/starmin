#!/usr/bin/env node
/**
 * Native acceptance entry point — one automatic lifecycle, no external prerequisites.
 *
 * This is the canonical `native:acceptance` command. It does NOT ask the operator for a config
 * directory, passwords, users or a Stalwart config: `deploy/fixture/runtime.mjs` generates the
 * whole isolated fixture (unique project, owner-only runtime dir, local CA, secrets, native
 * principals, public client, seeds) and this file only:
 *   1. validates the EXACT CI artifacts passed in — the `starmin` binary and the two SPA roots,
 *      each with `index.html`, plus the backend/frontend source-sha manifests equal to
 *      `STARMIN_EXPECTED_SOURCE_SHA`, and verifies the binary against backend.sha256;
 *   2. runs the fixture lifecycle through the controller (bounded `docker compose up --wait`);
 *   3. runs the browser acceptance through the Compose `browser` service, whose screenshots land
 *      in the persistent fixture `evidence/` directory;
 *   4. tears the fixture down in `finally`, always, for its own project only.
 *
 * The fixture uses the pinned official Stalwart image and exact CI artifacts.
 * Required environment (paths and a source SHA; no secret is accepted here):
 *   STARMIN_BINARY                 path to the exact pipeline `starmin` binary (no rebuild)
 *   STARMIN_ADMIN_STATIC_DIR       path to the CI admin SPA root (contains index.html)
 *   STARMIN_USER_STATIC_DIR        path to the CI user SPA root (contains index.html)
 *   STARMIN_EXPECTED_SOURCE_SHA    the pipeline commit both manifests must equal
 * Optional:
 *   STARMIN_BINARY_SHA256          expected sha256 of STARMIN_BINARY
 *   STARMIN_KEEP_FIXTURE=1         do not tear the fixture down after the run
 *   STARMIN_RUN_BROWSER=1          run the Compose browser service (default: run it)
 */
import { createHash } from "node:crypto";
import { readFile, stat, realpath } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  bootstrap,
  runFixture,
  downFixture,
  compose,
  composeEnvironment,
  captureRuntimeDiagnostics,
  env,
  fixtureAcceptance,
} from "./fixture/runtime.mjs";

const here = dirname(fileURLToPath(import.meta.url));

export function required(name, settings = process.env) {
  const value = settings[name];
  if (!value)
    throw new Error(
      `${name} is required (the exact CI artifact must be passed in)`,
    );
  return value;
}

export async function sha256File(path) {
  return createHash("sha256")
    .update(await readFile(path))
    .digest("hex");
}

/** Validate the provided CI artifact: binary, both SPA roots and the source-sha manifests. */
export async function validateArtifacts(settings = process.env) {
  const binary = await realpath(required("STARMIN_BINARY", settings)).catch(
    () => {
      throw new Error(
        "STARMIN_BINARY does not exist; the exact CI artifact must be provided",
      );
    },
  );
  if (!(await stat(binary)).isFile())
    throw new Error("STARMIN_BINARY must be a regular file");
  const root = dirname(dirname(binary));
  const artifacts = join(root, ".ci-artifacts");
  if (binary !== join(artifacts, "starmin")) {
    throw new Error("STARMIN_BINARY must belong to the pipeline artifact tree");
  }
  const binarySha256 = await sha256File(binary);
  const expectedBinary = settings.STARMIN_BINARY_SHA256;
  if (expectedBinary && expectedBinary !== binarySha256) {
    throw new Error(
      "STARMIN_BINARY sha256 does not match STARMIN_BINARY_SHA256",
    );
  }

  const expectedSource = required("STARMIN_EXPECTED_SOURCE_SHA", settings);
  if (!/^[a-f0-9]{40}$/.test(expectedSource))
    throw new Error("Expected source must be a full commit SHA");
  for (const [name, surface] of [
    ["STARMIN_ADMIN_STATIC_DIR", "admin"],
    ["STARMIN_USER_STATIC_DIR", "user"],
  ]) {
    const surfaceRoot = await realpath(required(name, settings)).catch(
      () => "",
    );
    const index = await stat(join(surfaceRoot, "index.html")).catch(() => null);
    if (surfaceRoot !== join(artifacts, surface) || !index?.isFile()) {
      throw new Error(`${name} must be the matching pipeline SPA artifact`);
    }
  }
  for (const file of ["backend.source-sha", "frontend.source-sha"]) {
    const value = (
      await readFile(join(artifacts, file), "utf8").catch(() => "")
    ).trim();
    if (value !== expectedSource) {
      throw new Error(
        `${file} is missing or does not match the expected source`,
      );
    }
  }
  const checksum = await readFile(
    join(artifacts, "backend.sha256"),
    "utf8",
  ).catch(() => "");
  if (
    !/^[a-f0-9]{64}\s+\S+\n?$/.test(checksum) ||
    checksum.slice(0, 64) !== binarySha256
  ) {
    throw new Error("backend.sha256 is missing or does not match the binary");
  }
  console.log(
    `artifact verified: binary sha256 ${binarySha256}; source ${expectedSource}`,
  );
  return { binary, binarySha256, expectedSource, root };
}

/** Validate the baked browser before any native service is provisioned. */
export async function buildBrowser(summary) {
  await compose(
    ["build", "browser"],
    { ...composeEnvironment(summary), BUILDKIT_PROGRESS: "plain" },
    { phase: "browser-build" },
  );
}

/** Run the Compose browser service; its evidence volume is the fixture's persistent directory. */
export async function runBrowser(summary) {
  await compose(
    [
      "up",
      "--exit-code-from",
      "browser",
      "--abort-on-container-exit",
      "browser",
    ],
    composeEnvironment(summary),
    { phase: "browser" },
  );
}

export async function validateAcceptanceInputs(settings = process.env) {
  const acceptance = fixtureAcceptance(settings);
  return { acceptance, artifacts: await validateArtifacts(settings) };
}

async function main() {
  const inputs = await validateAcceptanceInputs();
  if (inputs.artifacts)
    process.env.STARMIN_CANDIDATE_DIR = inputs.artifacts.root;
  const summary = await bootstrap(inputs.acceptance);
  console.log(
    `fixture project ${summary.project}; runtime directory ${summary.dir}`,
  );
  let failure = null;
  const browserEnabled = env("STARMIN_RUN_BROWSER", "1") === "1";
  try {
    if (browserEnabled) await buildBrowser(summary);
    await runFixture(summary);
    if (browserEnabled) {
      await runBrowser(summary);
      console.log(`browser evidence: ${join(summary.dir, "evidence")}`);
    } else {
      console.log(
        "Fixture setup complete; native browser acceptance was not run",
      );
    }
    console.log(
      `native fixture completed (${summary.acceptance.mode}); runtime directory ${summary.dir}`,
    );
  } catch (error) {
    failure = error;
    throw error;
  } finally {
    if (failure) {
      await captureRuntimeDiagnostics(summary).catch(() => {
        console.error("fixture runtime diagnostics unavailable");
      });
    }
    if (env("STARMIN_KEEP_FIXTURE", "0") !== "1") {
      await downFixture(summary);
    } else if (failure) {
      console.error("fixture kept for inspection (STARMIN_KEEP_FIXTURE=1)");
    }
  }
}

if (
  process.argv[1] &&
  import.meta.url === new URL(`file://${process.argv[1]}`).href
) {
  main().catch((error) => {
    console.error(`native check failed: ${error.message}`);
    process.exitCode = 1;
  });
}
