# syntax=docker/dockerfile:1
# Stage 1: frontend
FROM node:22-alpine AS web
WORKDIR /web
COPY web/package*.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# Stage 2: backend (embeds web/dist via rust-embed)
FROM rust:1-bookworm AS build
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml ./
COPY src ./src
COPY --from=web /web/dist ./web/dist
RUN cargo build --release && strip target/release/homepage

# Stage 3: runtime (single binary, no node needed)
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 curl && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /app/target/release/homepage /app/homepage
EXPOSE 3000
ENV RUST_LOG=info
CMD ["/app/homepage"]
