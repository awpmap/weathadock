// net.js does what src-tauri/src/net.rs does, request for request.
import { test } from "node:test";
import assert from "node:assert/strict";
import { fixture, world, fakeClock, memoryStore, webContext } from "./helpers.mjs";

const cases = fixture("cases.json");
const both = cases.find((c) => c.name === "both");
const loc = { zip: "60601", city: "Chicago", state: "IL", lat: 41.8858, lon: -87.6181 };
const report = fixture("station-report-kmdw.json");
const reportAt = Date.parse(report.properties.timestamp);

function setup(c, opts, now) {
  const WD = webContext(false);
  const w = world(c, opts);
  const clock = fakeClock(now ?? c.now);
  const store = memoryStore();
  const io = { now: clock.now, sleep: clock.sleep, load: store.load, save: store.save, get: w.get };
  return { WD, w, clock, store, net: WD.Net(io) };
}
const plain = (x) => JSON.parse(JSON.stringify(x));
async function settle(p, clock) {
  let done = false, val, err;
  p.then((v) => { done = true; val = v; }, (e) => { done = true; err = e; });
  for (let i = 0; i < 200 && !done; i++) await clock.advance(500);
  assert.ok(done, "finished");
  if (err) throw err;
  return val && typeof val === 'object' ? plain(val) : val;
}

test("a full refresh: the same state as the core builds from the same answers", async () => {
  const { WD, net, clock, w } = setup(both, {}, both.now);
  const st = await settle(net.fetchWeather(loc, null), clock);
  assert.equal(st.status, "ok");
  assert.ok(st.sources.nws && st.sources.openMeteo && st.sources.alerts);
  assert.ok(st.current.station && st.current.station.id, "measured at a station");
  assert.ok(w.log.some((u) => u.includes("/observations/latest")));
  const direct = WD.core.call("build_state", { loc, nws: { ...both.nws, elevation: 181.1 }, om: both.om, reading: null, now: clock.now(), previous: null });
  assert.ok(st.hourly.length >= 24, "hours");
  assert.equal(st.hourly.length, direct.hourly.length);
  assert.ok(st.alerts.length > 0, "alerts");
  assert.deepEqual(st.alerts.map((a) => a.id), plain(direct.alerts.map((a) => a.id)));
});

test("the grid lookup and station list are asked once, then remembered", async () => {
  const { net, clock, w } = setup(both, {}, both.now);
  await settle(net.fetchWeather(loc, null), clock);
  const n1 = w.log.filter((u) => u.includes("/points/")).length;
  await settle(net.fetchWeather(loc, null), clock);
  assert.equal(n1, 1);
  assert.equal(w.log.filter((u) => u.includes("/points/")).length, 1);
  assert.equal(w.log.filter((u) => u.endsWith("/stations")).length, 1);
});

test("one retry after 800 ms on a server error, none on 404", async () => {
  let n = 0;
  const { net, clock, w } = setup(both, { fail: { "/forecast/hourly": () => (n++ === 0 ? 503 : null) } });
  const st = await settle(net.fetchWeather(loc, null), clock);
  assert.equal(w.log.filter((u) => u.endsWith("/forecast/hourly")).length, 2);
  assert.ok(st.hourly.length > 0);
  const t = setup(both, { fail: { "/forecast/hourly": 404 } });
  await settle(t.net.fetchWeather(loc, null), t.clock);
  assert.equal(t.w.log.filter((u) => u.endsWith("/forecast/hourly")).length, 1);
  // a 404 there drops the remembered grid: asked again next time
  await settle(t.net.fetchWeather(loc, null), t.clock);
  assert.equal(t.w.log.filter((u) => u.includes("/points/")).length, 2);
});

test("the spread of days 8 to 14 is asked for a few times a day, and is never missed", async () => {
  const { net, clock, w } = setup(both);
  const asked = () => w.log.filter((u) => u.includes("ensemble-api")).length;
  const a = await settle(net.fetchWeather(loc, null), clock);
  assert.ok(a.outlook.length > 0 && a.outlook.every((d) => d.highRange[0] < d.high && d.high < d.highRange[1]), JSON.stringify(a.outlook[0]));
  assert.equal(a.radar, "https://radar.weather.gov/station/KLOT/standard");
  const b = await settle(net.fetchWeather(loc, a), clock);
  assert.equal(asked(), 1);
  assert.deepEqual(b.outlook, a.outlook);
  const down = setup(both, { fail: { "ensemble-api": "network" } });
  const c = await settle(down.net.fetchWeather(loc, null), down.clock);
  assert.ok(c.outlook.length > 0 && c.outlook.every((d) => !d.highRange) && c.sources.openMeteo);
});

test("alerts that couldn't be fetched are never 'no alerts'", async () => {
  const { net, clock } = setup(both, { fail: { "/alerts/active": 500 } });
  const st = await settle(net.fetchWeather(loc, null), clock);
  assert.equal(st.sources.alerts, false);
  assert.equal(st.alertsAt, null);
  assert.equal(await settle(net.fetchAlerts(loc), clock), null);
});

test("one source down: the other one still gives a forecast", async () => {
  const a = setup(both, { fail: { "api.open-meteo.com": "network" } });
  const s1 = await settle(a.net.fetchWeather(loc, null), a.clock);
  assert.equal(s1.sources.openMeteo, false);
  assert.equal(s1.sources.nws, true);
  const b = setup(both, { fail: { "api.weather.gov": 500 } });
  const s2 = await settle(b.net.fetchWeather(loc, null), b.clock);
  assert.equal(s2.sources.nws, false);
  assert.equal(s2.sources.openMeteo, true);
  const c = setup(both, { fail: { "api.weather.gov": "network", "open-meteo": "network" } });
  await assert.rejects(settle(c.net.fetchWeather(loc, null), c.clock), /Couldn’t reach the National Weather Service or Open-Meteo/);
});

test("a silent station never holds the forecast back more than 8 seconds", async () => {
  const { net, clock } = setup(both, { fail: { "/observations/latest": () => { throw new Error("never"); } } });
  const t0 = clock.now();
  const st = await settle(net.fetchWeather(loc, null), clock);
  assert.ok(clock.now() - t0 <= 9000);
  assert.equal(st.current.station, null);
});

test("a late report gives way to a newer one from the next station, and stands when there is none", async () => {
  /* between the two airports, nearer to Midway */
  const between = { ...loc, lat: 41.86, lon: -87.81 };
  const taken = (ages) => (url, report) => {
    const id = url.split("/").at(-3);
    return ages[id] == null ? 500 : { ...report, properties: { ...report.properties, timestamp: new Date(both.now - ages[id] * 60e3).toISOString() } };
  };
  const from = async (ages) => {
    const { net, clock } = setup(both, { report: taken(ages) });
    const c = (await settle(net.fetchWeather(between, null), clock)).current;
    return c.station && c.station.id;
  };
  assert.equal(await from({ KMDW: 20, KORD: 5 }), "KMDW", "the nearest while it is recent");
  assert.equal(await from({ KMDW: 82, KORD: 12 }), "KORD", "the next one when it is late");
  assert.equal(await from({ KMDW: 82, KORD: 88 }), "KMDW", "the newest when all are late");
  assert.equal(await from({ KMDW: 82 }), "KMDW", "a late one is better than none");
  assert.equal(await from({ KMDW: 95 }), null, "too old to stand for now");
});

test("a station that stopped reporting for good is dropped", async () => {
  const { WD, net, clock, store } = setup(both, { fail: { "/observations/latest": 404 } });
  const all = WD.core.call("nearby_stations", { list: fixture("stations-chicago.json"), lat: loc.lat, lon: loc.lon }).length;
  await settle(net.fetchWeather(loc, null), clock);
  const left = store.load("net").stations["60601"].list.length;
  assert.ok(left < all && left >= all - 3, `${left} of ${all}`);
});

test("ZIP lookup: the Windows app's words", async () => {
  const { net, clock } = setup(both, {});
  assert.deepEqual(await settle(net.lookupZip("123"), clock), { ok: false, error: "Enter a 5-digit US ZIP code." });
  assert.deepEqual(await settle(net.lookupZip("abcde"), clock), { ok: false, error: "Enter a 5-digit US ZIP code." });
  const ok = await settle(net.lookupZip(" 62701 "), clock);
  assert.deepEqual(ok, { zip: "62701", city: "Springfield", state: "IL", lat: 39.8017, lon: -89.6437, ok: true });
  assert.deepEqual(await settle(net.lookupZip("99999"), clock), { ok: false, error: "No US location found for 99999." });
  const off = setup(both, { fail: { "zippopotam": "network", "geocoding": "network" } });
  assert.deepEqual(await settle(off.net.lookupZip("62701"), off.clock), { ok: false, error: "Couldn’t reach the ZIP code lookup service. Check your connection and try again." });
});

test("a day-old grid lookup is asked again", async () => {
  const { net, clock, w } = setup(both, {});
  await settle(net.fetchWeather(loc, null), clock);
  clock.set(clock.now() + 25 * 3600e3);
  await settle(net.fetchWeather(loc, null), clock);
  assert.equal(w.log.filter((u) => u.includes("/points/")).length, 2);
});
