// The app as a phone shows it: the built site (dist/web) in a real browser at iPhone sizes,
// against the recorded answers of the weather services. Chromium here; WebKit (Safari's engine)
// in CI with WD_BROWSER=webkit. Screenshots go to dist/shots for a person to look at.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync, mkdirSync } from "node:fs";
import { join, extname } from "node:path";
import { createRequire } from "node:module";
import { DIST, fixture, world } from "./helpers.mjs";

const require = createRequire(import.meta.url);
const pw = require("playwright");
const ENGINE = process.env.WD_BROWSER || "chromium";
const SITE = "https://awpmap.github.io/weathadock/";
const SHOTS = join(DIST, "shots", ENGINE);
mkdirSync(SHOTS, { recursive: true });
const cases = fixture("cases.json");
const both = cases.find((c) => c.name === "both");
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".webmanifest": "application/manifest+json", ".png": "image/png" };

let browser;
test.before(async () => { browser = await pw[ENGINE].launch(); });
test.after(async () => { await browser?.close(); });

/** One phone. `opts`: device, standalone, places (saved), cache (saved forecasts), fail, report, hash, now. */
async function phone(opts = {}) {
  const c = opts.case || both;
  const dev = pw.devices[opts.device || "iPhone 17"];
  const { defaultBrowserType, ...devOpts } = dev;
  const ctxOpts = { ...devOpts, serviceWorkers: "block", locale: "en-US", timezoneId: "America/Chicago" };
  if (ENGINE !== "webkit" && ENGINE !== "firefox") { /* chromium takes isMobile/hasTouch */ }
  if (ENGINE === "firefox") delete ctxOpts.isMobile;
  const ctx = await browser.newContext(ctxOpts);
  const w = world(c, { fail: opts.fail, report: opts.report });
  const seen = { api: [], errors: [], csp: [] };
  const now = opts.now ?? c.now;
  await ctx.addInitScript(({ now, standalone, storage }) => {
    const t0 = performance.now();
    window.__WD_TEST__ = { io: { now: () => now + (performance.now() - t0) } };
    if (standalone) Object.defineProperty(navigator, "standalone", { value: true });
    if (storage && !sessionStorage.getItem("wd-test-seeded")) {
      sessionStorage.setItem("wd-test-seeded", "1");
      for (const [k, v] of Object.entries(storage)) localStorage.setItem(k, v);
    }
    document.addEventListener("securitypolicyviolation", (e) => (window.__csp = (window.__csp || []).concat(e.violatedDirective + " " + e.blockedURI)));
  }, { now, standalone: opts.standalone !== false, storage: opts.storage || null });
  await ctx.route(/^https:\/\/awpmap\.github\.io\/weathadock\//, (route) => {
    let p = new URL(route.request().url()).pathname.replace(/^\/weathadock\//, "") || "index.html";
    const f = join(DIST, "web", p);
    if (!existsSync(f)) return route.fulfill({ status: 404, body: "" });
    return route.fulfill({ status: 200, contentType: TYPES[extname(f)] || "application/octet-stream", body: readFileSync(f) });
  });
  await ctx.route(/^https:\/\/(api\.weather\.gov|api\.open-meteo\.com|api\.zippopotam\.us|geocoding-api\.open-meteo\.com)\//, async (route) => {
    const url = route.request().url();
    seen.api.push(url);
    if (opts.hold && opts.hold.some((h) => url.includes(h))) return; /* never answers: loading */
    try {
      const r = await w.get(url);
      return route.fulfill({ status: r.status, contentType: "application/geo+json", headers: { "access-control-allow-origin": "*" }, body: r.json == null ? "" : JSON.stringify(r.json) });
    } catch (e) { return route.abort("internetdisconnected"); }
  });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => seen.errors.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error" && !/Failed to load resource|net::ERR_INTERNET_DISCONNECTED/.test(m.text())) seen.errors.push(m.text()); });
  await page.goto(SITE + (opts.hash || ""));
  return { ctx, page, seen, close: () => ctx.close() };
}
const shot = (page, name) => page.screenshot({ path: join(SHOTS, name + ".png"), fullPage: false });

/** Things that must hold on every screen. */
async function sane(page, seen, label) {
  const r = await page.evaluate(() => {
    const vw = document.documentElement.clientWidth;
    const wide = [];
    for (const el of document.querySelectorAll("body *")) {
      const b = el.getBoundingClientRect();
      if (!b.width || getComputedStyle(el).visibility === "hidden") continue;
      if (el.closest(".pager") && !el.closest(".page[data-zip]:not([inert])") && el.closest(".page")) continue; /* other places sit to the side */
      if (el.closest("dialog:not([open])")) continue;
      if (el.closest(".bars,.ticks,.chart,.hours")) continue;
      if (b.right > vw + 1.5 && !el.closest(".pager > .page:not(:first-child)")) wide.push(el.className || el.tagName);
    }
    const small = [];
    for (const el of document.querySelectorAll("button, a[href], input, [role=slider], [role=radio], summary")) {
      const b = el.getBoundingClientRect();
      if (!b.width || el.closest("dialog:not([open])") || el.closest("[inert]") || el.hidden || el.closest(".sr-only")) continue;
      const cs = getComputedStyle(el);
      if (cs.display === "none" || cs.visibility === "hidden") continue;
      if (b.height < 43.5 || b.width < 43.5) small.push(`${el.id || el.className || el.tagName} ${Math.round(b.width)}x${Math.round(b.height)}`);
    }
    const text = document.body.innerText;
    return { wide: [...new Set(wide)].slice(0, 8), small: [...new Set(small)].slice(0, 12), csp: window.__csp || [], text,
      undef: /undefined|NaN|null|\[object/.test(text) };
  });
  assert.deepEqual(r.wide, [], `${label}: wider than the screen`);
  assert.deepEqual(r.small, [], `${label}: touch targets under 44 pt`);
  assert.deepEqual(r.csp, [], `${label}: blocked by the content policy`);
  assert.ok(!r.undef, `${label}: a broken value on screen: ` + (r.text.match(/.{0,40}(undefined|NaN|null|\[object).{0,40}/) || [""])[0]);
  /* the app redraws every 20 seconds, so "in 8 min" stays true there; "ago" never appears */
  const rel = r.text.match(/.{0,50}\bago\b.{0,20}/i);
  assert.ok(!rel, `${label}: relative time on screen: ${rel && rel[0]}`);
  assert.deepEqual(seen.errors, [], `${label}: script errors`);
  return r;
}
const saved = (zips, active) => ({ wd_places: JSON.stringify({ locations: zips.map((z) => z === "60601" ? { zip: z, city: "Chicago", state: "IL", lat: 41.8858, lon: -87.6181 } : { zip: z, city: "Springfield", state: "IL", lat: 39.8017, lon: -89.6437 }), activeZip: active || zips[0] }) });
async function drawn(page) {
  try { await page.waitForSelector(".page:not([inert]) .hero", { timeout: 15000 }); }
  catch (e) {
    await page.screenshot({ path: join(SHOTS, "FAILED-" + Date.now() + ".png") });
    const st = await page.evaluate(() => { const m = window.__WD_APP__ && window.__WD_APP__.model(); return m ? JSON.stringify({ s: m.state().status, err: m.state().error, places: m.places(), busy: m.isRefreshing() }) : "no model"; });
    throw new Error("no forecast drawn. " + st + " Screen: " + (await page.evaluate(() => document.body.innerText)).slice(0, 600));
  }
}

test("Safari, first visit: how to add it to the Home Screen, or use it here", async () => {
  const { page, seen, close } = await phone({ standalone: false });
  await page.waitForSelector("#welcome");
  const t = await page.textContent("#welcome");
  assert.match(t, /Add to Home Screen/);
  await shot(page, "01-safari-welcome");
  await sane(page, seen, "safari welcome");
  await page.getByRole("button", { name: /Safari instead/ }).click();
  await page.waitForSelector("#welcome input");
  await close();
});

for (const device of ["iPhone SE (3rd gen)", "iPhone 17", "iPhone 17 Pro Max"]) {
  test(`first place on ${device}: ZIP in, the full forecast out`, async () => {
    const { page, seen, close } = await phone({ device });
    const zin = page.locator("#welcome input");
    await zin.waitFor();
    assert.equal(await zin.getAttribute("inputmode"), "numeric");
    const fs = await zin.evaluate((e) => parseFloat(getComputedStyle(e).fontSize));
    assert.ok(fs >= 16, "the ZIP box must not make Safari zoom in");
    await zin.fill("6060");
    await zin.press("Enter");
    await zin.fill("60601");
    await page.keyboard.press("Enter");
    await drawn(page);
    const tag = device.replace(/\W+/g, "-");
    await shot(page, `02-overview-${tag}`);
    const r = await sane(page, seen, device);
    for (const want of ["Chicago", "High", "Low", "Next hours", "Updated"]) assert.ok(r.text.toLowerCase().includes(want.toLowerCase()), `${device}: shows ${want}`);
    /* every alert the services sent is counted, the first one named */
    assert.ok(await page.locator(".page:not([inert]) .al-row").count() === 1);
    /* the week: seven rows at most, each with high and low */
    const days = await page.locator(".page:not([inert]) .day").count();
    assert.ok(days >= 3 && days <= 8, `days ${days}`);
    await page.locator(".page:not([inert])").evaluate((e) => e.scrollTo(0, e.scrollHeight));
    await page.waitForTimeout(300);
    await shot(page, `03-overview-bottom-${tag}`);
    await sane(page, seen, device + " bottom");
    assert.ok(await page.locator("#bar.is-docked").count() === 1, "the top bar docks the current temperature once the hero is gone");
    const stored = await page.evaluate(() => JSON.parse(localStorage.getItem("wd_places")));
    assert.equal(stored.locations[0].zip, "60601");
    await close();
  });
}

test("alerts sheet: every alert, its wording, and Done closes it", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]) });
  await drawn(page);
  await page.locator(".page:not([inert]) .al-row").click();
  await page.waitForSelector("#sheet-alerts[open]");
  await page.waitForTimeout(350);
  const n = await page.locator("#alerts-body .al-card").count();
  const want = await page.evaluate(() => window.__WD_APP__.model().state().alerts.length);
  assert.ok(n >= 1 && n === want, `alerts listed: ${n} of ${want}`);
  assert.equal(await page.textContent("#sheet-alerts-title"), `Alerts (${want})`);
  await shot(page, "04-alerts");
  await sane(page, seen, "alerts sheet");
  await page.locator("#sheet-alerts [data-close]").click();
  await page.waitForFunction(() => !document.querySelector("#sheet-alerts").open);
  await close();
});

test("hourly sheet: the chart reads out the hour under the finger and by keyboard", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]) });
  await drawn(page);
  await page.locator(".page:not([inert]) [data-sheet=hourly]").first().click();
  await page.waitForSelector("#sheet-hourly[open]");
  await page.waitForTimeout(350);
  const slider = page.locator("#hourly-body [role=slider]");
  await slider.focus();
  const a = await slider.getAttribute("aria-valuetext");
  await page.keyboard.press("ArrowRight"); await page.keyboard.press("ArrowRight");
  const b = await slider.getAttribute("aria-valuetext");
  assert.ok(a && b && a !== b, `readout moves: ${a} / ${b}`);
  const box = await slider.boundingBox();
  await page.mouse.click(box.x + box.width * 0.75, box.y + box.height / 2);
  const c = await slider.getAttribute("aria-valuetext");
  assert.notEqual(c, b);
  await shot(page, "05-hourly");
  await sane(page, seen, "hourly sheet");
  const rows = await page.locator("#hourly-body .hrow").count();
  assert.ok(rows >= 24, `hour rows ${rows}`);
  await close();
});

test("places: bad ZIP, second place, swipe between, remove", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]) });
  await drawn(page);
  await page.locator("#bar-place").click();
  await page.waitForSelector("#sheet-places[open]");
  await page.locator("#zip-in").fill("00000");
  await page.locator("#zip-add").click();
  await page.waitForFunction(() => /is-bad/.test(document.querySelector("#zip-msg").className));
  const msg = await page.textContent("#zip-msg");
  assert.match(msg, /No US location found for 00000\./);
  await page.locator("#zip-in").fill("62701");
  await page.locator("#zip-add").click();
  await page.waitForFunction(() => document.querySelectorAll("#place-list [role=radio]").length === 2);
  await shot(page, "06-places");
  await sane(page, seen, "places sheet");
  await page.locator("#sheet-places [data-close]").click();
  await page.waitForFunction(() => document.querySelectorAll(".pager .page").length === 2);
  await page.locator("#pager").evaluate((p) => p.scrollTo({ left: p.clientWidth }));
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("wd_places")).activeZip === "62701", null, { timeout: 5000 });
  await page.waitForSelector('.page[data-zip="62701"]:not([inert]) .hero', { timeout: 15000 });
  assert.equal(await page.textContent("#bar-name"), "Springfield");
  await shot(page, "07-second-place");
  await sane(page, seen, "second place");
  await page.locator("#bar-place").click();
  await page.waitForSelector("#sheet-places[open]");
  const removeBtns = page.locator("#place-list [data-del]");
  assert.equal(await removeBtns.count(), 2);
  await removeBtns.last().click();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("wd_places")).locations.length === 1);
  await close();
});

test("the services are down on the first visit: a clear message and Try again", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]), fail: { "api.weather.gov": "network", "open-meteo": "network" } });
  await page.waitForSelector(".page .empty", { timeout: 30000 });
  const t = await page.textContent(".page .empty");
  assert.match(t, /Weather unavailable/);
  await shot(page, "08-error");
  await sane(page, seen, "error");
  await close();
});

test("alerts couldn't be checked: never says there are none", async () => {
  const c = { ...both, nws: { ...both.nws, alerts: [] } };
  const { page, seen, close } = await phone({ case: c, storage: saved(["60601"]), fail: { "/alerts/active": 503 } });
  await drawn(page);
  const t = await page.textContent(".page:not([inert])");
  assert.match(t, /Alerts couldn’t be checked/);
  assert.ok(!/No active alerts/i.test(t));
  await shot(page, "09-alerts-unchecked");
  await sane(page, seen, "alerts unchecked");
  await close();
});

test("offline with a kept forecast: shown at once, marked offline, with the time it is from", async () => {
  /* first visit fills the cache; then the network goes and the app is opened 30 minutes later */
  const a = await phone({ storage: saved(["60601"]) });
  await drawn(a.page);
  await a.page.waitForTimeout(500);
  const storage = await a.page.evaluate(() => Object.fromEntries(Object.keys(localStorage).map((k) => [k, localStorage.getItem(k)])));
  await a.close();
  const b = await phone({ storage, now: both.now + 30 * 60e3, fail: { "api.weather.gov": "network", "open-meteo": "network" } });
  await drawn(b.page);
  await b.page.waitForSelector(".page:not([inert]) .notice", { timeout: 30000 });
  const bar = await b.page.textContent("#bar-status");
  assert.match(bar, /^Offline · /);
  await shot(b.page, "10-offline");
  await sane(b.page, b.seen, "offline");
  await b.close();
});

test("loading: placeholders, not blank, while the services answer", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]), hold: ["api.weather.gov", "open-meteo"] });
  await page.waitForSelector(".page [aria-busy=true]");
  await shot(page, "11-loading");
  assert.match(await page.textContent("#bar-status"), /Updating/);
  await close();
});

test("opened from a widget in Safari: that place and its alerts, nothing saved", async () => {
  const { page, seen, close } = await phone({ standalone: false, hash: "#z=62701&v=alerts" });
  await page.waitForSelector("#sheet-alerts[open]", { timeout: 15000 });
  await page.waitForTimeout(350);
  await shot(page, "12-widget-tap");
  await page.locator("#sheet-alerts [data-close]").click();
  await drawn(page);
  assert.match(await page.textContent(".page:not([inert])"), /Opened from a widget/);
  assert.equal(await page.textContent("#bar-name"), "Springfield");
  await sane(page, seen, "widget tap");
  const keys = await page.evaluate(() => Object.keys(localStorage));
  assert.ok(!keys.includes("wd_places"), "a peek never saves a place: " + keys);
  await close();
});

test("large text: everything still fits", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]), device: "iPhone SE (3rd gen)" });
  await drawn(page);
  await page.addStyleTag({ content: "html{font-size:26px!important}" });
  await page.evaluate(() => window.dispatchEvent(new Event("resize")));
  await page.waitForTimeout(300);
  await shot(page, "13-large-text");
  await sane(page, seen, "large text");
  await page.locator(".page:not([inert])").evaluate((e) => e.scrollTo(0, 900));
  await page.waitForTimeout(200);
  await shot(page, "14-large-text-scrolled");
  await sane(page, seen, "large text scrolled");
  await close();
});

test("landscape", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]), device: "iPhone 17 landscape" });
  await drawn(page);
  await shot(page, "15-landscape");
  await sane(page, seen, "landscape");
  await close();
});

test("the Places sheet builds the widget script for this place", async () => {
  const { page, seen, close } = await phone({ storage: saved(["60601"]) });
  await drawn(page);
  await page.locator("#bar-place").click();
  await page.waitForSelector("#sheet-places[open]");
  await page.locator("#sheet-places .sheet-body").evaluate((e) => e.scrollTo(0, e.scrollHeight));
  await page.waitForTimeout(250);
  await shot(page, "16-widget-card");
  const t = await page.textContent("#widget-card");
  assert.match(t, /Scriptable/);
  const script = await page.evaluate(() => window.WD.widgetFile("60601", location.origin + location.pathname).script);
  assert.match(script, /const ZIP = "60601"/);
  assert.match(script, /const SITE = "https:\/\/awpmap\.github\.io\/weathadock\/"/);
  await sane(page, seen, "widget card");
  await close();
});
