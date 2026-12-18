# Mailrr: one process serving the web app and its API. Build with
#   podman build -t mailrr .
# and see README.md for running it.

# 1. Web app
FROM docker.io/library/node:26-slim AS web
RUN npm install --global pnpm@12
WORKDIR /src
COPY frontend/package.json frontend/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY frontend/ ./
RUN pnpm build

# 2. Server
FROM docker.io/library/rust:1-slim AS server
WORKDIR /src
COPY backend/ ./
RUN cargo build --release --locked

# 3. Runtime: the binary, its configuration, the built web app and CA certificates.
FROM docker.io/library/debian:trixie-slim
RUN apt-get update && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /data mailrr \
    && mkdir /data && chown mailrr /data
WORKDIR /app
COPY --from=server /src/target/release/mailrr /usr/local/bin/mailrr
COPY backend/config/production.yaml config/production.yaml
COPY --from=web /src/dist frontend
ENV LOCO_ENV=production MAILRR_DATA=/data MAILRR_FRONTEND=/app/frontend PORT=5150
USER mailrr
VOLUME /data
EXPOSE 5150
CMD ["mailrr", "start"]
