# syntax=docker/dockerfile:1.7
#
# Image IFC Viewer cho NAS (Synology DS218+ và các máy x86_64 khác).
#
#   Stage 1 "web":    build web app WASM bằng trunk (+ wasm-opt), nén sẵn .br/.gz
#   Stage 2 "server": build ifc-server dạng static musl (x86-64-v2, không AVX)
#   Stage 3:          FROM scratch, chỉ chứa 1 binary + thư mục web
#
# Build:  docker build -t ifc-viewer .
# Chạy:   docker run -p 8080:8080 -v /duong/dan/ifc:/data ifc-viewer

ARG RUST_VERSION=1.100
ARG ALPINE_VERSION=3.22

# ---------------------------------------------------------------------------
# Stage 1: web app (WASM)
# ---------------------------------------------------------------------------
FROM rust:${RUST_VERSION}-slim-bookworm AS web
ARG TRUNK_VERSION=0.21.14

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl brotli \
 && rm -rf /var/lib/apt/lists/* \
 && curl -fsSL "https://github.com/trunk-rs/trunk/releases/download/v${TRUNK_VERSION}/trunk-x86_64-unknown-linux-gnu.tar.gz" \
    | tar -xz -C /usr/local/bin trunk \
 && rustup target add wasm32-unknown-unknown

WORKDIR /src
COPY . .
# Dùng toolchain có sẵn trong image thay vì tải thêm bản "stable" theo rust-toolchain.toml
RUN rm -f rust-toolchain.toml

RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=trunk-cache,target=/root/.cache/trunk \
    --mount=type=cache,id=target-web,target=/src/target \
    cd crates/viewer-app \
 && trunk build --release --locked --dist /web

# Nén sẵn lúc build: NAS chỉ việc gửi file .br/.gz, không tốn CPU nén khi phục vụ.
RUN find /web -type f \( -name '*.wasm' -o -name '*.js' -o -name '*.html' -o -name '*.css' -o -name '*.ttf' \) \
      -exec brotli -q 11 -k {} \; -exec gzip -9 -k {} \; \
 && ls -la /web

# ---------------------------------------------------------------------------
# Stage 2: server (static musl)
# ---------------------------------------------------------------------------
FROM rust:${RUST_VERSION}-alpine${ALPINE_VERSION} AS server
RUN apk add --no-cache musl-dev

WORKDIR /src
COPY . .
RUN rm -f rust-toolchain.toml

RUN --mount=type=cache,id=cargo-registry-musl,target=/usr/local/cargo/registry \
    --mount=type=cache,id=target-server,target=/src/target \
    cargo build --locked -p server --profile release-server --target x86_64-unknown-linux-musl \
 && cp target/x86_64-unknown-linux-musl/release-server/ifc-server /ifc-server

# Thư mục /data rỗng (khi không mount volume vẫn chạy được)
RUN mkdir -p /rootfs/data && chown 1026:100 /rootfs/data

# ---------------------------------------------------------------------------
# Stage 3: image cuối
# ---------------------------------------------------------------------------
FROM scratch

LABEL org.opencontainers.image.title="IFC Viewer" \
      org.opencontainers.image.description="Trình xem IFC nhẹ: web app WASM + server Axum cho NAS" \
      org.opencontainers.image.source="https://github.com/hiepsitemple/ifc-viewer" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"

COPY --from=server /ifc-server /ifc-server
COPY --from=server /rootfs/ /
COPY --from=web /web /web

ENV IFC_DATA_DIR=/data \
    IFC_WEB_DIR=/web \
    IFC_PORT=8080 \
    IFC_WORKERS=2 \
    RUST_LOG=info,tower_http=warn

# 1026:100 là user đầu tiên tạo trên DSM và nhóm "users"; đổi bằng `user:` trong compose.
USER 1026:100
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD ["/ifc-server", "healthcheck"]

ENTRYPOINT ["/ifc-server"]
