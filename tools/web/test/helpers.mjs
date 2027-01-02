// Shared test helpers: load the built core in a bare context (no TextEncoder,
// TextDecoder, timers or fetch), and the recorded service responses of crates/core's tests.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
export const DIST = join(ROOT, "dist");
export const FX = join(ROOT, "crates", "core", "tests", "fixtures");
export const fixture = (name) => JSON.parse(readFileSync(join(FX, name), "utf8"));

/** A bare JavaScript context: only what the language itself has, plus Intl. */
export function bareContext(extra = {}) {
  const ctx = vm.createContext({ Intl, console, ...extra });
  vm.runInContext("globalThis.globalThis = globalThis;", ctx);
  return ctx;
}
/** Loads web scripts into one context, in order (as index.html does). */
export function load(ctx, files) {
  for (const f of files) vm.runInContext(readFileSync(f, "utf8"), ctx, { filename: f });
  return vm.runInContext("globalThis.WD", ctx);
}
export const coreFile = join(DIST, "web", "js");
export function builtCore() {
  const code = readFileSync(join(DIST, "core.cjs"), "utf8").replace(/\nmodule\.exports = globalThis\.WD\.core;\n$/, "");
  const ctx = bareContext();
  vm.runInContext(code, ctx, { filename: "core.cjs" });
  return { ctx, WD: vm.runInContext("globalThis.WD", ctx) };
}
export const webFile = (name) => join(ROOT, "web", "js", name);

/** 51 runs spread around the recorded daily forecast, as the ensemble service answers. */
function ensemble(om) {
  const daily = { time: om.daily.time };
  for (const v of ["temperature_2m_max", "temperature_2m_min"]) {
    for (let run = 0; run < 51; run++) daily[v + (run ? `_member${String(run).padStart(2, "0")}` : "")] = om.daily[v].map((t) => t == null ? null : t + (run - 25) / 2.5);
  }
  return { utc_offset_seconds: om.utc_offset_seconds, daily };
}

/** A pretend internet built from the recorded responses: the same URLs the app asks for.
 *  `opts.fail` maps a URL part to a status (or "network") to make that service fail. */
export function world(c, opts = {}) {
  const stations = fixture("stations-chicago.json");
  const raw = fixture("station-report-kmdw.json");
  /* the recorded report, taken 15 minutes before the recorded forecasts */
  const report = { ...raw, properties: { ...raw.properties, timestamp: new Date(c.now - 15 * 60e3).toISOString() } };
  const log = [];
  const base = "https://api.weather.gov";
  const grid = `${base}/gridpoints/LOT/76,73`;
  const routes = [
    [/^https:\/\/api\.weather\.gov\/points\//, () => ({ properties: { forecast: `${grid}/forecast`, forecastHourly: `${grid}/forecast/hourly`, timeZone: c.nws?.timeZone || "America/Chicago", observationStations: `${grid}/stations`, radarStation: "KLOT" } })],
    [/\/forecast$/, () => c.nws ? { properties: { periods: c.nws.daily, elevation: { value: 181.1 } } } : 500],
    [/\/forecast\/hourly$/, () => c.nws ? { properties: { periods: c.nws.hourly, elevation: { value: 181.1 } } } : 500],
    [/\/alerts\/active\?point=/, () => c.nws ? { features: c.nws.alerts } : 500],
    [/\/stations$/, () => stations],
    [/\/stations\/[A-Z0-9]+\/observations\/latest$/, (m) => opts.report === undefined ? report : typeof opts.report === "function" ? opts.report(m.input, report) : opts.report],
    [/^https:\/\/api\.open-meteo\.com\//, () => c.om ?? 500],
    [/^https:\/\/ensemble-api\.open-meteo\.com\//, () => c.om ? ensemble(c.om) : 500],
    [/^https:\/\/api\.zippopotam\.us\/us\/(\d{5})$/, (m) => m[1] === "60601" ? { places: [{ "place name": "Chicago", "state abbreviation": "IL", latitude: "41.8858", longitude: "-87.6181" }] } : m[1] === "62701" ? { places: [{ "place name": "Springfield", "state abbreviation": "IL", latitude: "39.8017", longitude: "-89.6437" }] } : 404],
    [/^https:\/\/geocoding-api\.open-meteo\.com\//, () => ({ results: [] })],
  ];
  function answer(url) {
    for (const [part, how] of Object.entries(opts.fail || {})) {
      if (url.includes(part)) {
        const h = typeof how === "function" ? how(url) : how;
        if (h === "network") throw new Error("The Internet connection appears to be offline.");
        if (h != null) return { status: h, json: null };
      }
    }
    for (const [re, f] of routes) {
      const m = url.match(re);
      if (m) {
        const v = f(m);
        return typeof v === "number" ? { status: v, json: null } : { status: 200, json: JSON.parse(JSON.stringify(v)) };
      }
    }
    return { status: 404, json: null };
  }
  return {
    log,
    get(url, accept, ms) {
      log.push(url);
      try { return Promise.resolve(answer(url)); } catch (e) { return Promise.reject(e); }
    },
  };
}

/** A clock that only moves when told; sleeps resolve when it passes their time. */
export function fakeClock(start) {
  let t = start;
  const waits = [];
  return {
    now: () => t,
    sleep: (ms) => new Promise((r) => { waits.push({ at: t + ms, r }); }),
    async advance(ms) {
      const end = t + ms;
      for (;;) {
        waits.sort((a, b) => a.at - b.at);
        const w = waits[0];
        if (!w || w.at > end) break;
        waits.shift();
        t = w.at;
        w.r();
        for (let i = 0; i < 20; i++) await Promise.resolve();
      }
      t = end;
      for (let i = 0; i < 20; i++) await Promise.resolve();
    },
    set(v) { t = v; },
  };
}
export function memoryStore() {
  const m = new Map();
  return { load: (k) => (m.has(k) ? JSON.parse(m.get(k)) : null), save: (k, v) => m.set(k, JSON.stringify(v)), map: m };
}
/** Core + fmt + net (+ model) in one bare context, as the phone loads them. */
export function webContext(withModel) {
  const code = readFileSync(join(DIST, "core.cjs"), "utf8").replace(/\nmodule\.exports = globalThis\.WD\.core;\n$/, "");
  const ctx = bareContext({ setInterval: () => 0, clearInterval: () => {}, setTimeout: (f) => 0, navigator: { onLine: true } });
  vm.runInContext(code, ctx, { filename: "core.js" });
  const files = [webFile("fmt.js"), webFile("net.js")];
  if (withModel) files.push(webFile("model.js"));
  return load(ctx, files);
}
