# Pinned: the crate is edition 2024 and uses let-chains, so the toolchain has
# a floor. A floating tag would break the image on some future release.
FROM rust:1.100-slim-bookworm AS build

# No TLS or C dependencies: the server speaks plain HTTP behind a reverse
# proxy, so there is nothing to build with cmake and no headers to find.

# The build context is the repo root on Suga (the dashboard's "Root directory"
# does not change it), so every path here carries the crate's prefix.
WORKDIR /src
COPY rooms-backend/Cargo.toml rooms-backend/Cargo.lock ./
COPY rooms-backend/src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/yayma-room-server /usr/local/bin/yayma-room-server

ENV PORT=8080
EXPOSE 8080
CMD ["yayma-room-server"]
