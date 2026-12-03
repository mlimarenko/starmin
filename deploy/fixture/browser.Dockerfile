# syntax=docker/dockerfile:1.7
# Build before entering the isolated fixture network; no packages are fetched at runtime.
FROM mcr.microsoft.com/playwright:v1.64.1-noble@sha256:2f05f8a734509a7b3f26a912639488ee08f58a7b292d14d62271bcff9038768f

RUN apt-get update \
    && apt-get install -y --no-install-recommends libnss3-tools \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN npm ci \
    && node --input-type=module -e 'import { chromium } from "@playwright/test"; const browser = await chromium.launch({ headless: true }); await browser.close();'

# Explicit copies exclude host node_modules, caches, generated SPA builds and private runtime.
COPY web/tsconfig.json web/playwright.config.ts ./
COPY web/tests/ ./tests/
COPY web/src/api/user-generated/ ./src/api/user-generated/
COPY web/src/i18n/index.ts web/src/i18n/en.json web/src/i18n/ru.json ./src/i18n/
COPY web/src/user/api.ts ./src/user/api.ts
COPY backend/openapi.yaml backend/openapi-user.yaml /app/backend/
COPY deploy/fixture/browser.mjs /app/deploy/fixture/browser.mjs

# Discover the baked specs before provisioning any native services or credentials.
RUN npx --no-install playwright test --list

ENV HOME=/browser-runtime
USER 1000:1000
ENTRYPOINT ["node", "/app/deploy/fixture/browser.mjs"]
