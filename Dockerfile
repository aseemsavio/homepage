# syntax=docker/dockerfile:1.7
# Multi-stage: Node builds the SPA, Rust builds a static musl binary, scratch ships only binary + CA certs.

FROM node:22-alpine AS web
WORKDIR /web
COPY web/package*.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1-alpine AS build
ARG TARGETARCH
RUN apk add --no-cache musl-dev
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
# Dependency layer: compile third-party crates once against a dummy binary so
# Docker/GHA cache reuses them; source-only changes then only rebuild linq.
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) TRIPLE=x86_64-unknown-linux-musl ;; \
      arm64) TRIPLE=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported TARGETARCH=$TARGETARCH" >&2; exit 1 ;; \
    esac; \
    rustup target add "$TRIPLE"; \
    mkdir -p src; printf 'fn main() {}\n' > src/main.rs; \
    CARGO_TARGET_DIR=/app/target cargo build --release --locked --target "$TRIPLE"
COPY migrations ./migrations
COPY src ./src
COPY --from=web /web/dist ./web/dist
RUN rustup component add rustfmt
# Release version baked into the binary. Static targets come from a release
# tag, so the UI and /metrics report the image version, not the crate version.
# Left empty, the binary falls back to CARGO_PKG_VERSION.
ARG VERSION=""
ENV LINQ_VERSION=${VERSION}
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) TRIPLE=x86_64-unknown-linux-musl ;; \
      arm64) TRIPLE=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported TARGETARCH=$TARGETARCH" >&2; exit 1 ;; \
    esac; \
    find src -name '*.rs' -exec touch {} +; \
    cargo fmt --check; \
    CARGO_TARGET_DIR=/app/target cargo test --release --locked --target "$TRIPLE"; \
    CARGO_TARGET_DIR=/app/target cargo build --release --locked --target "$TRIPLE"; \
    cp "/app/target/$TRIPLE/release/linq" /app/linq; \
    strip /app/linq || true

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /app/linq /linq
USER 10001:10001
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 CMD ["/linq", "healthcheck"]
ENTRYPOINT ["/linq"]
