# Handover notes

- Bookworm Breakout as a web app for Docker beside the *arr stack. Synchronous: `tiny_http`, 8 worker threads, one
  job thread at a time, the watcher thread. No async runtime, no npm.
- Core: `bookworm-breakout` crate, built with `default-features = false` (no window, sound or keyring). Path
  dependency on `../bookworm-breakout-core`, pinned to the core's release tag (`CORE_REF`, now `v1.7.1`) in the
  workflows and the `Dockerfile`. Bump it in all four places, here and in the README's build steps when the core releases.
- `src/route.rs` turns method + URL + body into a checked `Route` (pure; fuzzed by `fuzz/fuzz_targets/http_input.rs`, with `proxy.rs`).
  `src/api.rs` runs routes (`App::handle`: login gate, CSRF header, session-only routes). `src/auth.rs` password hash,
  sessions, API key, login brake. `src/proxy.rs` resolves the client address from `X-Forwarded-For` only
  when the peer is in `BOOKWORM_TRUSTED_PROXIES` (pure; unit-tested and fuzzed). `src/listen.rs` the player: lists freed books under the
  output folder (a `chapters-*` folder is one book), streams one file with `Range` (at most 8 MiB per 206 answer, so
  a paused player never holds a worker long), and keeps resume spots in `/config/listen.json`. `Resp.stream` sends a
  reader instead of a body. `src/hooks.rs` Jellyfin/Plex/webhook after a round (in
  `server.json`, `public()` is the only view the page gets). `src/updates.rs` GitHub's latest release, cached 6 h,
  fetched on a background thread from `GET /api/version`. Player calls to Audible (`/api/audible/position`) run on
  the worker, at most two at once (`MAX_ASKING`), the rest get 503. `src/jobs.rs` the single job and its log (the core's `Report`). `src/watch.rs` the
  watcher and self-check/ntfy. `src/config.rs` env, `server.json`, folder confinement. `src/web.rs` embedded files
  and `Resp`; `main.rs` adds the security headers.
- Web: `web/index.html`, `web/app.js` (plain DOM, `textContent` only), `web/style.css`. Art: `web/art/hero.jpg`,
  `empty.webp`, `busy-sprite.webp` (4 frames, CSS `steps(4)`, last frame is the "done" pose), `oops.webp` (WebP at
  q85 from the PNGs), `mascot.svg` from the core. Comfortaa Bold from the core.
- Files under `/config`: `server.json` (hash, API key, ntfy, hooks), the core's `settings.json`, `marks.json`, `listen.json` (player resume spots), `freed`/`grabbed`
  ledgers, `audible/` sign-ins, `cache/` (library list, covers). The watcher uses the core settings `tray`/`tray_hours`.
- Filtering and sorting happen on the server with the core's `Show`/`Sort`, so the window and the web agree.
- Local run: `BOOKWORM_CONFIG_DIR=$T/config AUDIBLE_CONFIG_DIR=$T/config/audible BOOKWORM_CACHE_DIR=$T/config/cache
  BOOKWORM_DOWNLOADS=$T/dl BOOKWORM_AUDIOBOOKS=$T/ab cargo run` (binds 127.0.0.1:8484). `bookworm-arr --health` is
  the image's health check.
- Image: `Dockerfile` (rust slim builder, BtbN ffmpeg via the core's `packaging/fetch-ffmpeg.sh`, debian slim
  runtime), `docker/entrypoint.sh` (PUID/PGID, `setpriv`). `image.yml` builds amd64 and arm64 natively and joins them
  on GHCR for `v*` tags.
- Sign out main moves `/config/audible` to `/config/Audible-signed-out-<unix time>`, added accounts too, as the
  window's Switch account does.
- `tools/smoke.sh [url]`: 54 curl checks (auth, CSRF, limits, headers) against a fresh server or container with a
  throwaway `/config`. Passed against `cargo run` and the podman-built image on 2026-12-05; 54/54 against a debug build on 2026-12-06.
- The image runs `tini` as PID 1 so `docker stop` is quick; the entrypoint refuses `PUID=0`.
