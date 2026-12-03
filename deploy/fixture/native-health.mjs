#!/usr/bin/env node
import { createServer } from "node:http";
import { pathToFileURL } from "node:url";

/** One finite native readiness request; Compose owns retries and the startup deadline. */
export async function checkNativeHealth(fetchRequest = fetch) {
  try {
    const response = await fetchRequest("http://stalwart:8080/healthz/live", {
      signal: AbortSignal.timeout(4000),
      redirect: "error",
    });
    const healthy = response.status === 200;
    await response.body?.cancel();
    return healthy;
  } catch {
    return false;
  }
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  if (process.argv[2] === "serve") {
    createServer(async (request, response) => {
      const healthy = request.url === "/ready" && (await checkNativeHealth());
      response.writeHead(healthy ? 200 : 503);
      response.end();
    }).listen(8090, "127.0.0.1");
  } else if (process.argv[2] === "check") {
    try {
      const response = await fetch("http://127.0.0.1:8090/ready", {
        signal: AbortSignal.timeout(4500),
        redirect: "error",
      });
      await response.body?.cancel();
      process.exitCode = response.status === 200 ? 0 : 1;
    } catch {
      process.exitCode = 1;
    }
  } else {
    process.exitCode = 1;
  }
}
