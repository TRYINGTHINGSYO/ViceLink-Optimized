# Vice Link dedicated server (vicelink-server, crate vicelink-mp-server) for Linux.
#
# Build from the repository root (it needs mp-server/ and crates/vicelink-mp-proto/):
#   docker build -f mp-server/deploy/Dockerfile -t vicelink-mp-server .
# or use mp-server/deploy/docker-compose.yml.

FROM rust:1-bookworm AS builder

WORKDIR /build

# Only the two crates the server needs, in a tiny workspace of their own (the repository's
# root workspace also holds Windows-only crates).
COPY crates/vicelink-mp-proto crates/vicelink-mp-proto
COPY mp-server mp-server
RUN printf '[workspace]\nmembers = ["mp-server", "crates/vicelink-mp-proto"]\nresolver = "3"\n' > Cargo.toml
RUN cargo build --release -p vicelink-mp-server --bin vicelink-server \
    && strip target/release/vicelink-server

FROM debian:bookworm-slim AS runtime

RUN useradd --system --no-create-home --shell /usr/sbin/nologin vicelink
COPY --from=builder /build/target/release/vicelink-server /usr/local/bin/vicelink-server

USER vicelink
WORKDIR /tmp

# Settings come from environment variables (see docker-compose.yml / .env.example).
ENV MP_PORT=27460
EXPOSE 27460/udp

ENTRYPOINT ["/usr/local/bin/vicelink-server", "--no-tunnel", "--no-upnp"]
