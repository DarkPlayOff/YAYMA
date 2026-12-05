# Pinned: the crate is edition 2024 and uses let-chains, so the toolchain has
# a floor. A floating tag would break the image on some future release.
FROM rust:1.100-slim-bookworm AS build

# No TLS or C dependencies: the server speaks plain HTTP behind a reverse
# proxy, so there is nothing to build with cmake and no headers to find.

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/yayma-room-server /usr/local/bin/yayma-room-server

ENV PORT=8080
EXPOSE 8080
CMD ["yayma-room-server"]
