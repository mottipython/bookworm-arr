# Plan

## 0.1 (this branch)

- [x] Server: password setup and login, sessions, API key, CSRF header, login brake, security headers.
- [x] Shelf with filters, sort and search; grab, bust out, grab the new stuff; cancel; live log and progress.
- [x] Sign-in through the browser (main and added accounts; sign out added ones).
- [x] Settings (folders confined to the volumes, M4B/MP3, split, template, quality), Audiobookshelf hook, ntfy.
- [x] Marks: stars, tags, hiding, detail fixes. Glue. Shelf export (CSV, HTML), bookmarks CSV.
- [x] Watcher every N hours with a read-only self-check that alerts ntfy on failure.
- [x] Web UI in the window app's voice and colours, with the Gemini art; mobile layout.
- [x] Dockerfile, entrypoint, compose example, CI, image build, Trivy, fuzzing, Dependabot.
- [x] `BOOKWORM_TRUSTED_PROXIES`: the login brake is per visitor behind a reverse proxy.
- [ ] Try it by hand in a browser against a real account (sign-in, grab, bust out, ABS rescan).
- [ ] Build and run the image for real (arm64 too), then tag v0.1.0.

## Later

- Core as a git dependency (see CONTEXT.md).
- Server-sent events instead of polling, if polling ever feels slow.
- [x] Player in the browser (Listen tab).
- [x] Listen: sync the spot with Audible (one-file books).
- [x] Library card: sign out the main account, drop the plain copy, update check.
- [x] Hooks: Jellyfin refresh, Plex scan, webhook (Discord or JSON), with Test buttons.
- [ ] Try the hooks and the Audible sync by hand against real Jellyfin, Plex, Discord and an Audible account.
- [ ] Audible sync for chapter-split books (needs each file's length to map the whole-book clock).
