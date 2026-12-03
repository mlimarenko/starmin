#!/usr/bin/env node
/**
 * Candidate healthcheck: the exact CI binary must answer the personal health endpoint on its own
 * HTTP listeners. Used by `docker compose up --wait`, so the runner relies on the built-in Compose
 * wait instead of its own retry loop.
 */
import { request } from "node:http";
import { pathToFileURL } from "node:url";

function authority(value) {
  if (!value) throw new Error("Missing configured fixture origin");
  const origin = new URL(value);
  if (
    origin.protocol !== "https:" ||
    origin.username ||
    origin.password ||
    origin.pathname !== "/" ||
    origin.search ||
    origin.hash
  )
    throw new Error("Invalid configured fixture origin");
  return origin.host;
}

async function ok(url, host) {
  return new Promise((resolve) => {
    // Node's fetch may replace Host with the loopback URL authority. The HTTP
    // transport must send the configured authority unchanged, just like the gateway.
    const probe = request(
      url,
      { headers: { host }, signal: AbortSignal.timeout(4000), agent: false },
      (response) => {
        if (response.statusCode < 200 || response.statusCode >= 300) {
          response.destroy();
          resolve(false);
          return;
        }
        let body = "";
        response.setEncoding("utf8");
        response.on("data", (chunk) => {
          body += chunk;
          if (Buffer.byteLength(body) > 65536) {
            response.destroy();
            resolve(false);
          }
        });
        response.on("error", () => resolve(false));
        response.on("aborted", () => resolve(false));
        response.on("end", () => {
          try {
            resolve(JSON.parse(body)?.database === true);
          } catch {
            resolve(false);
          } // A malformed health document never admits readiness.
        });
      },
    );
    probe.on("error", () => resolve(false));
    probe.end();
  });
}

export async function checkCandidateHealth({
  userOrigin,
  adminOrigin,
  userUrl,
  adminUrl,
}) {
  let userOk = false;
  let adminOk = false;
  try {
    const userHost = authority(userOrigin);
    const adminHost = authority(adminOrigin);
    [userOk, adminOk] = await Promise.all([
      ok(userUrl, userHost),
      ok(adminUrl, adminHost),
    ]);
  } catch {
    // Invalid configuration fails readiness without exposing the supplied origin.
  }
  return { userOk, adminOk, healthy: userOk && adminOk };
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  const { userOk, adminOk, healthy } = await checkCandidateHealth({
    userOrigin: process.env.STARMIN_FIXTURE_USER_ORIGIN,
    adminOrigin: process.env.STARMIN_FIXTURE_ADMIN_ORIGIN,
    userUrl: "http://127.0.0.1:8081/api/v1/health",
    adminUrl: "http://127.0.0.1:8080/api/v1/health",
  });
  if (healthy) console.log("candidate healthy");
  else console.error(`candidate not healthy (user=${userOk} admin=${adminOk})`);
  process.exitCode = healthy ? 0 : 1;
}
