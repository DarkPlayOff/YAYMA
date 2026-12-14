# Pinned: the crate is edition 2024 and uses let-chains, so the toolchain has
# a floor. A floating tag would break the image on some future release.
FROM rust:1.100-slim-bookworm AS build

# No TLS or C dependencies: the server speaks plain HTTP behind a reverse
# proxy, so there is nothing to build with cmake and no headers to find.

# The build context is the repo root on Suga (the dashboard's "Root directory"
# does not change it), so every path here carries the crate's prefix.
WORKDIR /src
COPY rooms-protocol/Cargo.toml ./rooms-protocol/
COPY rooms-protocol/src ./rooms-protocol/src
COPY rooms-backend/Cargo.toml rooms-backend/Cargo.lock ./rooms-backend/
COPY rooms-backend/src ./rooms-backend/src
RUN cd rooms-backend && cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/rooms-backend/target/release/yayma-room-server /usr/local/bin/yayma-room-server

# The server holds rooms in memory only, so a restart is a data-loss event for
# every room: run one replica. The health check is what lets the platform see a
# wedged process instead of routing joins into it.
ENV PORT=8080
EXPOSE 8080
USER nobody
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD curl -fsS "http://127.0.0.1:${PORT}/healthz" || exit 1
CMD ["yayma-room-server"]
