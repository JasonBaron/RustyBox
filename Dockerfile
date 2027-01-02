# ── Build ────────────────────────────────────────────────────────────────────
FROM rust:1-slim-trixie AS source
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web
COPY data ./data
# Native CI/test target. Production remains the final runtime stage.
FROM source AS test
RUN apt-get update && apt-get install -y --no-install-recommends 7zip util-linux && rm -rf /var/lib/apt/lists/*
COPY tests ./tests
RUN rustup component add rustfmt && cargo fmt --all --check
RUN CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked -j 2

FROM source AS build
ARG RUSTYBOX_REVISION=local
RUN cargo build --release --locked -j 2

# ── abgx360 (GPL; built from source and run only as a separate program) ─────────
FROM debian:trixie-slim AS abgx
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates build-essential autoconf automake libcurl4-openssl-dev zlib1g-dev \
    && rm -rf /var/lib/apt/lists/*
ARG ABGX_REPO=https://github.com/WB2024/X360Forge
ARG ABGX_REF=fdb0aeac1e81b51051ec130eef617675b9d5475c
# Regenerate the pinned helper consistently, including config.guess and config.sub.
# Build objects beside their sources to satisfy upstream Automake warning checks.
RUN git clone "$ABGX_REPO" /x && cd /x && git checkout "$ABGX_REF" \
    && cd x_tool/abgx360-src \
    && printf '\nAUTOMAKE_OPTIONS = subdir-objects\n' >> Makefile.am \
    && autoreconf -fi && ./configure && make -j"$(nproc)" \
    && mkdir -p /out && install -m755 abgx360 /out/abgx360

# ── Runtime ──────────────────────────────────────────────────────────────────
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        7zip ca-certificates util-linux fdisk dosfstools exfatprogs e2fsprogs ntfs-3g zstd partclone libcurl4t64 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /src/target/release/rustybox /usr/local/bin/rustybox
COPY --from=abgx /out/abgx360 /usr/local/bin/abgx360

ARG RUSTYBOX_REVISION=local
LABEL org.opencontainers.image.revision=$RUSTYBOX_REVISION
COPY LICENSE /usr/share/doc/rustybox/LICENSE

ENV RUSTYBOX_BIND=0.0.0.0:8080 \
    RUSTYBOX_TLS_BIND=0.0.0.0:8443 \
    RUSTYBOX_CONFIG_DIR=/config

RUN install -d -m 0700 -o 1000 -g 1000 /config
USER 1000:1000
VOLUME ["/config"]
EXPOSE 8080 8443
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["rustybox", "healthcheck"]
ENTRYPOINT ["rustybox"]
CMD ["serve"]
