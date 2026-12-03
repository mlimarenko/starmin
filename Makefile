CARGO ?= cargo

.PHONY: check backend-check web-check openapi public-check native-check browser-check

check: public-check backend-check web-check

public-check:
	node web/public-source.mjs

# Run an isolated native fixture against the supplied pipeline binary and SPAs.
native-check:
	node deploy/native-check.mjs

browser-check:
	cd web && npx playwright test

backend-check:
	cd backend && $(CARGO) fmt --check && $(CARGO) clippy --all-targets -- -D warnings -D clippy::pedantic && $(CARGO) test

web-check:
	cd web && npm ci && npm run typecheck && npm run lint && npm test && npm run build

# API contract: backend/openapi.yaml is committed; the web client is generated from it.
openapi:
	cd backend && $(CARGO) run -q -- emit-openapi > openapi.yaml.tmp && mv openapi.yaml.tmp openapi.yaml
	cd backend && $(CARGO) run -q -- emit-user-openapi > openapi-user.yaml.tmp && mv openapi-user.yaml.tmp openapi-user.yaml
	cd web && npm run openapi:gen
