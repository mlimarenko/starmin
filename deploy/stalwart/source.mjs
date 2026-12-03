import { readFile } from "node:fs/promises";

/** Validate committed upstream provenance without exposing rejected values. */
export function validateNativeSource(source) {
  const keys = ["repository", "revision", "version", "fixtureImage"];
  if (
    !source ||
    Array.isArray(source) ||
    typeof source !== "object" ||
    Object.keys(source).length !== keys.length ||
    !keys.every((key) => typeof source[key] === "string") ||
    !/^[a-f0-9]{40}$/.test(source.revision) ||
    !/^\d+\.\d+\.\d+$/.test(source.version) ||
    !/^[a-z0-9][a-z0-9._:/-]*@sha256:[a-f0-9]{64}$/.test(source.fixtureImage)
  ) {
    throw new Error(
      "Native source requires exact version, revision and immutable fixture image",
    );
  }
  let repository;
  try {
    repository = new URL(source.repository);
  } catch {
    throw new Error(
      "Native source repository must be a public HTTPS GitHub URL",
    );
  }
  if (
    repository.protocol !== "https:" ||
    repository.hostname !== "github.com" ||
    repository.port ||
    repository.username ||
    repository.password ||
    repository.search ||
    repository.hash ||
    !/^\/[a-zA-Z0-9_-]+\/[a-zA-Z0-9_.-]+\.git$/.test(repository.pathname)
  ) {
    throw new Error(
      "Native source repository must be a public HTTPS GitHub URL",
    );
  }
  return Object.freeze({ ...source });
}

export const nativeSource = validateNativeSource(
  JSON.parse(await readFile(new URL("./source.json", import.meta.url), "utf8")),
);

/** The fixture accepts only the reviewed upstream release identity. */
export function nativeImageLabels() {
  return Object.freeze({
    "org.opencontainers.image.revision": nativeSource.revision,
  });
}
