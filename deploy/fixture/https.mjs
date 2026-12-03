#!/usr/bin/env node
import { createServer } from "node:https";
import { request } from "node:http";
import { Transform } from "node:stream";
import { pathToFileURL } from "node:url";
import { readFixtureTls } from "./tls.mjs";

// Match the personal API's 36 MiB body allowance for base64-encoded 25 MiB attachments.
const maxBytes = 36 * 1024 * 1024;
const hopHeaders = [
  "connection",
  "keep-alive",
  "proxy-authenticate",
  "proxy-authorization",
  "te",
  "trailer",
  "transfer-encoding",
  "upgrade",
];

/** Exact fixture authorities only; no request-controlled upstream or port. */
export function gatewayPort(host) {
  if (typeof host !== "string") return null;
  const authority = host.toLowerCase();
  if (
    authority === "webmail.example.com" ||
    authority === "webmail.example.com:443"
  )
    return 8081;
  if (
    authority === "admin.example.com" ||
    authority === "admin.example.com:443"
  )
    return 8080;
  return null;
}

function headersWithoutHopByHop(headers) {
  const result = { ...headers };
  const nominated = String(headers.connection ?? "")
    .toLowerCase()
    .split(",")
    .map((name) => name.trim());
  for (const name of [...hopHeaders, ...nominated]) delete result[name];
  return result;
}

function boundedStream() {
  let size = 0;
  return new Transform({
    transform(chunk, encoding, done) {
      size += chunk.length;
      done(
        size > maxBytes ? new Error("Fixture stream limit exceeded") : null,
        chunk,
      );
    },
  });
}

/** Internal fixture gateway; mail.example.com always connects directly to native TLS. */
export async function createFixtureGateway({ certFile, keyFile }) {
  const { cert, key } = await readFixtureTls({ certFile, keyFile });
  const server = createServer(
    { cert, key, minVersion: "TLSv1.2", maxHeaderSize: 16384 },
    (incoming, outgoing) => {
      const port = gatewayPort(incoming.headers.host);
      // Reject absolute-form and authority-form request targets, never reinterpret URLs.
      if (
        !port ||
        !incoming.url?.startsWith("/") ||
        incoming.url.startsWith("//")
      ) {
        outgoing.writeHead(421, { connection: "close" }).end();
        return;
      }
      if (Number(incoming.headers["content-length"]) > maxBytes) {
        outgoing.writeHead(413, { connection: "close" }).end();
        return;
      }
      const headers = headersWithoutHopByHop(incoming.headers);
      // Preserve the browser's original authority and origin, even if nominated as hop headers.
      headers.host = incoming.headers.host;
      if (incoming.headers.origin !== undefined)
        headers.origin = incoming.headers.origin;
      // The application sees the public TLS scheme, not the internal transport.
      headers["x-forwarded-proto"] = "https";
      delete headers.forwarded;
      delete headers["x-forwarded-host"];
      const upstream = request({
        hostname: "candidate",
        port,
        method: incoming.method,
        path: incoming.url,
        headers,
        agent: false,
      });
      const upload = boundedStream();
      let download;
      let response;
      let failed = false;
      const fail = (status) => {
        if (failed || outgoing.writableFinished) return;
        failed = true;
        if (status === 502 || status === 504)
          console.error(`Fixture gateway upstream failure (status ${status})`);
        upstream.destroy();
        response?.destroy();
        upload.destroy();
        download?.destroy();
        if (!outgoing.headersSent)
          outgoing.writeHead(status, { connection: "close" }).end();
        else outgoing.destroy();
      };
      upstream.on("error", () => fail(502));
      upstream.setTimeout(30000, () => fail(504));
      upload.on("error", () => fail(413));
      incoming.on("aborted", () => fail(400));
      incoming.on("error", () => fail(400));
      outgoing.on("close", () => {
        upstream.destroy();
        response?.destroy();
        upload.destroy();
        download?.destroy();
      });
      upstream.on("response", (nativeResponse) => {
        response = nativeResponse;
        outgoing.writeHead(
          response.statusCode,
          headersWithoutHopByHop(response.headers),
        );
        download = boundedStream();
        response.on("error", () => fail(502));
        response.on("aborted", () => fail(502));
        download.on("error", () => fail(502));
        response.pipe(download).pipe(outgoing);
      });
      incoming.pipe(upload).pipe(upstream);
    },
  );
  server.requestTimeout = 30000;
  server.headersTimeout = 15000;
  server.timeout = 30000;
  server.on("timeout", (socket) => socket.destroy());
  server.on("upgrade", (_request, socket) => socket.destroy());
  return server;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  try {
    const server = await createFixtureGateway({
      certFile:
        process.env.STARMIN_FIXTURE_CERT_FILE ?? "/fixture/certs/server.crt",
      keyFile:
        process.env.STARMIN_FIXTURE_KEY_FILE ?? "/fixture/certs/server.key",
    });
    server.on("error", () => {
      console.error("Fixture HTTPS gateway failed");
      process.exitCode = 1;
    });
    server.listen(443, "0.0.0.0");
    for (const signal of ["SIGINT", "SIGTERM"])
      process.on(signal, () => {
        server.close();
        server.closeAllConnections();
      });
  } catch {
    console.error("Fixture HTTPS gateway TLS configuration failed");
    process.exitCode = 1;
  }
}
