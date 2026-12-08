# syntax=docker/dockerfile:1

# ---- 1. frontend ----
FROM node:24-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build -- --outDir /out --emptyOutDir

# ---- 2. backend: fully static musl binary (SQLCipher + vendored OpenSSL) ----
FROM rust:1-alpine AS api
RUN apk add --no-cache musl-dev perl make
WORKDIR /src
# Build dependencies first so source edits don't recompile them.
COPY server/Cargo.toml server/Cargo.lock ./
RUN mkdir -p src dist && echo 'fn main() {}' > src/main.rs && cargo build --release && rm -rf src
COPY server/src ./src
COPY --from=web /out ./dist
RUN touch src/main.rs && cargo build --release && mkdir -p /data

# ---- 3. runtime: no shell, no package manager, non-root ----
FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=api /src/target/release/larus-messaging /larus-messaging
COPY --from=api --chown=65532:65532 /data /data
VOLUME /data
EXPOSE 8080
USER 65532:65532
HEALTHCHECK --interval=30s --timeout=3s CMD ["/larus-messaging", "-healthcheck"]
ENTRYPOINT ["/larus-messaging"]
