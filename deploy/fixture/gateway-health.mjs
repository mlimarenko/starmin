#!/usr/bin/env node
// Exercise verified TLS and both application listeners through the actual gateway.
try {
  const checks = await Promise.all(
    ["https://webmail.example.com", "https://admin.example.com"].map(
      async (origin) => {
        const response = await fetch(`${origin}/api/v1/health`, {
          signal: AbortSignal.timeout(4000),
        });
        const body = await response.json();
        return response.ok && body.database === true;
      },
    ),
  );
  process.exit(checks.every(Boolean) ? 0 : 1);
} catch {
  process.exit(1);
}
