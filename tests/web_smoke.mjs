// Runs web/app.js's top level against a stand-in page, so a script that throws while loading
// (and leaves the page blank) fails CI. Also checks every $("id") the script uses is in the page,
// that a job ending leaves half-typed settings alone, and that a restore shows the restored ones.
// Run: node tests/web_smoke.mjs
import { readFileSync } from "node:fs";
import vm from "node:vm";

const script = readFileSync(new URL("../web/app.js", import.meta.url), "utf8");
const page = readFileSync(new URL("../web/index.html", import.meta.url), "utf8");

const missing = [...new Set([...script.matchAll(/\$\("([\w-]+)"\)/g)].map((m) => m[1]))]
  .filter((id) => !page.includes(`id="${id}"`));
if (missing.length) {
  console.error(`app.js uses ids that index.html lacks: ${missing.join(", ")}`);
  process.exit(1);
}

// Anything: every property is another stand-in, calls return one, loops see nothing.
const anything = () =>
  new Proxy(function () {}, {
    get(_, key) {
      if (key === Symbol.iterator) return function* () {};
      if (key === Symbol.toPrimitive) return () => "";
      if (key === "then") return undefined;
      return anything();
    },
    set: () => true,
    apply: () => anything(),
    construct: () => anything(),
  });
const never = () => new Promise(() => {});
const errors = [];
const context = {
  document: anything(),
  window: anything(),
  navigator: anything(),
  localStorage: { getItem: () => null, setItem: () => {} },
  location: anything(),
  fetch: never,
  setTimeout: () => 0,
  setInterval: () => 0,
  clearTimeout: () => {},
  URLSearchParams,
  console,
  Audio: function () { return anything(); },
  matchMedia: () => anything(),
  addEventListener: () => {},
};
context.window = context;
try {
  vm.runInNewContext(script, context, { filename: "web/app.js" });
} catch (e) {
  errors.push(e);
}
if (errors.length) {
  console.error("web/app.js throws while loading:", errors[0]);
  process.exit(1);
}
console.log("web/app.js loads cleanly.");

// A page whose elements and form fields keep what is set on them.
const things = {};
const thing = (name) => (things[name] ??= new Proxy(function () {}, {
  get(kept, key) {
    if (key in kept && key !== "name" && key !== "length") return kept[key];
    if (key === Symbol.iterator) return function* () {};
    if (key === Symbol.toPrimitive) return () => "";
    if (key === "then") return undefined;
    return thing(`${name}.${String(key)}`);
  },
  apply: () => anything(),
}));
const answers = {
  "status?since=0": { lines: [], last: 0, busy: null, progress: null, signed_in: true, check: null },
  restore: { lines: [] },
  settings: { source: "/downloads", abs_url: "http://from-the-server", has_bookmarks: true, copies: "/copies" },
};
const live = {
  ...context,
  document: new Proxy(function () {}, { get: (_, key) => (key === "getElementById" ? thing : anything()) }),
  fetch: async (url) => {
    const answer = answers[url.replace("api/", "")];
    return { ok: Boolean(answer), status: answer ? 200 : 404, json: async () => answer ?? {} };
  },
};
live.window = live;
let restore;
thing("restore-go").addEventListener = (_, run) => { restore = run; };
vm.runInNewContext(script + "\nstate.busy = 'Grab';", live, { filename: "web/app.js" });
thing("settings").abs_url.value = "http://half-typed";
await live.poll();
await new Promise((done) => setTimeout(done, 50));
if (thing("settings").abs_url.value !== "http://half-typed") {
  console.error("a job ending wipes settings being typed");
  process.exit(1);
}
if (thing("bookmarks-link").hidden !== false) {
  console.error("a job ending doesn't show the bookmarks download");
  process.exit(1);
}
console.log("A job ending leaves the settings form alone.");

thing("restore-file").files = [{ text: async () => "{}" }];
await restore();
await new Promise((done) => setTimeout(done, 50));
if (thing("settings").abs_url.value !== "http://from-the-server") {
  console.error("a restore leaves the old settings in the form, and saving it undoes the restore");
  process.exit(1);
}
console.log("A restore fills the settings form in again.");
