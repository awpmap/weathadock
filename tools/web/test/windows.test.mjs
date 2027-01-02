// The Windows and Mac pages (src/renderer) with their own sample weather (mock.js): that they show
// what the core worked out. The words themselves are tested in crates/core.
import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { extname, join } from "node:path";
import { createRequire } from "node:module";

const pw = createRequire(import.meta.url)("playwright");
const PAGES = join(import.meta.dirname, "../../../src/renderer");
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".png": "image/png", ".svg": "image/svg+xml", ".woff2": "font/woff2" };

let browser;
test.before(async () => { browser = await pw.chromium.launch(); });
test.after(async () => { await browser?.close(); });

async function open(url, size) {
  const page = await browser.newPage({ viewport: { width: 1000, height: 800, ...size }, timezoneId: "America/Chicago", locale: "en-US" });
  page.failures = [];
  page.on("pageerror", (e) => page.failures.push(e.message));
  await page.route("http://app.test/**", (route) => {
    const file = join(PAGES, new URL(route.request().url()).pathname);
    return existsSync(file) ? route.fulfill({ contentType: TYPES[extname(file)] || "application/octet-stream", body: readFileSync(file) }) : route.fulfill({ status: 404, body: "" });
  });
  await page.goto("http://app.test/" + url);
  return page;
}
const text = (page, selector) => page.locator(selector).first().innerText();

async function strip(query, words, room = 1040) {
  const page = await open(`pill.html?placement=taskbar&room=${room}&${query}` + (words ? "&strip=" + encodeURIComponent(JSON.stringify(words)) : ""), { width: 1100, height: 48 });
  await page.locator(".p-temp").waitFor();
  return page;
}
async function done(page) { assert.deepEqual(page.failures, []); await page.close(); }

test("the strip keeps the minutes of a rain time", async () => {
  const page = await strip("scenario=rain-soon", { hint: { kind: "rain", text: "Rain at 6:45 PM" } });
  assert.equal(await text(page, ".p-hint"), "Rain at 6:45 PM");
  await done(page);
});

test("the strip says when alerts were not checked, and a click leads to them", async () => {
  const page = await strip("scenario=clear-day&nws=0");
  assert.equal(await text(page, ".p-hint"), "Alerts not checked");
  await page.locator(".p-hint").click();
  assert.equal(await page.evaluate(() => window.__lastOpenDetail), "alerts");
  await page.locator(".pill > .d-tx").click();
  assert.equal(await page.evaluate(() => window.__lastOpenDetail), "overview", "anything else opens the quick look");
  await done(page);
});

test("the quick look holds the alert, the week and the way to the full window, and reports its height", async () => {
  const page = await open("quick.html?scenario=severe-alert", { width: 360, height: 700 });
  await page.locator(".wv-day, [data-open=daily]").first().waitFor();
  const opened = () => page.evaluate(() => window.__lastOpenDetail);
  await page.locator("[data-open=alerts]").first().click();
  assert.equal(await opened(), "alerts");
  await page.locator("#open").click();
  assert.equal(await opened(), "daily");
  assert.match(await text(page, "#open"), /14-day forecast/);
  await page.evaluate(() => { document.activeElement.blur(); });
  await page.keyboard.press("Enter");
  assert.equal(await opened(), "overview");
  const [asked, shown] = await page.evaluate(async () => {
    let last; window.sky.setContentSize = (w, h) => { last = [w, h]; };
    window.sky.windowControl = (a) => { window.__closed = a; };
    document.getElementById("gaps").hidden = false; document.getElementById("gaps").textContent = "A source is missing.";
    await new Promise((r) => setTimeout(r, 200));
    const b = document.getElementById("quick").getBoundingClientRect();
    return [last, [Math.ceil(b.width), Math.ceil(b.height)]];
  });
  assert.deepEqual(asked, shown);
  await page.keyboard.press("Escape");
  assert.equal(await page.evaluate(() => window.__closed), "close");
  await done(page);
});

test("the quick look without weather leads to the full window", async () => {
  const page = await open("quick.html?scenario=error", { width: 360, height: 400 });
  await page.locator("#open").click();
  assert.equal(await page.evaluate(() => window.__lastOpenDetail), "overview");
  assert.match(await text(page, "#open"), /Open WeathaDock/);
  await done(page);
});

test("an alert gives way to rain about to start, and keeps its badge", async () => {
  const alert = { lead: "Wind Advisory", sub: "Until 9 PM", severity: "Moderate", more: 0, badge: true };
  const page = await strip("scenario=rain-soon", { alert });
  assert.equal(await page.locator(".p-alert").innerText(), "");
  assert.equal(await text(page, ".p-hint"), "Rain in 25 min");
  await done(page);
});

test("the strip fits any room, and an alert and the temperature stay to the last", async () => {
  for (const room of [1040, 800, 640, 500, 400, 300, 220, 150]) {
    const page = await strip("scenario=snow-night", null, room);
    const [width, alert, temp, hours] = await page.evaluate(() => [
      document.getElementById("root").getBoundingClientRect().width,
      document.querySelector(".p-alert").offsetWidth, document.querySelector(".p-temp").offsetWidth,
      [...document.querySelectorAll(".d-h")].filter((h) => h.offsetWidth).map((h) => h.innerText.split("\n")[1]),
    ]);
    assert.ok(width <= room + 1, `${width} px in ${room}`);
    assert.ok(alert > 0 && temp > 0, `in ${room} px`);
    if (hours.length === 4) assert.deepEqual(hours, ["10 PM", "12 AM", "2 AM", "4 AM"], "with few hours, every second one");
    await done(page);
  }
});

test("the window says what is missing and where the forecast really comes from", async () => {
  const page = await open("detail.html?scenario=clear-day&nws=0");
  await page.locator("#notice:not([hidden])").waitFor();
  assert.match(await text(page, "#notice"), /National Weather Service did not respond.*alerts couldn’t be checked/);
  await page.goto("http://app.test/detail.html?scenario=clear-day&nws=0&section=daily");
  await page.locator("#sec-daily .page-sub").first().waitFor();
  assert.match(await text(page, "#sec-daily .page-sub"), /^Open-Meteo forecast/);
  await done(page);
});

test("snow is given by its depth", async () => {
  const page = await open("detail.html?scenario=snow-night&section=hourly");
  await page.locator(".hr-row").first().waitFor();
  assert.match(await page.locator(".hr-row").nth(1).innerText(), /1\.0″/);
  await done(page);
});

test("the widget's picture for tonight is a night one", async () => {
  const page = await open("widget.html?scenario=clear-day&at=21");
  await page.locator(".wv-d").first().waitFor();
  const has = (i, paint) => page.locator(".wv-d").nth(i).locator(`[fill="url(#sk-${paint})"]`).count();
  assert.ok(await has(0, "moon") > 0 && await has(0, "sun") === 0, "tonight");
  assert.ok(await has(1, "sun") > 0, "tomorrow");
  await done(page);
});

test("days 8 to 14 stand apart as a rough guide, and the week comes first on the overview", async () => {
  const page = await open("detail.html?scenario=rain-soon&section=daily");
  await page.locator(".dy.is-far").waitFor();
  assert.equal(await page.locator(".dy:not(.is-far) .dy-item").count(), 7);
  assert.equal(await page.locator(".dy.is-far .dy-item").count(), 7);
  assert.match(await text(page, ".dy-far"), /rough guide/);
  await page.goto("http://app.test/detail.html?scenario=rain-soon");
  await page.locator("#sec-overview .card").first().waitFor();
  assert.match(await text(page, "#sec-overview .card"), /^This week\s+14-day forecast/);
  await done(page);
});

test("days 8 to 14 give a range where the ensemble is known, and a day says how much will fall", async () => {
  const page = await open("detail.html?scenario=snow-night&section=daily");
  await page.locator(".dy.is-far").waitFor();
  assert.match(await text(page, ".dy.is-far .dy-hi"), /^-?\d+–-?\d+°$/);
  assert.equal(await text(page, ".dy .dy-c small"), "Snow 3–6 in");
  await page.goto("http://app.test/detail.html?scenario=snow-night&section=daily&spread=0");
  await page.locator(".dy.is-far").waitFor();
  assert.match(await text(page, ".dy.is-far .dy-hi"), /^-?\d+°$/);
  await done(page);
});

test("an alert reads under headings, and the radar is one click away", async () => {
  const page = await open("detail.html?scenario=severe-alert&section=alerts");
  await page.locator(".al-body h3").first().waitFor();
  assert.deepEqual(await page.locator(".al").first().locator(".al-body h3").allInnerTexts(), ["Hazard", "Source", "Impact"]);
  await page.locator("#sec-alerts [data-radar]").click();
  await page.goto("http://app.test/quick.html?scenario=rain-soon");
  await page.locator("#radar").click();
  assert.equal(await page.evaluate(() => window.__radar), 1);
  await done(page);
});

test("the notification choices", async () => {
  const page = await open("detail.html?scenario=clear-day&section=settings");
  const saved = () => page.evaluate(() => window.sky.getSettings());
  await page.locator('[data-seg=alertLevel] [data-val=warnings]').click();
  await page.locator("[data-set=rainNotices]").click();
  assert.ok(await page.locator("#quiet-from").isHidden());
  await page.locator("#quiet-on").click();
  await page.locator("#quiet-from").selectOption("23");
  const s = await saved();
  assert.deepEqual([s.alertLevel, s.rainNotices, s.quietHours], ["warnings", true, { on: true, from: 23, to: 7 }]);
  await page.locator("[data-set=alertNotifications]").click();
  assert.ok(await page.locator("#alert-level").isHidden() && await page.locator("#quiet-row").isVisible());
  await page.locator("[data-set=rainNotices]").click();
  assert.ok(await page.locator("#quiet-row").isHidden());
  await done(page);
});

test("looking for an update downloads nothing until Update now is clicked", async () => {
  const page = await open("detail.html?scenario=clear-day&section=settings&update=found");
  const state = () => page.evaluate(() => window.__installUpdate === true);
  assert.ok(await page.locator("#upd-install").isHidden());
  await page.locator("#upd-check").click();
  await page.locator("#upd-install:not([hidden])").waitFor();
  assert.match(await text(page, "#upd-install"), /Update now/);
  assert.ok(await page.locator("#upd-check").isHidden() && await page.locator("#tb-update").isVisible());
  assert.equal(await state(), false, "finding one does not install it");
  await page.locator("#upd-install").click();
  assert.equal(await state(), true);
  await done(page);
});

test("a vague alert is called by what it is about", async () => {
  const page = await open("quick.html?scenario=clear-day&statement=1", { width: 360, height: 700 });
  await page.locator(".wv-alert-ev").waitFor();
  assert.equal(await text(page, ".wv-alert-ev"), "Patchy dense fog");
  await page.goto("http://app.test/detail.html?scenario=clear-day&statement=1&section=alerts");
  await page.locator(".al-ev").first().waitFor();
  assert.equal(await text(page, ".al-ev"), "Patchy dense fog");
  assert.match(await text(page, ".al-when"), /^Special Weather Statement · /);
  await done(page);
});

test("a range below zero can be read", async () => {
  const page = await open("detail.html?scenario=clear-day");
  assert.deepEqual(await page.evaluate(() => [[-22, -9], [-3, 4], [5, 12], [7, 7]].map((r) => window.SkyUI.span(r[0], r))), ["\u221222 to \u22129°", "\u22123 to 4°", "5–12°", "7°"]);
  await done(page);
});
