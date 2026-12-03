/** Obtain genuine fixture-user OAuth credentials from the native server.
 * The native login UI submits AuthCode JSON to /api/auth, not a password grant.
 * This module never follows the application callback or creates application sessions.
 */
import { createHash, randomBytes } from "node:crypto";

export const fixtureUserScopes = Object.freeze([
  "openid",
  "offline_access",
  "urn:ietf:params:oauth:scope:mail",
  "urn:ietf:params:oauth:scope:contacts",
  "urn:ietf:params:oauth:scope:calendars",
]);

// Supported by native discovery, but requested only when the caller's client
// registration permits them. The fixture public client registers the defaults above.
const supportedScopes = [...fixtureUserScopes];

const core = "urn:ietf:params:jmap:core";
const mail = "urn:ietf:params:jmap:mail";
const submission = "urn:ietf:params:jmap:submission";

function originUrl(value) {
  let url;
  try {
    url = new URL(value);
  } catch {
    throw new Error("invalid fixture OAuth origin");
  }
  if (
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/"
  ) {
    throw new Error("invalid fixture OAuth origin");
  }
  return url;
}

function nativeEndpoint(value, origin, path) {
  let url;
  try {
    url = new URL(value, origin);
  } catch {
    throw new Error("invalid native OAuth endpoint");
  }
  if (
    url.origin !== origin.origin ||
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    (path && url.pathname !== path)
  )
    throw new Error("invalid native OAuth endpoint");
  return url;
}

async function nativeJson(url, stage, options = {}) {
  let response;
  try {
    response = await fetch(url, {
      ...options,
      redirect: "error",
      signal: AbortSignal.timeout(15_000),
    });
  } catch {
    // Never attach fetch's cause or a native response: OAuth queries and bodies are credentials.
    throw new Error(`native fixture ${stage} request failed`);
  }
  const limit = 1024 * 1024;
  const length = response.headers.get("content-length");
  if (length && Number(length) > limit)
    throw new Error(`native fixture ${stage} response too large`);
  let text = "";
  try {
    let size = 0;
    const decoder = new TextDecoder();
    for await (const chunk of response.body) {
      size += chunk.byteLength;
      if (size > limit) throw new Error("bounded response exceeded");
      text += decoder.decode(chunk, { stream: true });
    }
    text += decoder.decode();
    const body = JSON.parse(text);
    if (!body || typeof body !== "object" || Array.isArray(body))
      throw new Error("invalid response shape");
  } catch {
    throw new Error(
      `native fixture ${stage} ${response.ok ? "invalid response" : `HTTP ${response.status}`}`,
    );
  }
  const body = JSON.parse(text);
  if (!response.ok) {
    const known = [
      "invalid_request",
      "invalid_client",
      "invalid_scope",
      "invalid_grant",
      "access_denied",
      "unauthorized_client",
      "unsupported_response_type",
      "invalid_redirect_uri",
    ];
    const code = known.includes(body.error) ? ` (${body.error})` : "";
    throw new Error(`native fixture ${stage} HTTP ${response.status}${code}`);
  }
  return { body, status: response.status };
}

function scopeSet(value) {
  return typeof value === "string"
    ? new Set(value.split(/\s+/).filter(Boolean))
    : new Set();
}

/** Secrets are returned only to the runtime caller, which must store them owner-only. */
export async function authenticateFixtureUser({
  nativeOrigin,
  clientId,
  redirectUri,
  login,
  password,
  scopes = fixtureUserScopes,
  expectedAccountId,
}) {
  const origin = originUrl(nativeOrigin);
  let callback;
  try {
    callback = new URL(redirectUri);
  } catch {
    throw new Error("invalid fixture OAuth callback");
  }
  if (
    callback.protocol !== "https:" ||
    callback.username ||
    callback.password ||
    callback.search ||
    callback.hash ||
    callback.pathname !== "/api/v1/auth/sso/callback"
  )
    throw new Error("invalid fixture OAuth callback");
  if (
    ![clientId, login, password].every(
      (value) =>
        typeof value === "string" && value.length > 0 && value.length <= 8192,
    ) ||
    login.includes("%") ||
    /[\r\n\0]/.test(login) ||
    !Array.isArray(scopes) ||
    scopes.length === 0 ||
    new Set(scopes).size !== scopes.length ||
    scopes.some((scope) => !supportedScopes.includes(scope)) ||
    !scopes.includes("openid") ||
    (expectedAccountId !== undefined &&
      (typeof expectedAccountId !== "string" || !expectedAccountId))
  ) {
    throw new Error("invalid fixture OAuth input");
  }

  const { body: metadata } = await nativeJson(
    new URL("/.well-known/openid-configuration", origin),
    "discovery",
  );
  if (
    originUrl(metadata.issuer).origin !== origin.origin ||
    !metadata.grant_types_supported?.includes("authorization_code") ||
    !metadata.response_types_supported?.includes("code") ||
    !metadata.token_endpoint_auth_methods_supported?.includes("none") ||
    !metadata.code_challenge_methods_supported?.includes("S256") ||
    scopes.some((scope) => !metadata.scopes_supported?.includes(scope))
  ) {
    throw new Error("native fixture incompatible OAuth discovery");
  }
  nativeEndpoint(metadata.authorization_endpoint, origin, "/login");
  const tokenEndpoint = nativeEndpoint(
    metadata.token_endpoint,
    origin,
    "/auth/token",
  );
  const jwksEndpoint = nativeEndpoint(
    metadata.jwks_uri,
    origin,
    "/auth/jwks.json",
  );
  nativeEndpoint(metadata.userinfo_endpoint, origin, "/auth/userinfo");
  const { body: jwks } = await nativeJson(jwksEndpoint, "JWKS");
  if (
    !Array.isArray(jwks.keys) ||
    jwks.keys.length === 0 ||
    jwks.keys.some(
      (key) =>
        !key || typeof key.kid !== "string" || !["RSA", "EC"].includes(key.kty),
    )
  ) {
    throw new Error("native fixture invalid JWKS");
  }

  const verifier = randomBytes(32).toString("base64url");
  const nonce = randomBytes(32).toString("base64url");
  const state = randomBytes(32).toString("base64url");
  const challenge = createHash("sha256").update(verifier).digest("base64url");
  const query = new URLSearchParams({
    response_type: "code",
    client_id: clientId,
    redirect_uri: callback.href,
    scope: scopes.join(" "),
    state,
    nonce,
    code_challenge: challenge,
    code_challenge_method: "S256",
  });
  const { body: authorization } = await nativeJson(
    new URL("/api/auth", origin),
    "authorization",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        type: "authCode",
        accountName: login,
        accountSecret: password,
        query: query.toString(),
        consent: true,
      }),
    },
  );
  let location;
  const responseType = [
    "authenticated",
    "redirect",
    "invalid",
    "verified",
    "denied",
    "mfaRequired",
    "consentRequired",
    "expired",
    "failure",
  ].includes(authorization.type)
    ? authorization.type
    : "unknown";
  try {
    if (
      authorization.type !== "authenticated" ||
      typeof authorization.location !== "string" ||
      authorization.location.length > 16384
    )
      throw new Error();
    location = new URL(authorization.location);
  } catch {
    throw new Error(`native fixture authorization declined (${responseType})`);
  }
  const params = location.searchParams;
  const code = params.get("code");
  if (
    location.origin !== callback.origin ||
    location.pathname !== callback.pathname ||
    location.username ||
    location.password ||
    location.hash ||
    [...params.keys()].some((key) => !["code", "state", "iss"].includes(key)) ||
    ["code", "state", "iss"].some((key) => params.getAll(key).length !== 1) ||
    params.get("state") !== state ||
    params.get("iss") !== metadata.issuer ||
    !code ||
    code.length > 8192
  ) {
    throw new Error("native fixture authorization callback invalid");
  }
  const { body: tokens, status: tokenStatus } = await nativeJson(
    tokenEndpoint,
    "code exchange",
    {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "authorization_code",
        client_id: clientId,
        redirect_uri: callback.href,
        code,
        code_verifier: verifier,
      }),
    },
  );
  const granted = scopeSet(tokens.scope);
  // Native OAuthResponse omits absent scope and can grant a registered subset.
  // Scope metadata is not proof of mail authority; the own-primary JMAP check below is.
  const invalidScope =
    Object.hasOwn(tokens, "scope") &&
    (typeof tokens.scope !== "string" ||
      granted.size === 0 ||
      [...granted].some((scope) => !supportedScopes.includes(scope)));
  const invalidField =
    typeof tokens.access_token !== "string" ||
    !tokens.access_token ||
    tokens.access_token.length > 16384
      ? "access_token"
      : typeof tokens.token_type !== "string" ||
          tokens.token_type.toLowerCase() !== "bearer"
        ? "token_type"
        : !Number.isSafeInteger(tokens.expires_in) || tokens.expires_in <= 0
          ? "expires_in"
          : tokens.refresh_token !== undefined &&
              tokens.refresh_token !== null &&
              (typeof tokens.refresh_token !== "string" ||
                !tokens.refresh_token)
            ? "refresh_token"
            : invalidScope
              ? "scope"
              : null;
  if (invalidField) {
    // Only recognized field names and fixed classifications: never echo response values.
    const keys = [
      "access_token",
      "token_type",
      "expires_in",
      "refresh_token",
      "id_token",
      "scope",
      "error",
    ]
      .filter((key) => Object.hasOwn(tokens, key))
      .join(",");
    const tokenType =
      typeof tokens.token_type === "string" &&
      tokens.token_type.toLowerCase() === "bearer"
        ? "bearer"
        : "invalid";
    throw new Error(
      `native fixture invalid token exchange: field=${invalidField}; HTTP=${tokenStatus}; tokenType=${tokenType}; keys=${keys}`,
    );
  }
  const headers = { authorization: `Bearer ${tokens.access_token}` };
  const { body: session } = await nativeJson(
    new URL("/jmap/session", origin),
    "personal session",
    { headers },
  );
  const accountId = session.primaryAccounts?.[mail];
  if (
    typeof accountId !== "string" ||
    !accountId ||
    typeof session.username !== "string" ||
    !session.username ||
    session.accounts?.[accountId]?.isPersonal !== true ||
    !session.accounts[accountId].accountCapabilities?.[mail] ||
    session.primaryAccounts?.[submission] !== accountId ||
    (expectedAccountId !== undefined && accountId !== expectedAccountId)
  ) {
    const failure =
      typeof accountId !== "string" || !accountId
        ? "mail"
        : typeof session.username !== "string" || !session.username
          ? "username"
          : session.accounts?.[accountId]?.isPersonal !== true
            ? "personal"
            : !session.accounts[accountId].accountCapabilities?.[mail]
              ? "capability"
              : session.primaryAccounts?.[submission] !== accountId
                ? "submission"
                : "identity";
    throw new Error(
      `native fixture personal account binding mismatch (${failure})`,
    );
  }
  const api = nativeEndpoint(session.apiUrl, origin);
  const { body: identities } = await nativeJson(api, "personal identities", {
    method: "POST",
    headers: { ...headers, "content-type": "application/json" },
    body: JSON.stringify({
      using: [core, mail, submission],
      methodCalls: [
        [
          "Identity/get",
          { accountId, ids: null, properties: ["id", "email"] },
          "fixture-identity",
        ],
      ],
    }),
  });
  const tuple = identities.methodResponses?.[0];
  if (
    identities.methodResponses?.length !== 1 ||
    tuple?.[0] !== "Identity/get" ||
    tuple?.[2] !== "fixture-identity" ||
    tuple[1]?.accountId !== accountId ||
    !Array.isArray(tuple[1]?.list)
  ) {
    throw new Error("native fixture invalid personal identities");
  }
  const email = tuple[1].list.find(
    (identity) =>
      typeof identity.email === "string" &&
      /^[^\s@<>]+@[^\s@<>]+$/.test(identity.email),
  )?.email;
  if (!email)
    throw new Error("native fixture has no valid personal identity address");
  return {
    accessToken: tokens.access_token,
    ...(tokens.refresh_token ? { refreshToken: tokens.refresh_token } : {}),
    accountId,
    email,
    login,
  };
}
