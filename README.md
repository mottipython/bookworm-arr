# Bookworm, the newest *arr

![The bookworm bursting out of a birdcage](web/art/hero.jpg)

Your Audible books are locked in a cage. Bookworm chews through the bars.

Bookworm is [Bookworm Breakout](https://github.com/mottipython/bookworm-breakout) as a web app that lives in
Docker next to Sonarr, Radarr, Audiobookshelf and the rest of the gang. It downloads the books **you bought**,
using **your own** Audible sign-in, frees them as M4B (or MP3) with covers, chapters and series details, and nudges
Audiobookshelf to come and look. It works from a phone, too.

> **New in 1.7:** signing in is one step shorter. After Amazon's sign-in, copy the error page's address and press
> **Paste and finish** (on HTTPS or `localhost`, where browsers let a page read the clipboard); on plain `http://` paste it
> into the box as before. A wrong paste is refused without spoiling the sign-in in progress.
>
> **New in 1.6:** the **Listen** player keeps a speed per book (saved on the server, so your phone and laptop agree),
> plays a book in parts straight on to the next part, answers the **lock screen and headset buttons** (title, cover,
> play/pause, ±30 s, next chapter), and has a **sleep timer**: 15 minutes to an hour, or the end of the chapter, fading
> out over the last ten seconds. Listening again from an earlier spot now counts in the diary. **Collect bookmarks**
> also gives **your notes as Markdown**, one section per book with Audible's notes and clips. The watcher tells your
> ntfy topic when a **new numbered book comes out in a series you own** (a series it sees for the first time only
> notes what is already out). Forgot the password? `bookworm-arr --reset-password` ([below](#forgot-the-password)).
> New API call: `GET /api/notes.md`; `PUT /api/position` takes an optional `speed`.
>
> **New in 1.5:** **This week in books** (minutes a day, your streak and top book; listening in the browser counts),
> **Check my freed books** (unreadable, cut short, no cover, not on your accounts, one ASIN in two folders), **Series
> gaps** from Audible's catalog, **Old folders without an ID** (say which book a folder holds and its ID is written in),
> and **Moving house** in Gear up: save a backup and restore it here or on the desktop app. Folders always stay inside
> the container's volumes; the password, API key and hook secrets never go into a backup. Also fixes 1.4.0's blank
> page. New API calls: `GET /api/week`, `POST`/`GET /api/verify`, `POST`/`GET /api/gaps`, `GET /api/unclaimed`,
> `POST /api/claim`, `GET /api/backup`, `POST /api/restore` (the last three for a logged-in browser only).
>
> **New in 1.4:** a **Your shelf in numbers** card (hours owned and heard, top authors and narrators, series with no
> gaps), a **Retry failed** button that lists why each book failed and grabs them again, and a heads-up before a grab
> when a disk is short of room or two books would land in one folder. Books are matched by ASIN only, so a book
> freed in parts counts as free and a folder holding another book's ID is never written over. New API calls:
> `GET /api/stats`, `GET /api/failed`, `POST /api/retry-failed`.
>
> **New in 1.3:** the shelf shows how much space the locked downloads take, with a two-click button that deletes the ones whose books are already freed, and Gear up can delete each locked download as soon as its book is freed. Deleted is deleted: a container has no trash, and **Bust out again** then needs a fresh download.
>
> **New in 1.2:** "Also copy them to" puts each freed book in a second folder too, such as a mounted Syncthing or Nextcloud folder (see `BOOKWORM_COPIES` below).
>
> **New in 1.1:** Listen, Audible position sync, the homelab hooks and the library card care below.

What it does:

- **Shelf**: every book from every Audible account you add, with the wishlist, filters, sorting and search.
- **Grab**, or **Bust 'em all out!** (grab and convert), or **Grab the new stuff** (whatever isn't freed yet).
- **The watcher**: every few hours it checks for new books on its own and busts them out. Before each round it runs
  a read-only self-check (sign-in, library, activation bytes, licence request) and shouts at your
  [ntfy](https://ntfy.sh) topic if Amazon moved the goalposts. After each round it looks (at most weekly per series)
  for new numbered books in the series you own and tells the same topic.
- **Stars, tags, hiding and fixes** for Audible's wonkier details (they go into the file names and tags).
- **Listen** (new in 1.1) to freed books in the browser: ±30 s, speed 0.75× to 2× per book, chapter files of split books,
  books in parts one after another, a sleep timer, lock-screen and headset controls, and it remembers where you stopped. One-file books keep in step with Audible: it offers to jump to Audible's spot when
  that's further on, and tells Audible where you got to.
- **Glue** several freed books into one, without re-encoding.
- **Take stuff home**: the shelf as a spreadsheet or web page, and every bookmark, clip and note from the Audible app as CSV.
- **Tell the homelab** (new in 1.1): after a round frees books it can ask Jellyfin and Plex to look again and post to a webhook
  (a Discord webhook gets a chat message). Each has a **Test** button.
- **Library card care** (new in 1.1): sign out the main account (the old sign-in is kept as a backup folder), remove
  audible-cli's leftover unlocked copy, and see when a newer bookworm-arr is out.
- Live log and progress, and a **Chicken out** button.

## Install with Docker Compose

```yaml
services:
  bookworm:
    image: ghcr.io/mottipython/bookworm-arr:latest
    container_name: bookworm
    environment:
      - PUID=1000      # your user's id (`id -u`)
      - PGID=1000      # your group's id (`id -g`)
      - TZ=Europe/London
    volumes:
      - ./bookworm/config:/config            # settings, password hash, Audible sign-in
      - ./downloads/audible:/downloads       # the locked .aax/.aaxc downloads
      - ./media/audiobooks:/audiobooks       # freed books; give this to Audiobookshelf too
      # - ~/Sync/Audiobooks:/copies          # optional: a second copy, such as a Syncthing folder
    ports:
      - 127.0.0.1:8484:8484
    restart: unless-stopped
```

A fuller example with Audiobookshelf beside it is in [docker-compose.example.yml](docker-compose.example.yml).

1. `docker compose up -d`, then open `http://<your host>:8484`.
2. Pick a password (10 characters or more). There's no default one, so do this before anyone else finds the page.
3. **Library card**: pick your store, press **Sign me in**, sign in to Amazon in the new tab. You'll land on an
   error page. That's normal. Copy its whole address, paste it back, press **Done, let me in**.
4. **Shelf**: **Show me my books!**, tick a few, **Bust 'em all out!**
5. **Gear up**: point Audiobookshelf at `http://audiobookshelf:80` with an API token from Audiobookshelf
   (Settings, Users, your user), **Find libraries**, pick one, save. Switch on the watcher if you like.

## Forgot the password?

```bash
docker exec bookworm bookworm-arr --reset-password
docker restart bookworm
```

The first line prints a new random password once; the restart puts it to work and logs everyone out. Log in with it and
pick your own under **Gear up**, **Keys to the cage**. The API key, alert topic, hooks, Audible sign-in and settings all
stay. (Use your container's name if it isn't `bookworm`.)

## Settings from the environment

| Variable | Default in the image | What it does |
| --- | --- | --- |
| `BOOKWORM_BIND` | `0.0.0.0:8484` | Address and port to listen on. Outside Docker the default is `127.0.0.1:8484`. |
| `BOOKWORM_BASE_URL` | empty | Path prefix behind a reverse proxy, such as `/bookworm`. |
| `BOOKWORM_SECURE_COOKIES` | `0` | Set to `1` when the page is served over https, so the login cookie is `Secure`. |
| `BOOKWORM_TRUSTED_PROXIES` | empty | Comma-separated addresses or CIDR ranges of your reverse proxies, such as `172.18.0.0/16`. Requests from them are judged by `X-Forwarded-For`, so the login lockout is per visitor. Empty ignores the header. |
| `PUID`, `PGID` | `1000` | The user the bookworm runs as. It owns `/config`; make sure it can write `/downloads` and `/audiobooks`. |
| `TZ` | `Etc/UTC` | Time zone for the log and the watcher. |
| `BOOKWORM_CONFIG_DIR`, `AUDIBLE_CONFIG_DIR`, `BOOKWORM_CACHE_DIR` | `/config`, `/config/audible`, `/config/cache` | Where things are kept. |
| `BOOKWORM_NO_UPDATE_CHECK` | empty | New in 1.1. Set to `1` and the page never asks GitHub for the latest release. |
| `BOOKWORM_DOWNLOADS`, `BOOKWORM_AUDIOBOOKS` | `/downloads`, `/audiobooks` | The only folders the web page may point at. |
| `BOOKWORM_COPIES` | `/copies` | New in 1.2. Where "Also copy them to" may point: mount a Syncthing, Nextcloud or e-reader folder here and each freed book is copied in too, in the same layout. Two separate mounts can't share hard links, so these are real copies. |

## Scripts and the API

Every page action is a JSON call under `/api/`. For scripts, use the API key from **Gear up** as an `X-Api-Key`
header. Anything that changes something is a `POST` (or a `PUT`) and also needs `X-Bookworm: 1`:

```sh
curl -X POST -H "X-Api-Key: $KEY" -H "X-Bookworm: 1" http://localhost:8484/api/grab-new
curl -H "X-Api-Key: $KEY" "http://localhost:8484/api/status?since=0"
```

`GET /api/health` needs no login; the image's health check uses it.

## Building it yourself

```sh
git clone https://github.com/mottipython/bookworm-breakout bookworm-breakout-core && git -C bookworm-breakout-core checkout v1.2.0
git clone https://github.com/mottipython/bookworm-arr
cd bookworm-arr && cargo build --release
docker build -t bookworm-arr .
```

## How it's built

I wrote this with a lot of help from AI coding tools (Claude and Gemini). I direct the work, test it, and decide what
ships. To keep it honest, every change goes through CI with tests, cargo audit, Snyk and a Trivy scan of the image,
fuzzing runs every week, and GitHub secret scanning and Dependabot watch the repo. If you find a problem, see
[SECURITY.md](SECURITY.md) or open an issue.

## Fine print

Only for books you own, from your own account. Bookworm is not affiliated with Audible or Amazon. If a sign-in ever
leaks, remove the device under Amazon's "Manage Your Content and Devices". Security notes are in
[SECURITY.md](SECURITY.md). Licensed under the [AGPL-3.0-or-later](LICENSE); the image ships an LGPL ffmpeg build
(licence and source link in `/usr/share/doc/bookworm-arr/`). The Comfortaa font is under the SIL Open Font Licence
([web/fonts/Comfortaa-LICENSE.txt](web/fonts/Comfortaa-LICENSE.txt)). If Bookworm saved you some time, you can
[buy me a coffee on Ko-fi](https://ko-fi.com/mottipython).
