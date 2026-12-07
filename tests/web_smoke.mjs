// Runs web/app.js's top level against a stand-in page, so a script that throws while loading
// (and leaves the page blank) fails CI. Also checks every $("id") the script uses is in the page.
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
