# syntax=docker/dockerfile:1

# --- Build ---------------------------------------------------------------------
FROM rust:1-bookworm AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake pkg-config libopus-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app

# Build the dependencies first so they're cached between code changes.
COPY Cargo.toml Cargo.lock build.rs ./
RUN mkdir src && echo "fn main() {}" > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src

COPY migrations migrations
COPY src src
RUN touch src/main.rs && cargo build --release --locked

# --- Run -----------------------------------------------------------------------
FROM debian:bookworm-slim
ARG TARGETARCH
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl libopus0 \
    && rm -rf /var/lib/apt/lists/*

# yt-dlp for music, as a standalone binary (no Python needed).
RUN case "$TARGETARCH" in \
        arm64) asset=yt-dlp_linux_aarch64 ;; \
        *) asset=yt-dlp_linux ;; \
    esac \
    && curl -fsSL -o /usr/local/bin/yt-dlp "https://github.com/yt-dlp/yt-dlp/releases/latest/download/$asset" \
    && chmod +x /usr/local/bin/yt-dlp

RUN useradd --system --create-home --home-dir /app aperture \
    && mkdir /data && chown aperture /data
COPY --from=build /app/target/release/aperture /usr/local/bin/aperture

USER aperture
WORKDIR /app
ENV DATABASE_URL=sqlite:/data/bot.db \
    YTDLP_PATH=/usr/local/bin/yt-dlp \
    RUST_LOG=info,serenity=warn
VOLUME ["/data"]
# The web dashboard, when DASHBOARD_URL is set.
EXPOSE 8080
CMD ["aperture"]
