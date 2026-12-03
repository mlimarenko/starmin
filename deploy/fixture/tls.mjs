import { readFile, stat } from "node:fs/promises";
import { createPrivateKey, X509Certificate } from "node:crypto";

const names = ["admin.example.com", "mail.example.com", "webmail.example.com"];

/** Validate fixture material without exposing PEM, private keys or parser errors. */
export async function readFixtureTls({ certFile, keyFile }) {
  try {
    const [certInfo, keyInfo] = await Promise.all([
      stat(certFile),
      stat(keyFile),
    ]);
    if (
      !certInfo.isFile() ||
      !keyInfo.isFile() ||
      certInfo.size > 65536 ||
      keyInfo.size > 65536
    ) {
      throw new Error("invalid files");
    }
    if (keyInfo.mode & 0o077) throw new Error("private key permissions");
    const [cert, key] = await Promise.all([
      readFile(certFile, "utf8"),
      readFile(keyFile, "utf8"),
    ]);
    const parsed = new X509Certificate(cert);
    const actualNames = parsed.subjectAltName?.split(", ").sort();
    if (
      JSON.stringify(actualNames) !==
      JSON.stringify(names.map((name) => `DNS:${name}`))
    ) {
      throw new Error("invalid SANs");
    }
    if (
      parsed.ca ||
      Date.parse(parsed.validFrom) > Date.now() ||
      Date.parse(parsed.validTo) <= Date.now()
    ) {
      throw new Error("invalid validity");
    }
    if (!parsed.checkPrivateKey(createPrivateKey(key)))
      throw new Error("key mismatch");
    return { cert, key, fingerprint256: parsed.fingerprint256 };
  } catch {
    // Native/OpenSSL errors can include secret input; expose only the fixture contract.
    throw new Error(
      "Fixture TLS requires a valid matching owner-only key and certificate with exactly the three fixture DNS SANs",
    );
  }
}

/** Configure the fixture's registry TLS through authenticated management JMAP. */
export async function configureNativeTls({ call, certFile, keyFile }) {
  const { cert, key, fingerprint256 } = await readFixtureTls({
    certFile,
    keyFile,
  });
  const invoke = async (method, args) => {
    try {
      return await call(method, args);
    } catch {
      // The transport may attach the request (including privateKey) to its error.
      throw new Error(`Native TLS management failed: ${method}`);
    }
  };
  const system = await invoke("x:SystemSettings/get", {
    // Native Id::singleton() encodes as "singleton". Enumeration omits an
    // unpersisted default; an explicit get materializes its native default.
    ids: ["singleton"],
    properties: ["id", "defaultCertificateId"],
  });
  if (system?.list?.length !== 1 || !system.list[0].id)
    throw new Error("Native TLS requires one discovered SystemSettings object");
  const listeners = await invoke("x:NetworkListener/get", {
    ids: null,
    properties: ["id", "protocol", "bind", "useTls", "implicitTls"],
  });
  const https = listeners?.list?.filter(
    (listener) =>
      listener.protocol === "http" &&
      Object.keys(listener.bind ?? {}).some((address) =>
        address.endsWith(":443"),
      ),
  );
  if (https?.length !== 1 || !https[0].id) {
    throw new Error(
      "Native TLS requires one existing HTTP listener on port 443; the fixture controller must configure it and restart Stalwart",
    );
  }
  const previous = await invoke("x:Certificate/get", {
    ids: null,
    properties: ["id", "subjectAlternativeNames"],
  });
  if (
    !Array.isArray(previous?.list) ||
    previous.list.some((item) => typeof item.id !== "string")
  )
    throw new Error("Native TLS certificate discovery was not confirmed");
  const created = await invoke("x:Certificate/set", {
    create: {
      fixture: {
        certificate: { "@type": "Text", value: cert },
        privateKey: { "@type": "Text", secret: key },
      },
    },
  });
  const certificateId = created?.created?.fixture?.id;
  if (typeof certificateId !== "string" || !certificateId)
    throw new Error("Native TLS certificate creation was not confirmed");
  const systemId = system.list[0].id;
  const settings = await invoke("x:SystemSettings/set", {
    update: { [systemId]: { defaultCertificateId: certificateId } },
  });
  if (!Object.hasOwn(settings?.updated ?? {}, systemId))
    throw new Error("Native TLS default certificate update was not confirmed");
  // This dedicated fixture has one CA-signed certificate. Stalwart prefers the
  // longest-lived certificate for each SAN, so merely setting the default does
  // not replace a longer-lived bootstrap self-signed certificate for SNI.
  const oldIds = previous.list.map((item) => item.id);
  if (oldIds.length) {
    const removed = await invoke("x:Certificate/set", { destroy: oldIds });
    if (oldIds.some((id) => !removed?.destroyed?.includes(id)))
      throw new Error(
        "Native TLS bootstrap certificate removal was not confirmed",
      );
  }
  const listenerId = https[0].id;
  const listener = await invoke("x:NetworkListener/set", {
    update: { [listenerId]: { useTls: true, implicitTls: true } },
  });
  if (!Object.hasOwn(listener?.updated ?? {}, listenerId))
    throw new Error("Native HTTPS listener update was not confirmed");
  for (const action of ["ReloadSettings", "ReloadTlsCertificates"]) {
    const response = await invoke("x:Action/set", {
      create: { reload: { "@type": action } },
    });
    if (!Object.hasOwn(response?.created ?? {}, "reload"))
      throw new Error(`Native TLS ${action} was not confirmed`);
  }
  // Only public identity escapes this boundary, never native responses or key material.
  return { certificateId, listenerId, fingerprint256 };
}
