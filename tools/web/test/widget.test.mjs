// The Scriptable widgets, run the way the phone runs them: the loader script the web app hands
// over (with a ZIP in it) downloads the built widget from the site and runs it, in a context with
// only what Scriptable's JavaScriptCore has. Every family, in every state, drawn to a picture.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createRequire } from "node:module";
import vm from "node:vm";
import { DIST, fixture, world } from "./helpers.mjs";
import { scriptable, texts, toHtml, SIZES } from "./scriptable.mjs";

const SITE = "https://awpmap.github.io/weathadock/";
const WEB = join(DIST, "web");
const cases = fixture("cases.json");
const both = cases.find((c) => c.name === "both");
const MIN = 60e3;
const FAMILIES = Object.keys(SIZES).filter((f) => f !== "extraLarge");
const loaderSrc = readFileSync(join(WEB, "..", "..", "web", "widget", "WeathaDock.js"), "utf8");
const manifest = JSON.parse(readFileSync(join(WEB, "widget", "manifest.json"), "utf8"));
const widgetCode = readFileSync(join(WEB, "widget", manifest.file), "utf8");

/** The loader with this place filled in, as the web app's "Add to Scriptable" makes it. */
const loaderFor = (zip) => loaderSrc.replace('"@ZIP@"', JSON.stringify(zip)).replace('"@SITE@"', JSON.stringify(SITE));

/** One widget run. `w` is the pretend internet; `site` can replace the files the site serves. */
async function runWidget({ c = both, family = "medium", now = c.now, files, fail, parameter, runsInApp, site = {}, zip = "60601", source } = {}) {
  const w = world(c, { fail });
  const S = scriptable({
    now, family, parameter, runsInApp, files,
    get: async (url) => {
      if (url.startsWith(SITE)) {
        const p = new URL(url).pathname.replace(/^\/weathadock\//, "");
        if (p in site) return site[p];
        if (p === "widget/manifest.json") return { status: 200, text: JSON.stringify(manifest) };
        if (p === "widget/" + manifest.file) return { status: 200, text: widgetCode };
        return { status: 404, text: "" };
      }
      try { return await w.get(url); } catch (e) { return "network"; }
    },
  });
  const code = `(async () => {\n${source || loaderFor(zip)}\n})()`;
  const t0 = performance.now();
  const p = vm.runInContext(code, S.ctx, { filename: "WeathaDock.js" });
  let done = false, err;
  p.then(() => (done = true), (e) => { done = true; err = e; });
  for (let i = 0; i < 400 && !done; i++) await S.advance(250);
  assert.ok(done, "the run finished");
  if (err) throw err;
  return { ...S, ms: performance.now() - t0, net: w.log };
}

function checkText(all, label, { stamp = true } = {}) {
  const joined = all.join(" | ");
  assert.ok(all.length > 0, `${label}: draws something`);
  assert.ok(!/undefined|NaN|null|\[object|@ZIP@|@SITE@/.test(joined), `${label}: a broken value: ${joined}`);
  /* a widget is a picture iOS keeps: nothing that goes wrong as time passes */
  assert.ok(!/\bin \d+ (min|minutes?|hours?)\b|\bago\b|\bstarting in\b/i.test(joined), `${label}: relative time: ${joined}`);
  if (stamp) assert.ok(/(As of|Offline ·) \d{1,2}:\d{2} [AP]M|\d{1,2}:\d{2}/.test(joined), `${label}: says when its data is from: ${joined}`);
}

const rendered = [];
function keep(label, family, wgt) { rendered.push({ label, family, html: toHtml(wgt, family) }); }

for (const family of FAMILIES) {
  test(`${family}: first run fetches, draws, schedules the next run and the alert notices`, async () => {
    const r = await runWidget({ family });
    const wgt = r.log.widget;
    assert.ok(wgt, "Script.setWidget was called");
    assert.ok(r.log.completed >= 1, "Script.complete was called");
    const all = texts(wgt);
    checkText(all, family, { stamp: family !== "accessoryInline" });
    assert.match(wgt.url, /^https:\/\/awpmap\.github\.io\/weathadock\/#z=60601(&v=alerts)?$/);
    const next = wgt.refreshAfterDate.getTime() - r.clock.now;
    assert.ok(next >= 5 * MIN - 1000 && next <= 15 * MIN + 1000, `next run in ${next / MIN} min`);
    /* the alerts in effect, each once, opening the app at its alerts */
    const n = r.log.notifications;
    assert.ok(n.length >= 1 && n.length <= 3, `notices ${n.length}`);
    for (const x of n) {
      assert.match(x.identifier, /^wd-/);
      assert.equal(x.openURL, SITE + "#z=60601&v=alerts");
      assert.ok(!/undefined|NaN|null/.test(x.title + x.body), x.title + " / " + x.body);
    }
    assert.ok(r.ms < 4000, `took ${Math.round(r.ms)} ms`);
    keep("with alerts", family, wgt);
  });
}

test("a second run within 10 minutes reuses the forecast and never repeats a notice", async () => {
  const a = await runWidget({ family: "small" });
  const files = a.files;
  const b = await runWidget({ family: "medium", files, now: both.now + 4 * MIN });
  assert.equal(b.net.length, 0, "no weather requests: " + b.net.join(", "));
  assert.equal(b.log.notifications.length, 0);
  const c = await runWidget({ family: "large", files, now: both.now + 12 * MIN });
  assert.ok(c.net.length > 0, "fetches again after 10 minutes");
  assert.equal(c.log.notifications.length, 0, "the same alerts are not announced again");
});

test("no alerts, rain coming: the rain time as a clock time", async () => {
  const c = { ...both, nws: { ...both.nws, alerts: [] } };
  for (const family of FAMILIES) {
    const r = await runWidget({ c, family });
    const all = texts(r.log.widget);
    checkText(all, family + " rain", { stamp: family !== "accessoryInline" });
    if (family !== "accessoryCircular") assert.ok(all.some((t) => /Rain (at|until|likely around) \d/.test(t)), `${family}: rain time: ${all.join(" | ")}`);
    assert.equal(r.log.notifications.length, 0);
    assert.doesNotMatch(r.log.widget.url, /v=alerts/);
    keep("rain, no alerts", family, r.log.widget);
  }
});

test("dry and quiet", async () => {
  const om = JSON.parse(JSON.stringify(both.om));
  if (om.minutely_15) om.minutely_15.precipitation = om.minutely_15.precipitation.map(() => 0);
  if (om.hourly) { if (om.hourly.precipitation) om.hourly.precipitation = om.hourly.precipitation.map(() => 0); if (om.hourly.precipitation_probability) om.hourly.precipitation_probability = om.hourly.precipitation_probability.map(() => 0); }
  const nws = { ...both.nws, alerts: [], hourly: both.nws.hourly.map((h) => ({ ...h, probabilityOfPrecipitation: { value: 0 }, shortForecast: "Partly Sunny" })) };
  const c = { ...both, om, nws };
  for (const family of FAMILIES) {
    const r = await runWidget({ c, family });
    checkText(texts(r.log.widget), family + " dry", { stamp: family !== "accessoryInline" });
    keep("dry", family, r.log.widget);
  }
});

test("offline after a good run: the kept forecast, marked Offline once it is 20 minutes old", async () => {
  const a = await runWidget({ family: "medium" });
  const down = { "api.weather.gov": "network", "open-meteo": "network" };
  const b = await runWidget({ family: "medium", files: a.files, now: both.now + 12 * MIN, fail: down });
  assert.ok(texts(b.log.widget).some((t) => t.startsWith("As of ")), "12 minutes: not yet offline");
  for (const family of FAMILIES) {
    const c = await runWidget({ family, files: new Map(a.files), now: both.now + 45 * MIN, fail: down });
    const all = texts(c.log.widget);
    checkText(all, family + " offline", { stamp: family !== "accessoryInline" });
    if (["small", "medium", "large"].includes(family)) assert.ok(all.some((t) => t.startsWith("Offline · ")), `${family}: ${all.join(" | ")}`);
    keep("offline 45 min", family, c.log.widget);
  }
});

test("offline on the very first run: a clear message, not a blank widget", async () => {
  for (const family of FAMILIES) {
    const r = await runWidget({ family, fail: { "api.weather.gov": "network", "open-meteo": "network" } });
    const all = texts(r.log.widget);
    if (family === "accessoryCircular") assert.equal(r.log.widget.children[0].children[0].image.desc.symbol, "exclamationmark.icloud");
    else assert.ok(all.join(" ").length > 10, all.join(" | "));
    assert.ok(!/undefined|NaN/.test(all.join(" ")));
    keep("offline first run", family, r.log.widget);
  }
});

test("the widget's Parameter picks another place; a bad one says what to type", async () => {
  const r = await runWidget({ family: "small", parameter: "62701" });
  assert.ok(texts(r.log.widget).includes("Springfield"), texts(r.log.widget).join(" | "));
  assert.match(r.log.widget.url, /#z=62701/);
  const bad = await runWidget({ family: "small", zip: "" });
  assert.match(texts(bad.log.widget).join(" "), /5-digit ZIP/);
});

test("alerts couldn't be checked: no notices, and the widget does not claim there are none", async () => {
  const r = await runWidget({ family: "large", fail: { "/alerts/active": 503 } });
  assert.equal(r.log.notifications.length, 0);
  checkText(texts(r.log.widget), "unchecked");
});

test("run in the app: a welcome, a test notice that asks for permission, a preview", async () => {
  const r = await runWidget({ runsInApp: true });
  assert.equal(r.log.alerts.length, 1);
  assert.match(r.log.alerts[0].title, /ready/);
  assert.ok(r.log.notifications.some((n) => /^Alerts on for Chicago, IL$/.test(n.title)));
  assert.equal(r.log.presented, "medium");
});

/* ---------------------------------------------------------------- the loader */
test("loader: downloads once, then checks for a new version only every 6 hours", async () => {
  const a = await runWidget({ family: "small" });
  const dl = a.log.requests.filter((u) => u.startsWith(SITE));
  assert.equal(dl.length, 2, dl.join(", "));
  const b = await runWidget({ family: "small", files: a.files, now: both.now + 30 * MIN });
  assert.equal(b.log.requests.filter((u) => u.startsWith(SITE)).length, 0);
  const c = await runWidget({ family: "small", files: a.files, now: both.now + 7 * 3600e3 });
  assert.equal(c.log.requests.filter((u) => u.startsWith(SITE)).length, 1, "only the manifest: same version");
});

test("loader: a broken download is never used; the site being down keeps the last version", async () => {
  const a = await runWidget({ family: "small", site: { ["widget/" + manifest.file]: { status: 200, text: "<html>404</html>" } } });
  assert.match(texts(a.log.widget).join(" "), /Couldn’t download the widget/);
  const good = await runWidget({ family: "small" });
  const later = await runWidget({ family: "small", files: good.files, now: both.now + 7 * 3600e3, site: { "widget/manifest.json": "network" } });
  assert.ok(texts(later.log.widget).includes("Chicago"));
});

test("loader: a version that throws twice is replaced by the previous one and skipped after", async () => {
  const good = await runWidget({ family: "small" });
  const badCode = "/*WD-WIDGET*/\nreturn { run() { throw new Error('boom'); } };\n/*WD-WIDGET-END*/\n";
  const badMan = { status: 200, text: JSON.stringify({ build: "x", file: "widget.badbad.js" }) };
  const site = { "widget/manifest.json": badMan, "widget/widget.badbad.js": { status: 200, text: badCode } };
  let t = both.now + 7 * 3600e3;
  const r1 = await runWidget({ family: "small", files: good.files, now: t, site });
  assert.match(texts(r1.log.widget).join(" "), /Something went wrong: boom/);
  const r2 = await runWidget({ family: "small", files: good.files, now: t + MIN, site });
  assert.match(texts(r2.log.widget).join(" "), /Something went wrong/);
  const r3 = await runWidget({ family: "small", files: good.files, now: t + 2 * MIN, site });
  assert.ok(texts(r3.log.widget).includes("Chicago"), "back on the working version: " + texts(r3.log.widget).join(" | "));
  const r4 = await runWidget({ family: "small", files: good.files, now: t + 7 * 3600e3, site });
  assert.ok(texts(r4.log.widget).includes("Chicago"), "the bad version is not downloaded again");
});

test("loader: a run iOS stopped twice goes back one version", async () => {
  const good = await runWidget({ family: "small" });
  const st = JSON.parse(good.files.get("/lib/weathadock/loader.json"));
  /* pretend a newer version was installed and then killed twice mid-run */
  const newer = "widget.0newer0.js";
  good.files.set("/lib/weathadock/" + newer, "/*WD-WIDGET*/\nreturn { run() { return new Promise(() => {}); } };\n/*WD-WIDGET-END*/\n");
  good.files.set("/lib/weathadock/loader.json", JSON.stringify({ ...st, previous: st.current, current: newer, running: true, kills: 1 }));
  const r = await runWidget({ family: "small", files: good.files, now: both.now + 20 * MIN });
  assert.ok(texts(r.log.widget).includes("Chicago"), texts(r.log.widget).join(" | "));
  assert.equal(JSON.parse(r.files.get("/lib/weathadock/loader.json")).bad, newer);
});

test("the widget file the site serves matches its manifest", async () => {
  const { createHash } = await import("node:crypto");
  assert.equal(createHash("sha256").update(widgetCode).digest("hex"), manifest.sha);
  assert.ok(widgetCode.startsWith("/*WD-WIDGET*/") && widgetCode.trimEnd().endsWith("/*WD-WIDGET-END*/"));
  /* (TextEncoder is only used behind a typeof check; the core tests run without it) */
  assert.ok(!/\bfetch\(|WebAssembly|setTimeout\(|setInterval\(/.test(widgetCode), "nothing Scriptable lacks");
});

/* ---------------------------------------------------------------- pictures, and does it fit */
test("every widget drawn fits its size", async () => {
  const require = createRequire(import.meta.url);
  const pw = require("playwright");
  const engine = process.env.WD_BROWSER || "chromium";
  const browser = await pw[engine].launch();
  const page = await browser.newPage({ deviceScaleFactor: 2, viewport: { width: 1200, height: 800 } });
  const html = `<body style="margin:0;padding:16px;background:#6b7a90;display:flex;flex-wrap:wrap;gap:16px;align-items:flex-start;font-family:system-ui">` +
    rendered.map((r) => `<figure style="margin:0"><figcaption style="font:11px system-ui;color:#fff;margin-bottom:4px">${r.family} · ${r.label}</figcaption>${r.html}</figure>`).join("") +
    `<style>.t{overflow:hidden;white-space:normal;flex:none;max-width:100%}.t[data-lines="1"]{white-space:nowrap}.s{min-width:0}</style></body>`;
  await page.setContent(html);
  const problems = await page.evaluate(() => {
    const out = [];
    for (const w of document.querySelectorAll(".w")) {
      const fam = w.dataset.family;
      const box = w.getBoundingClientRect();
      for (const t of w.querySelectorAll(".t")) {
        const min = +t.dataset.min;
        if (t.scrollWidth * min > t.clientWidth + 1) out.push(`${fam}: "${t.textContent}" is cut off (${t.scrollWidth}px in ${t.clientWidth}px)`);
        const b = t.getBoundingClientRect();
        if (b.bottom > box.bottom + 1 || b.right > box.right + 1) out.push(`${fam}: "${t.textContent}" falls outside the widget`);
      }
    }
    return out;
  });
  const dir = join(DIST, "shots", engine);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, "widgets.png"), fullPage: true });
  writeFileSync(join(dir, "widgets.html"), html);
  await browser.close();
  assert.deepEqual(problems, []);
});
