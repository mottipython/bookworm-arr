# syntax=docker/dockerfile:1
# Bookworm Breakout as a web app. Build from this folder:
#   docker build -t bookworm-arr .
# The shared core comes from GitHub at the pinned tag CORE_REF.

FROM rust:1-slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends git cmake clang pkg-config \
    && rm -rf /var/lib/apt/lists/*
ARG CORE_REPO=https://github.com/mottipython/bookworm-breakout.git
ARG CORE_REF=v1.1.1
WORKDIR /src
RUN git clone --depth 1 --branch "$CORE_REF" "$CORE_REPO" bookworm-breakout-core
COPY . bookworm-arr
WORKDIR /src/bookworm-arr
ARG CARGO_BUILD_JOBS=3
RUN cargo build --release --locked -j "$CARGO_BUILD_JOBS"

# Pinned, checksum-checked LGPL ffmpeg from BtbN, the same build the desktop packages ship.
FROM debian:bookworm-slim AS ffmpeg
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl xz-utils \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/bookworm-breakout-core/packaging/fetch-ffmpeg.sh /fetch-ffmpeg.sh
RUN bash /fetch-ffmpeg.sh linux /ffmpeg

FROM debian:bookworm-slim
# tini as PID 1 passes on SIGTERM, so `docker stop` is quick. The upgrade pulls in base-image security fixes.
RUN apt-get update && apt-get upgrade -y && apt-get install -y --no-install-recommends ca-certificates tzdata tini \
    && rm -rf /var/lib/apt/lists/*
COPY --from=ffmpeg /ffmpeg/ffmpeg /ffmpeg/ffprobe /usr/local/bin/
COPY --from=ffmpeg /ffmpeg/LICENSE-ffmpeg.txt /ffmpeg/FFMPEG-SOURCE.txt /usr/share/doc/bookworm-arr/
COPY --from=build /src/bookworm-arr/target/release/bookworm-arr /usr/local/bin/bookworm-arr
COPY docker/entrypoint.sh /entrypoint.sh
COPY LICENSE /usr/share/doc/bookworm-arr/LICENSE

ENV BOOKWORM_BIND=0.0.0.0:8484 \
    BOOKWORM_CONFIG_DIR=/config \
    AUDIBLE_CONFIG_DIR=/config/audible \
    BOOKWORM_CACHE_DIR=/config/cache \
    BOOKWORM_DOWNLOADS=/downloads \
    BOOKWORM_AUDIOBOOKS=/audiobooks \
    HOME=/config \
    PUID=1000 \
    PGID=1000 \
    TZ=Etc/UTC

VOLUME ["/config", "/downloads", "/audiobooks"]
EXPOSE 8484
HEALTHCHECK --interval=60s --timeout=5s --start-period=20s --retries=3 CMD ["/usr/local/bin/bookworm-arr", "--health"]
ENTRYPOINT ["/usr/bin/tini", "--", "/entrypoint.sh"]
