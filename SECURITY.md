# Security policy

Report problems privately through GitHub (**Security tab, Report a vulnerability**).
Only the latest release receives fixes.

| Check | When | Workflow |
| --- | --- | --- |
| Build, tests, `clippy -D warnings`, `rustfmt` | every push and pull request | [CI](.github/workflows/ci.yml) |
| `cargo audit` | push, pull request, weekly | [Security](.github/workflows/security.yml) |
| Snyk Code (needs the `SNYK_TOKEN` secret) | push, pull request, weekly | [Security](.github/workflows/security.yml) |
| Trivy scan of the image (HIGH and CRITICAL with a fix fail the run) | push, pull request, weekly, every release | [Security](.github/workflows/security.yml), [Image](.github/workflows/image.yml) |
| Fuzzing the request parser with AddressSanitizer | weekly and on demand | [Security](.github/workflows/security.yml) |
| Dependency updates (cargo, Docker base images, actions) | weekly | [Dependabot](.github/dependabot.yml) |

## Design notes

- **Login.** The first visit sets a password of at least 10 characters. Only a PBKDF2-HMAC-SHA256 hash
  (600,000 iterations, random 16-byte salt) is kept, in `/config/server.json` (mode `0600`). Logging in gives a
  random 256-bit session token in a cookie that is `HttpOnly` and `SameSite=Strict`, plus `Secure` with
  `BOOKWORM_SECURE_COOKIES=1`. The server keeps only each token's SHA-256. Sessions end after 12 hours idle or
  7 days, on logout, and all of them on a password change.
- **Guessing.** Five wrong passwords from one address lock that address out for 30 seconds, doubling up to 15 minutes.
  Behind a reverse proxy every request comes from the proxy's address, so the lock is shared, unless
  `BOOKWORM_TRUSTED_PROXIES` lists the proxy. Then, and only for requests whose socket peer is in that list, the
  address comes from `X-Forwarded-For`, read right to left past trusted proxies (at most 16 hops); an unreadable
  entry falls back to the peer. Make sure the proxy appends to or replaces the header, and that nothing else on
  the listed addresses can reach the port.
- **API key.** 256 random bits, made on first run, shown only to a logged-in browser (never to the key itself), and
  replaceable from **Gear up**. Compared by digest. Signing out the main account and deleting the plain sign-in copy
  need a logged-in browser, not the key; the page asks before both.
- **CSRF.** Everything that changes state is a `POST` (or the player's `PUT /api/position` and `PUT /api/audible/position`) that needs a session or
  the API key **and** the `X-Bookworm: 1` header, which a cross-site form or image cannot send. `GET`s only read.
- **Headers.** A strict Content-Security-Policy (`script-src 'self'`, no inline script or style, `frame-ancestors 'none'`),
  `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`. API answers are `no-store`.
- **Input.** Request bodies are capped at 64 KiB. JSON payloads reject unknown fields; ASINs are checked; folders must
  sit inside `/downloads` or `/audiobooks` (no `..`, no symlink leading out); glue paths are relative to `/audiobooks`. The player streams only `.m4b`, `.m4a` and `.mp3` files whose
  canonical path (symlinks resolved) stays inside the output folder; absolute paths and `..` are refused.
  Every page string is put in with `textContent`, never as HTML.
- **Secrets.** The Audible sign-in (with the device's RSA key) is a plain mode-`0600` file in `/config/audible`: there
  is no keyring in a container, so the `/config` volume is the secret. Back it up like a password. The landing
  address pasted during sign-in holds a one-time code; it is used once and never logged or stored. Signed download
  addresses are cut from log lines. The Audiobookshelf token is stored in `/config/settings.json` (mode `0600`) and
  never sent back to the page. The Jellyfin key, Plex token and webhook address (a Discord webhook address is
  itself a token) are stored in `/config/server.json` (mode `0600`); the page only learns whether each is set.
  Hook failures are logged by status code or kind, never with the address. Only a logged-in browser can change or
  test hooks, not the API key. Changing a Jellyfin, Plex or Audiobookshelf address forgets its saved key. Hook calls don't follow
  redirects, and the page sees addresses without their query part. Signing out the main account keeps the
  old sign-in in `/config/Audible-signed-out-<time>`: delete it when you no longer need it.
- **Outgoing requests.** Audible and Amazon (also the Listen tab's last-heard spot, read and written for the
  owning account, at most two calls at once); cover images over https only (2 MiB cap) from the addresses Audible
  lists; `api.github.com` for the latest release, at most every 6 hours, never with `BOOKWORM_NO_UPDATE_CHECK=1`;
  the Audiobookshelf, ntfy, Jellyfin, Plex and webhook addresses you enter (http or https only, no `user@`, 10 s
  timeout for the hooks). A logged-in user can make the server call those addresses, so treat the login like an
  admin login. Discord messages are sent with mentions turned off, so a book title can't ping anyone.
- **The container.** The entrypoint chowns `/config` to `PUID:PGID` and drops root with `setpriv` (no capabilities,
  `no_new_privs`); it refuses `PUID=0`. ffmpeg is BtbN's LGPL build, pinned by SHA-256.
- **Not public on its own.** The example publishes the port on `127.0.0.1` only. Put a reverse proxy with https in
  front before opening it to a network you don't trust.
