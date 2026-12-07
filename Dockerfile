# syntax=docker/dockerfile:1

FROM docker.io/library/node:24-bookworm-slim AS web-builder
WORKDIR /src
RUN corepack enable && corepack prepare pnpm@12.25.1 --activate || npm install -g pnpm@12.25.1
COPY package.json pnpm-workspace.yaml pnpm-lock.yaml ./
COPY api/package.json api/package.json
COPY web/package.json web/package.json
RUN pnpm install --frozen-lockfile
COPY api ./api
COPY web ./web
RUN pnpm --filter @domusd/api run build \
 && pnpm --filter @domusd/web run gen \
 && pnpm --filter @domusd/web run build

FROM docker.io/library/rust:1-slim-trixie AS rust-builder
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends \
      pkg-config build-essential ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY examples ./examples
RUN cargo build --release --bins

# Trixie: Spotify Soloist needs glibc >= 2.38. It plays through PulseAudio (private capture
# daemon), needs libatomic, and domusd encodes its audio to MP3 with lame.
FROM docker.io/library/debian:trixie-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates git curl pulseaudio libatomic1 lame \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --create-home --home-dir /var/lib/domusd domusd

COPY --from=rust-builder /src/target/release/domusd /usr/local/bin/domusd
COPY --from=rust-builder /src/target/release/domusctl /usr/local/bin/domusctl
COPY --from=web-builder /src/web/dist /usr/share/domusd/web

USER domusd
WORKDIR /var/lib/domusd
EXPOSE 8080

ENV DOMUSD_ADDR=0.0.0.0:8080
ENV DOMUSD_WEB_DIR=/usr/share/domusd/web
ENV DOMUSD_DB=/var/lib/domusd/domusd.db
ENV DOMUSD_CONFIG_DIR=/etc/domusd

HEALTHCHECK --interval=15s --timeout=5s --start-period=20s --retries=3 \
  CMD ["curl", "--fail", "--silent", "--show-error", "--output", "/dev/null", "http://127.0.0.1:8080/api/v1/health"]

ENTRYPOINT ["/usr/local/bin/domusd"]
