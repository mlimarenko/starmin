# syntax=docker/dockerfile:1.7
# starmin image: the backend binary serves the API and the built web UI.

FROM node:24-trixie-slim AS web
WORKDIR /src/web
COPY web/.npmrc web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
COPY backend/openapi.yaml /src/backend/openapi.yaml
COPY backend/openapi-user.yaml /src/backend/openapi-user.yaml
RUN npm run build

FROM rust:1.100.0-trixie AS backend
WORKDIR /src/backend
COPY backend/ ./
RUN cargo build --release --locked

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:e792ab3d241a468a4fd7519ddbbebe66b49b5f365771716ea688ad40b6c6f1c2 AS runtime-base

FROM runtime-base AS runtime
COPY --from=backend /src/backend/target/release/starmin /usr/local/bin/starmin
COPY --from=backend /src/backend/config /app/config
COPY --from=web /src/web/dist /app/web
ENV STARMIN_CONFIG_DIR=/app/config
WORKDIR /app
USER 10001:10001
EXPOSE 8080 8081
HEALTHCHECK --interval=30s --timeout=5s CMD ["/usr/local/bin/starmin", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/starmin"]
CMD ["serve"]
