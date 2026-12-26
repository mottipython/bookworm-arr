"use strict";
// Bookworm Breakout's web face. Plain DOM, no framework; untrusted text only ever goes in via textContent.

const $ = (id) => document.getElementById(id);
const state = { books: [], picked: new Set(), since: 0, busy: null, glue: [], editing: null };

class Refused extends Error {
  constructor(status, message) { super(message); this.status = status; }
}

/** GET when there's no body, else a POST (or `method`) with the CSRF header. */
async function api(path, body, method = "POST") {
  const options = { credentials: "same-origin", headers: {}, keepalive: method === "PUT" };
  if (body !== undefined) {
    options.method = method;
    options.headers["X-Bookworm"] = "1";
    options.headers["Content-Type"] = "application/json";
    options.body = JSON.stringify(body);
  }
  const reply = await fetch("api/" + path, options);
  const data = await reply.json().catch(() => ({}));
  if (reply.status === 401 && !["login", "password"].includes(path)) {
    showGate();
    throw new Refused(401, data.error || "Log in first.");
  }
  if (!reply.ok) throw new Refused(reply.status, data.error || `The server said ${reply.status}.`);
  return data;
}

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === "class") node.className = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key in node) node[key] = value;
    else node.setAttribute(key, value);
  }
  node.append(...children.filter((c) => c !== null && c !== undefined));
  return node;
}

function oops(error) {
  if (error instanceof Refused && error.status === 401) return;
  $("oops-text").textContent = error.message || String(error);
  $("oops").hidden = false;
}

/** Runs an action, sending any failure to the oops screen. */
const guarded = (fn) => async (...args) => {
  try { await fn(...args); } catch (e) { oops(e); }
};

// ---- The gate: first-run password and login ----

let firstRun = false;

async function boot() {
  const s = await api("state");
  if (s.logged_in) return enter();
  showGate(s.needs_password);
}

function showGate(needsPassword = false) {
  firstRun = needsPassword;
  $("app").hidden = true;
  $("gate").hidden = false;
  $("gate-title").textContent = firstRun ? "Fresh worm, fresh password" : "Who goes there?";
  $("gate-hint").textContent = firstRun
    ? "Pick a password for this bookworm (10 characters or more). It guards your Audible sign-in, so make it a good one."
    : "Say the magic word.";
  $("gate-again").hidden = !firstRun;
  $("gate-again").required = firstRun;
  $("gate-password").autocomplete = firstRun ? "new-password" : "current-password";
  $("gate-go").textContent = firstRun ? "Lock it in" : "Let me in";
  $("gate-password").focus();
}

$("gate-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const password = $("gate-password").value;
  $("gate-error").textContent = "";
  if (firstRun && password !== $("gate-again").value) {
    $("gate-error").textContent = "Those two don't match. Try again.";
    return;
  }
  try {
    await api(firstRun ? "setup" : "login", { password });
    $("gate-password").value = $("gate-again").value = "";
    enter();
  } catch (e) {
    $("gate-error").textContent = e.message;
  }
});

function enter() {
  $("gate").hidden = true;
  $("app").hidden = false;
  loadBooks();
  loadAccounts();
  loadSettings();
  loadHooks();
  loadVersion();
  poll();
}

$("logout").addEventListener("click", guarded(async () => {
  await api("logout", {});
  location.reload();
}));

// ---- Tabs ----

for (const tab of document.querySelectorAll(".tab")) {
  tab.addEventListener("click", () => {
    for (const t of document.querySelectorAll(".tab")) t.classList.toggle("on", t === tab);
    for (const panel of document.querySelectorAll(".panel")) panel.hidden = panel.id !== "tab-" + tab.dataset.tab;
    if (tab.dataset.tab === "glue") loadFiles();
    if (tab.dataset.tab === "listen") loadListen();
    if (tab.dataset.tab === "gear") loadVersion();
  });
}

// ---- Shelf ----

/** Options valued by position, or by their own label. */
function fillSelect(select, labels, byLabel = false) {
  if (select.options.length) return;
  labels.forEach((label, i) => select.append(el("option", { value: byLabel ? label : i, textContent: label })));
}

let findTimer;
$("find").addEventListener("input", () => {
  clearTimeout(findTimer);
  findTimer = setTimeout(loadBooks, 250);
});
$("show").addEventListener("change", () => loadBooks());
$("sort").addEventListener("change", () => loadBooks());

async function loadBooks() {
  const query = new URLSearchParams({ show: $("show").value || 0, sort: $("sort").value || 0, q: $("find").value });
  const data = await api("books?" + query).catch(oops);
  if (!data) return;
  fillSelect($("show"), data.shows);
  fillSelect($("sort"), data.sorts);
  state.books = data.books;
  drawBooks(data);
  loadStorage();
  loadFailed();
  loadStats();
  loadWeek();
  loadUnclaimed();
  loadVerified();
  loadGaps();
}

// "Retry failed (N)", with each book's reason in the tooltip.
async function loadFailed() {
  const data = await api("failed").catch(() => null);
  const button = $("retry-failed");
  const list = data ? data.failed : [];
  button.hidden = !list.length;
  button.textContent = `Retry failed (${list.length})`;
  button.title = list.map((f) => `${f.title}: ${f.why}`).join("\n");
}

$("retry-failed").addEventListener("click", job("retry-failed"));

const hours = (h) => `${Math.round(h).toLocaleString()} h`;

async function loadStats() {
  const s = await api("stats").catch(() => null);
  const box = $("stats");
  if (!s || !s.books) { box.hidden = true; return; }
  const rows = [
    ["Books", `${s.books} (${s.freed} freed, ${s.finished} finished)`],
    ["Listening on the shelf", hours(s.hours_total)],
    ["Heard so far", hours(s.hours_heard)],
  ];
  if (s.longest) rows.push(["Longest", `${s.longest.title} (${hours(s.longest.hours)})`]);
  const names = (list) => list.map((r) => `${r.name} (${hours(r.hours)})`).join(", ");
  if (s.top_authors.length) rows.push(["Top authors", names(s.top_authors)]);
  if (s.top_narrators.length) rows.push(["Top narrators", names(s.top_narrators)]);
  if (s.complete_series.length) rows.push(["Series with no gaps", s.complete_series.map((c) => `${c.name} (1-${c.count})`).join(", ")]);
  if (s.podcasts.episodes) rows.push(["Podcasts", `${s.podcasts.episodes} episodes of ${s.podcasts.shows} shows, ${hours(s.podcasts.hours_heard)} heard`]);
  $("stats-body").replaceChildren(el("dl", {}, ...rows.flatMap(([k, v]) => [el("dt", {}, k), el("dd", {}, v)])));
  box.hidden = false;
}

// Minutes per day for the last seven days, from the listening diary.
async function loadWeek() {
  const w = await api("week").catch(() => null);
  const box = $("week");
  if (!w || !w.days.some((d) => d > 0)) { box.hidden = true; return; }
  const most = Math.max(...w.days);
  const names = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
  // The server's day numbers count from 1970-01-01, a Thursday; its clock decides what "today" is.
  $("week-days").replaceChildren(...w.days.map((seconds, i) => {
    const day = i === 6 ? "Today" : names[(w.today - 6 + i + 4) % 7];
    const bar = el("div", { title: `${day}: ${Math.round(seconds / 60)} min` }, el("span", { textContent: day }));
    bar.style.height = `${Math.round((seconds / most) * 100)}%`;
    return bar;
  }));
  const total = Math.round(w.days.reduce((a, b) => a + b, 0) / 60);
  const parts = [`${total} min this week`];
  if (w.streak > 1) parts.push(`${w.streak} days in a row`);
  if (w.top) parts.push(`most of it ${w.top.title}`);
  $("week-text").textContent = parts.join(" · ") + ".";
  box.hidden = false;
}

// Freed folders with no ASIN: tick the right book and its ID is written in.
async function loadUnclaimed() {
  const data = await api("unclaimed").catch(() => null);
  const box = $("unclaimed");
  if (!data || !data.folders.length) { box.hidden = true; return; }
  $("unclaimed-title").textContent = `Old folders without an ID (${data.folders.length})`;
  $("unclaimed-rows").replaceChildren(...data.folders.map((f) => {
    const pick = el("select", { "aria-label": `Book in ${f.folder}` },
      el("option", { value: "", textContent: "Pick a book" }),
      ...data.books.map((b) => el("option", { value: b.asin, textContent: `${b.title} (${b.asin})`, selected: f.guess && f.guess.asin === b.asin })));
    const tick = el("input", { type: "checkbox", "aria-label": `Write the ID into ${f.folder}` });
    pick.addEventListener("change", () => { if (!pick.value) tick.checked = false; });
    const row = el("div", { class: "claim-row" }, tick, el("code", { textContent: f.folder }), pick);
    row.dataset.folder = f.folder;
    return row;
  }));
  box.hidden = false;
}

$("claim-go").addEventListener("click", guarded(async () => {
  let wrote = 0;
  for (const row of $("unclaimed-rows").children) {
    const [tick, , pick] = row.children;
    if (!tick.checked || !pick.value) continue;
    const done = await api("claim", { folder: row.dataset.folder, asin: pick.value });
    say(`${row.dataset.folder} is ${done.title} now.`);
    wrote++;
  }
  if (!wrote) throw new Error("Tick the folders whose book is right first.");
  loadBooks();
}));

async function loadVerified() {
  const data = await api("verify").catch(() => null);
  const body = $("verify-body");
  if (!data || data.problems === null) { body.replaceChildren(); return; }
  if (!data.problems.length) { body.replaceChildren(el("p", { class: "muted", textContent: "Every freed book looks whole." })); return; }
  $("verify").open = true;
  body.replaceChildren(el("ul", { class: "found" }, ...data.problems.map((p) =>
    el("li", {}, el("b", { textContent: p.title || p.asin }), ` · ${p.trouble} `, el("code", { textContent: p.folder })))));
}

$("verify-go").addEventListener("click", job("verify"));

async function loadGaps() {
  const data = await api("gaps").catch(() => null);
  const body = $("gaps-body");
  if (!data || data.gaps === null) { body.replaceChildren(); return; }
  if (!data.gaps.length) { body.replaceChildren(el("p", { class: "muted", textContent: "No gaps in the series you own." })); return; }
  body.replaceChildren(el("ul", { class: "found" }, ...data.gaps.map((g) =>
    el("li", {}, el("b", { textContent: g.series }), ` (you own ${g.owned.join(", ")}): `,
      ...g.missing.flatMap((m, i) => [i ? ", " : "",
        el("a", { href: m.store, target: "_blank", rel: "noopener noreferrer", textContent: `${m.number}${m.title ? " " + m.title : ""}` }),
        m.wished ? " (wished)" : ""])))));
}

$("gaps-go").addEventListener("click", job("gaps"));

// A backup goes up as it is: the server checks it's one of ours.
$("restore-go").addEventListener("click", guarded(async () => {
  const file = $("restore-file").files[0];
  if (!file) throw new Error("Pick a backup file first.");
  const reply = await fetch("api/restore", {
    method: "POST", credentials: "same-origin", body: await file.text(),
    headers: { "X-Bookworm": "1", "Content-Type": "application/json" },
  });
  const data = await reply.json().catch(() => ({}));
  if (!reply.ok) throw new Refused(reply.status, data.error || `The server said ${reply.status}.`);
  for (const line of data.lines) say(line);
  loadBooks();
  loadSettings();
}));

function size(bytes) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (bytes >= 1024 && i < units.length - 1) { bytes /= 1024; i++; }
  return `${bytes.toFixed(i > 1 ? 1 : 0)} ${units[i]}`;
}

// How much the locked downloads take, and a two-click button to delete the freed ones.
async function loadStorage() {
  const s = await api("storage").catch(() => null);
  const box = $("storage");
  if (!s || (!s.locked_files && !s.part_files)) { box.hidden = true; return; }
  const parts = [];
  if (s.locked_files) parts.push(`Locked downloads: ${size(s.locked_bytes)} in ${s.locked_files} file(s), ${size(s.freed_bytes)} of it for books already freed.`);
  if (s.part_files) parts.push(`Leftover .part files: ${size(s.part_bytes)}.`);
  $("storage-text").textContent = parts.join(" ");
  const clean = $("storage-clean");
  clean.hidden = s.freed_files + s.part_files === 0;
  clean.dataset.armed = "";
  clean.classList.remove("danger");
  clean.textContent = `Delete those (${size(s.freed_bytes + s.part_bytes)})`;
  box.hidden = false;
}

$("storage-clean").addEventListener("click", guarded(async () => {
  const button = $("storage-clean");
  if (!button.dataset.armed) {
    button.dataset.armed = "1";
    button.classList.add("danger");
    button.textContent = "Gone for good, and Bust out again then needs a fresh download. Click again to delete";
    return;
  }
  await api("storage/clean", {});
  say("Clearing out the cage...");
  poll();
}));

function drawBooks(data) {
  const list = $("books");
  list.replaceChildren(...state.books.map(bookRow));
  $("empty").hidden = state.books.length > 0;
  $("empty-title").textContent = data.loaded ? "Nothing matches. The bookworm shrugs." : "The bookworm is napping. zzz";
  $("empty-hint").textContent = data.loaded
    ? "Try another filter, or clear the search."
    : 'Poke it with "Show me my books!" to see your shelf.';
  $("count").textContent = data.loaded ? `${state.books.length} shown of ${data.total} on your shelf · ${state.picked.size} picked` : "";
}

function bookRow(b) {
  const picked = state.picked.has(b.asin);
  const badges = [
    b.freed && el("span", { class: "badge free", textContent: "FREE!" }),
    !b.freed && b.downloaded && el("span", { class: "badge grabbed", textContent: "grabbed" }),
    b.wished && el("span", { class: "badge wish", textContent: "wishlist" }),
    b.hidden && el("span", { class: "badge hidden", textContent: "hidden" }),
  ].filter(Boolean);
  const cover = b.cover
    ? el("img", { src: "api/cover/" + encodeURIComponent(b.asin), alt: "", loading: "lazy" })
    : el("div", { class: "blank" });
  const box = el("input", { type: "checkbox", checked: picked, disabled: b.wished, "aria-label": "Pick " + b.title });
  const row = el("article", { class: "book" + (picked ? " picked" : "") + (b.freed ? " freed" : ""), id: "book-" + b.asin },
    box, cover,
    el("div", {},
      el("h3", {}, ...badges, b.title),
      el("div", { class: "details", textContent: b.details }),
      b.description ? el("details", {}, el("summary", { textContent: "What's it about?" }), el("p", { textContent: b.description })) : null),
    el("button", { class: "pencil", title: "Stars, tags and fixes", textContent: "✎", onclick: () => openEdit(b) }));
  box.addEventListener("change", () => {
    if (box.checked) state.picked.add(b.asin); else state.picked.delete(b.asin);
    row.classList.toggle("picked", box.checked);
    $("count").textContent = $("count").textContent.replace(/\d+ picked$/, `${state.picked.size} picked`);
  });
  return row;
}

$("pick-all").addEventListener("click", () => {
  state.books.filter((b) => !b.wished).forEach((b) => state.picked.add(b.asin));
  loadBooks();
});
$("pick-none").addEventListener("click", () => {
  state.picked.clear();
  loadBooks();
});

/** A button that starts a server job. A function declaration, so buttons wired above can use it. */
function job(path, body = {}) {
  return guarded(async () => {
    await api(path, body);
    poll();
  });
}

function grab(convert) {
  return guarded(async () => {
    if (!state.picked.size) throw new Error("Pick some books first. Tick the boxes on the shelf.");
    await api("grab", { asins: [...state.picked], convert });
    poll();
  });
}

$("refresh").addEventListener("click", job("refresh"));
$("grab").addEventListener("click", grab(false));
$("bust").addEventListener("click", grab(true));
$("grab-new").addEventListener("click", job("grab-new"));
$("cancel").addEventListener("click", job("cancel"));

// ---- Stars, tags and fixes ----

const FIX_FIELDS = ["title", "author", "narrator", "series", "sequence", "year"];
let stars = 0;

function drawStars() {
  $("stars").replaceChildren(...[1, 2, 3, 4, 5].map((n) => el("button", {
    type: "button", class: n <= stars ? "on" : "", textContent: "★", "aria-label": `${n} stars`,
    onclick: () => { stars = stars === n ? 0 : n; drawStars(); },
  })));
}

function openEdit(b) {
  state.editing = b;
  const form = $("edit-form");
  $("edit-title").textContent = "Fix up " + b.title;
  stars = b.stars;
  drawStars();
  form.tags.value = b.tags.join(", ");
  form.hidden.checked = b.hidden;
  for (const f of FIX_FIELDS) {
    form[f].value = b.fix[f];
    form[f].placeholder = b.audible[f];
  }
  $("edit").showModal();
}

$("edit").addEventListener("close", guarded(async () => {
  const b = state.editing;
  if ($("edit").returnValue !== "save" || !b) return;
  const form = $("edit-form");
  const fix = Object.fromEntries(FIX_FIELDS.map((f) => [f, form[f].value]));
  await api("marks", { asin: b.asin, stars, hidden: form.hidden.checked, tags: form.tags.value, fix });
  loadBooks();
}));

// ---- Listen ----

const SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2];
const audio = $("audio");
const player = { book: null, books: [], file: 0, fileOf: null, spots: {}, loading: false, sync: false, synced: 0 };
const DEFAULT_SPEED = "bookworm-speed";
const FADE = 10;
const sleep = { end: 0, chapter: false };
const SYNC_EVERY = 120000;

function clock(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 3600)}:${String(Math.floor(s / 60) % 60).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

async function loadListen() {
  const got = await Promise.all([api("listen"), api("position")]).catch(oops);
  if (!got) return;
  const [data, spots] = got;
  player.spots = spots;
  player.books = data.books;
  $("listen-books").replaceChildren(...data.books.map((b) => {
    const spot = spots[b.id];
    const detail = [
      b.author,
      b.files.length > 1 ? `${b.files.length} chapters` : "",
      spot ? "left at " + (b.files.length > 1 ? `chapter ${spot.file + 1}, ` : "") + clock(spot.seconds) : "",
    ].filter(Boolean).join(" · ");
    return el("li", {}, el("button", { class: "ghost listen-book", onclick: () => openBook(b) },
      el("strong", { textContent: b.title }),
      el("span", { class: "muted small", textContent: detail })));
  }));
  if (!data.books.length) $("listen-books").append(el("li", { class: "muted", textContent: "No freed books yet. Bust some out first." }));
}

function openBook(b, autoplay = false) {
  saveSpot();
  pushAudible();
  player.book = b;
  const spot = player.spots[b.id];
  // Each book keeps its own speed; a book never played starts at the last speed picked.
  $("speed").value = String((spot && spot.speed) || localStorage.getItem(DEFAULT_SPEED) || "1");
  const file = spot ? Math.min(spot.file, b.files.length - 1) : 0;
  playFile(file, spot ? spot.seconds : 0, autoplay);
  for (const id of ["back", "play", "ahead"]) $(id).disabled = false;
  checkAudible(b, spot ? spot.seconds : 0);
}

/** Audible's spot syncs only for one-file books: a chapter split has no whole-book clock here. */
async function checkAudible(b, local) {
  const jump = $("audible-jump");
  jump.hidden = true;
  player.sync = false;
  player.synced = local;
  if (!b.asin || b.files.length !== 1) return;
  const data = await api("audible/position?asin=" + encodeURIComponent(b.asin)).catch(() => null);
  if (!data || player.book !== b) return;
  player.sync = true;
  if (data.seconds === null || data.seconds <= local + 30) return;
  jump.textContent = `Jump to where Audible says (${clock(data.seconds)})`;
  jump.hidden = false;
  jump.onclick = () => {
    jump.hidden = true;
    player.synced = data.seconds;
    if (player.loading) playFile(0, data.seconds, false);
    else audio.currentTime = data.seconds;
  };
}

function pushAudible() {
  const b = player.book;
  if (!b || !player.sync || player.loading || !Number.isFinite(audio.currentTime)) return;
  const seconds = Math.floor(audio.currentTime);
  if (Math.abs(seconds - player.synced) <= 5) return;
  player.synced = seconds;
  api("audible/position", { asin: b.asin, seconds }, "PUT").catch(() => {});
}

function playFile(index, at = 0, autoplay = true) {
  // Moving on within a book: keep where the last file got to, so the diary counts its end.
  if (player.book && player.fileOf === player.book.id) saveSpot();
  player.fileOf = player.book && player.book.id;
  player.file = index;
  player.loading = true;
  audio.src = "api/audio?f=" + encodeURIComponent(player.book.files[index].path);
  // Assigned, not added, so switching before the file loads doesn't leave the old one waiting.
  audio.onloadedmetadata = () => {
    audio.onloadedmetadata = null;
    audio.currentTime = Math.min(at, audio.duration || at);
    player.loading = false;
    if (autoplay) audio.play().catch(oops);
  };
  setSpeed();
  drawNow();
  drawSession();
}

function drawNow() {
  const b = player.book;
  const split = b.files.length > 1;
  $("now-title").textContent = b.title;
  $("now-detail").textContent = [b.author, split ? `Chapter ${player.file + 1} of ${b.files.length}` : ""].filter(Boolean).join(" · ");
  $("prev-file").hidden = $("next-file").hidden = !split;
  $("sleep-chapter").hidden = !split;
  if (!split && sleep.chapter) setSleep("");
  $("prev-file").disabled = player.file === 0;
  $("next-file").disabled = player.file === b.files.length - 1;
  $("chapters").replaceChildren(...(split ? b.files : []).map((f, i) => el("li", {},
    el("button", { class: "ghost small" + (i === player.file ? " on" : ""), textContent: f.name.replace(/\.[^.]+$/, ""), onclick: () => playFile(i) }))));
}

function saveSpot() {
  const b = player.book;
  if (!b || player.loading || !Number.isFinite(audio.currentTime)) return;
  const spot = { book: b.id, file: player.file, seconds: Math.floor(audio.currentTime * 10) / 10, speed: Number($("speed").value) };
  player.spots[b.id] = spot;
  api("position", spot, "PUT").catch(() => {});
}

function setSpeed() {
  audio.defaultPlaybackRate = audio.playbackRate = Number($("speed").value);
}

SPEEDS.forEach((s) => $("speed").append(el("option", { value: s, textContent: s + "×" })));
$("speed").value = localStorage.getItem(DEFAULT_SPEED) || "1";
$("speed").addEventListener("change", () => {
  localStorage.setItem(DEFAULT_SPEED, $("speed").value);
  setSpeed();
  saveSpot();
});

// Lock screen, headset and keyboard media keys.
function drawSession() {
  const b = player.book;
  if (typeof navigator === "undefined" || !navigator.mediaSession || typeof MediaMetadata === "undefined" || !b) return;
  navigator.mediaSession.metadata = new MediaMetadata({
    title: b.title,
    artist: b.author,
    album: b.files.length > 1 ? `Chapter ${player.file + 1} of ${b.files.length}` : "",
    artwork: b.asin ? [{ src: new URL("api/cover/" + encodeURIComponent(b.asin), location.href).href }] : [],
  });
}

if (typeof navigator !== "undefined" && navigator.mediaSession) {
  const actions = {
    play: () => audio.play().catch(oops),
    pause: () => audio.pause(),
    seekbackward: () => nudge(-30)(),
    seekforward: () => nudge(30)(),
    seekto: (d) => { audio.currentTime = d.seekTime; },
    previoustrack: () => { if (player.book && player.file > 0) playFile(player.file - 1); },
    nexttrack: () => { if (player.book && player.file < player.book.files.length - 1) playFile(player.file + 1); },
  };
  for (const [action, run] of Object.entries(actions)) {
    try { navigator.mediaSession.setActionHandler(action, run); } catch (e) { /* not on this browser */ }
  }
}

// Sleep timer: minutes from when it is set, or the end of the chapter, fading out over the last 10 s.
function setSleep(value) {
  $("sleep").value = value;
  sleep.chapter = value === "chapter";
  sleep.end = value && !sleep.chapter ? Date.now() + Number(value) * 60000 : 0;
  audio.volume = 1;
  $("sleep-left").textContent = "";
}

function sleepLeft() {
  if (sleep.chapter) return (audio.duration - audio.currentTime) / (audio.playbackRate || 1);
  return sleep.end ? (sleep.end - Date.now()) / 1000 : Infinity;
}

$("sleep").addEventListener("change", () => setSleep($("sleep").value));
setInterval(() => {
  if (!sleep.end && !sleep.chapter) return;
  const left = sleepLeft();
  if (!Number.isFinite(left)) return;
  if (left <= 0) {
    audio.pause();
    setSleep("");
    return;
  }
  if (!audio.paused) audio.volume = Math.min(1, left / FADE);
  $("sleep-left").textContent = clock(left) + " left";
}, 500);

const nudge = (seconds) => () => {
  audio.currentTime = Math.min(Math.max(0, audio.currentTime + seconds), audio.duration || 0);
};
$("back").addEventListener("click", nudge(-30));
$("ahead").addEventListener("click", nudge(30));
$("play").addEventListener("click", () => (audio.paused ? audio.play().catch(oops) : audio.pause()));
$("prev-file").addEventListener("click", () => playFile(player.file - 1));
$("next-file").addEventListener("click", () => playFile(player.file + 1));
$("listen-reload").addEventListener("click", loadListen);
audio.addEventListener("play", () => { $("play").textContent = "Pause"; });
audio.addEventListener("pause", () => {
  $("play").textContent = "Play";
  saveSpot();
  pushAudible();
});
audio.addEventListener("ended", () => {
  if (sleep.chapter) return setSleep("");
  if (player.file < player.book.files.length - 1) return playFile(player.file + 1);
  // A book in parts goes on to its next part.
  const next = player.book.next && player.books.find((b) => b.id === player.book.next);
  if (next) {
    // A part not started yet starts at the top, at this part's speed; one started keeps its own.
    if (!player.spots[next.id]) player.spots[next.id] = { book: next.id, file: 0, seconds: 0, speed: Number($("speed").value) };
    openBook(next, true);
  }
});
// Saved straight after a seek, so listening again from an earlier spot counts in the diary.
audio.addEventListener("seeked", () => { if (!player.loading) saveSpot(); });
audio.addEventListener("error", () => { if (player.book) oops(new Error("The player choked on that file.")); });
setInterval(() => { if (!audio.paused) saveSpot(); }, 15000);
setInterval(() => { if (!audio.paused) pushAudible(); }, SYNC_EVERY);
window.addEventListener("pagehide", () => {
  saveSpot();
  pushAudible();
});

// ---- Accounts and sign-in ----

async function loadAccounts() {
  const data = await api("accounts").catch(oops);
  if (!data) return;
  $("accounts").replaceChildren(...data.accounts.map((label, i) => el("li", {},
    el("span", { textContent: "Signed in: " + label }),
    i > 0 ? el("button", { class: "ghost small", textContent: "Sign this one out", onclick: job2("accounts/drop", { index: i }, loadAccounts) }) : null)));
  if (!data.accounts.length) $("accounts").append(el("li", { class: "muted", textContent: "No library card yet. Pick your store and sign in." }));
  $("sign-out-main").hidden = !data.accounts.length;
  $("plain-left").hidden = !data.plain_left;
  fillSelect($("store"), data.stores, true);
  $("adding").checked = data.accounts.length > 0;
}

const job2 = (path, body, then) => guarded(async () => {
  await api(path, body);
  then();
});

// Reading the clipboard needs HTTPS or localhost; elsewhere the address goes in the box.
const canPaste = window.isSecureContext && !!navigator.clipboard?.readText;

async function finishSignIn(address) {
  if (!address) throw new Error("Paste the address of the error page first.");
  if (!/[?&]openid\.oa2\.authorization_code=[^&#]+/.test(address)) {
    throw new Error("That address has no sign-in code in it. Copy the whole address of the error page.");
  }
  $("landing").value = "";
  await api("signin/finish", { address });
  $("sign-in-steps").hidden = true;
  poll();
}

$("sign-in").addEventListener("click", guarded(async () => {
  const data = await api("signin/start", { country: $("store").value, adding: $("adding").checked });
  $("amazon-link").href = data.url;
  $("paste-finish").hidden = !canPaste;
  $("paste-hint").hidden = true;
  $("sign-in-steps").hidden = false;
  window.open(data.url, "_blank", "noopener,noreferrer");
}));

$("finish-sign-in").addEventListener("click", guarded(() => finishSignIn($("landing").value.trim())));

$("paste-finish").addEventListener("click", guarded(async () => {
  let address;
  try {
    address = await navigator.clipboard.readText();
  } catch {
    $("paste-hint").hidden = false;
    $("landing").focus();
    return;
  }
  await finishSignIn(address.trim());
}));

$("sign-out-main").addEventListener("click", guarded(async () => {
  if (!confirm("Sign out the main account? Added accounts go with it. The old sign-in folder is kept as a backup next to it.")) return;
  await api("accounts/sign-out", {});
  state.picked.clear();
  loadAccounts();
  loadBooks();
  poll();
}));

$("drop-plain").addEventListener("click", guarded(async () => {
  if (!confirm("Delete the unlocked audible.json? audible-cli will need its own sign-in after this.")) return;
  await api("accounts/drop-plain", {});
  loadAccounts();
}));

$("never-mind").addEventListener("click", () => {
  $("landing").value = "";
  $("sign-in-steps").hidden = true;
});

// ---- Glue ----

async function loadFiles() {
  const data = await api("files").catch(oops);
  if (!data) return;
  state.glue = state.glue.filter((f) => data.files.includes(f));
  $("glue-files").replaceChildren(...data.files.map((f) => {
    const box = el("input", { type: "checkbox", checked: state.glue.includes(f) });
    box.addEventListener("change", () => {
      state.glue = box.checked ? [...state.glue, f] : state.glue.filter((g) => g !== f);
      drawGlue();
    });
    return el("li", {}, el("label", {}, box, el("span", { textContent: f })));
  }));
  if (!data.files.length) $("glue-files").append(el("li", { class: "muted", textContent: "No freed books yet. Bust some out first." }));
  drawGlue();
}

function drawGlue() {
  $("glue-order").replaceChildren(...state.glue.map((f) => el("li", { textContent: f })));
  if (state.glue.length && !$("glue-name").value) {
    const first = state.glue[0];
    const dir = first.includes("/") ? first.slice(0, first.lastIndexOf("/")) : "";
    const ext = first.slice(first.lastIndexOf("."));
    $("glue-name").value = (dir ? dir + " (glued)/" : "") + "Glued" + ext;
  }
}

$("glue-reload").addEventListener("click", loadFiles);
$("glue-go").addEventListener("click", guarded(async () => {
  await api("glue", { files: state.glue, name: $("glue-name").value.trim() });
  state.glue = [];
  $("glue-name").value = "";
  drawGlue();
  poll();
}));

// ---- Gear up ----

const SETTINGS_TEXT = ["source", "output", "copy_to", "template", "abs_url", "ntfy"];
const SETTINGS_BOOL = ["mp3", "split", "small_downloads", "delete_locked", "watch"];

async function loadSettings() {
  const s = await api("settings").catch(oops);
  if (!s) return;
  const form = $("settings");
  SETTINGS_TEXT.forEach((k) => { form[k].value = s[k]; });
  SETTINGS_BOOL.forEach((k) => { form[k].checked = s[k]; });
  form.hours.value = s.hours;
  form.copy_to.placeholder = `empty for none, or a folder inside ${s.copies}`;
  form.abs_token.placeholder = s.abs_token_set ? "saved; leave empty to keep it" : "from Audiobookshelf's settings, Users, your user";
  const select = form.abs_library;
  if (![...select.options].some((o) => o.value === s.abs_library)) {
    select.replaceChildren(el("option", { value: s.abs_library, textContent: s.abs_library || "(none)" }));
  }
  select.value = s.abs_library;
  drawDownloads(s);
}

function drawDownloads(s) {
  $("bookmarks-link").hidden = $("notes-link").hidden = !s.has_bookmarks;
}

async function loadVersion() {
  const v = await api("version").catch(() => null);
  if (!v) return;
  $("version").textContent = `Bookworm-arr ${v.version}` + (v.checks ? "" : " (update check is off)");
  $("update-link").textContent = v.newer ? `${v.latest} is out. Have a look.` : "";
  $("update-link").hidden = !v.newer;
}

$("settings").addEventListener("submit", guarded(async (event) => {
  event.preventDefault();
  const form = $("settings");
  const body = { hours: Number(form.hours.value) || 6, abs_token: form.abs_token.value, abs_library: form.abs_library.value };
  SETTINGS_TEXT.forEach((k) => { body[k] = form[k].value; });
  SETTINGS_BOOL.forEach((k) => { body[k] = form[k].checked; });
  await api("settings", body);
  form.abs_token.value = "";
  say("Gear saved. Looking sharp.", "good");
  loadSettings();
  loadBooks();
}));

$("abs-find").addEventListener("click", guarded(async () => {
  const form = $("settings");
  const data = await api("abs/libraries", { url: form.abs_url.value, token: form.abs_token.value });
  const keep = form.abs_library.value;
  form.abs_library.replaceChildren(...data.libraries.map((l) => el("option", { value: l.id, textContent: l.name })));
  if (data.libraries.some((l) => l.id === keep)) form.abs_library.value = keep;
  say(`Audiobookshelf has ${data.libraries.length} book libraries. Pick one and save.`, "good");
}));

// ---- Hooks ----

const HOOK_SECRETS = { jellyfin_key: "jellyfin_key_set", plex_token: "plex_token_set", webhook: "webhook_set" };
const forget = new Set();

async function loadHooks() {
  const h = await api("hooks").catch(oops);
  if (!h) return;
  const form = $("hooks");
  form.jellyfin_url.value = h.jellyfin_url;
  form.plex_url.value = h.plex_url;
  forget.clear();
  for (const [field, set] of Object.entries(HOOK_SECRETS)) {
    form[field].value = "";
    form[field].placeholder = h[set] ? "saved; leave empty to keep it" : "";
  }
  if (h.webhook_discord) form.webhook.placeholder = "a Discord webhook is saved; leave empty to keep it";
}

for (const button of document.querySelectorAll("[data-forget]")) {
  button.addEventListener("click", () => {
    const field = $("hooks")[button.dataset.forget];
    forget.add(button.dataset.forget);
    field.value = "";
    field.placeholder = "forgotten when you save";
  });
}

for (const button of document.querySelectorAll("[data-test]")) {
  button.addEventListener("click", guarded(async () => {
    await api("hooks/test", { hook: button.dataset.test });
    say(`Poking ${button.dataset.test}...`);
    setTimeout(poll, 1500);
    setTimeout(poll, 11000);
  }));
}

$("hooks").addEventListener("submit", guarded(async (event) => {
  event.preventDefault();
  const form = $("hooks");
  const body = { jellyfin_url: form.jellyfin_url.value, plex_url: form.plex_url.value };
  for (const field of Object.keys(HOOK_SECRETS)) {
    // A newly typed secret wins over an earlier "Forget".
    body[field] = form[field].value || (forget.has(field) ? "" : null);
  }
  await api("hooks", body);
  say("Hooks saved.", "good");
  loadHooks();
}));

$("check-now").addEventListener("click", guarded(async () => {
  await api("check", {});
  $("check-result").textContent = "Poking Audible...";
  setTimeout(poll, 4000);
}));

$("collect-bookmarks").addEventListener("click", job("bookmarks"));

$("show-key").addEventListener("click", guarded(async () => {
  const input = $("api-key");
  if (input.type === "text") {
    input.type = "password";
    input.value = "";
    $("show-key").textContent = "Show";
    return;
  }
  input.value = (await api("apikey")).key;
  input.type = "text";
  $("show-key").textContent = "Hide";
}));

$("new-key").addEventListener("click", guarded(async () => {
  if (!confirm("Make a new API key? Scripts using the old one stop working.")) return;
  $("api-key").value = (await api("apikey", {})).key;
  $("api-key").type = "text";
  $("show-key").textContent = "Hide";
}));

$("password-form").addEventListener("submit", guarded(async (event) => {
  event.preventDefault();
  await api("password", { old: $("old-password").value, new: $("new-password").value });
  $("old-password").value = $("new-password").value = "";
  say("New password set. Every other browser got logged out.", "good");
}));

// ---- Log, progress and the fun bits ----

function say(line, kind = "") {
  const log = $("log");
  const stuck = log.scrollTop + log.clientHeight >= log.scrollHeight - 4;
  log.append(el("li", { class: kind, textContent: line }));
  while (log.children.length > 300) log.firstChild.remove();
  if (stuck) log.scrollTop = log.scrollHeight;
}

function kind(line) {
  if (line.startsWith("done ") || line.startsWith("Signed in") || line.startsWith("Finished")) return "good";
  if (line.startsWith("fail ") || line.includes("[BB-") || line.startsWith("Couldn't")) return "bad";
  return "";
}

function confetti() {
  const box = $("confetti");
  const colours = ["#ff9f43", "#2bd4c4", "#ff5c7a", "#f3eeff"];
  for (let i = 0; i < 60; i++) {
    const bit = el("i");
    bit.style.left = Math.random() * 100 + "vw";
    bit.style.background = colours[i % colours.length];
    bit.style.animationDelay = Math.random() * 0.6 + "s";
    bit.style.setProperty("--dx", (Math.random() * 40 - 20) + "vw");
    bit.style.setProperty("--spin", (Math.random() * 1080 - 540) + "deg");
    box.append(bit);
    setTimeout(() => bit.remove(), 3200);
  }
}

let pollTimer;
async function poll() {
  clearTimeout(pollTimer);
  let status;
  try {
    status = await api("status?since=" + state.since);
  } catch (e) {
    if (!(e instanceof Refused)) say("Lost the server for a moment. Trying again...", "bad");
    pollTimer = setTimeout(poll, 5000);
    return;
  }
  for (const { line } of status.lines) {
    say(line, kind(line));
    if (line.startsWith("done ")) confetti();
  }
  state.since = status.last;
  const wasBusy = state.busy;
  state.busy = status.busy;
  $("busy").hidden = !status.busy;
  $("busy-name").textContent = status.busy ? status.busy + "..." : "";
  $("mascot").classList.toggle("wiggle", Boolean(status.busy));
  $("cancel").hidden = !status.busy;
  const bar = $("progress");
  bar.classList.toggle("unknown", Boolean(status.busy) && status.progress === null);
  bar.style.width = status.busy && status.progress !== null ? Math.round(status.progress * 100) + "%" : "";
  for (const id of ["refresh", "grab", "bust", "grab-new", "retry-failed", "glue-go", "collect-bookmarks", "finish-sign-in", "paste-finish"]) {
    $(id).disabled = Boolean(status.busy);
  }
  drawCheck(status.check);
  document.querySelector(".chomp").classList.remove("done");
  if (wasBusy && !status.busy) {
    // The last sprite frame, the wink, as a "done" pose for a moment.
    $("busy").hidden = false;
    $("busy-name").textContent = "Done!";
    document.querySelector(".chomp").classList.add("done");
    setTimeout(() => { if (!state.busy) $("busy").hidden = true; }, 3000);
    loadBooks();
    loadAccounts();
    // Only the links: filling in the form again would wipe settings being typed.
    api("settings").then(drawDownloads, () => {});
  }
  pollTimer = setTimeout(poll, status.busy ? 1000 : 5000);
}

function drawCheck(check) {
  if (!check || !check.steps) return;
  const failed = check.steps.find((s) => !s.ok);
  const when = new Date(check.at * 1000).toLocaleString();
  $("check-result").textContent = failed
    ? `Last self-check (${when}) tripped on ${failed.step}: ${failed.error}`
    : `Last self-check (${when}): all ${check.steps.length} steps happy.`;
}

$("oops-close").addEventListener("click", () => { $("oops").hidden = true; });

boot().catch(oops);
