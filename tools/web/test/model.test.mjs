// model.js keeps to main.rs: what is shown, when it refreshes, how failures read, what is saved.
import { test } from "node:test";
import assert from "node:assert/strict";
import { fixture, world, fakeClock, memoryStore, webContext } from "./helpers.mjs";

const both = fixture("cases.json").find((c) => c.name === "both");
const MIN = 60e3;
const plain = (x) => JSON.parse(JSON.stringify(x));

function setup(opts = {}) {
  const WD = webContext(true);
  const fail = {};
  const w = world(both, { fail });
  const clock = opts.clock || fakeClock(both.now);
  const store = opts.store || memoryStore();
  const io = { now: clock.now, sleep: clock.sleep, load: store.load, save: store.save, get: w.get };
  const m = WD.Model({ store, io, transient: opts.transient || null });
  const states = [];
  m.on("state", (s) => states.push(plain(s)));
  return { WD, m, w, clock, store, fail, states };
}
async function flush(clock, ms = 0) { await clock.advance(ms); for (let i = 0; i < 50; i++) await Promise.resolve(); }
async function settle(p, clock) {
  let done = false, val, err;
  Promise.resolve(p).then((v) => { done = true; val = v; }, (e) => { done = true; err = e; });
  for (let i = 0; i < 400 && !done; i++) await flush(clock, 500);
  assert.ok(done, "finished");
  if (err) throw err;
  return val;
}
const count = (w, part) => w.log.filter((u) => u.includes(part)).length;

test("first place: looked up, saved, fetched, shown", async () => {
  const t = setup();
  assert.equal(t.m.state().status, "loading");
  const p = t.m.addLocation("60601");
  await flush(t.clock, 1000);
  const r = plain(await p);
  assert.equal(r.ok, true);
  await flush(t.clock, 1000);
  const s = plain(t.m.state());
  assert.equal(s.status, "ok");
  assert.equal(s.location.city, "Chicago");
  assert.equal(t.store.load("places").activeZip, "60601");
  assert.ok(t.store.load("cache")["60601"].updatedAt);
  assert.equal(plain(await t.m.addLocation("60601")).error, "Chicago, IL is already in your list.");
});

test("refreshes every 10 minutes, alerts every 2 minutes in between", async () => {
  const t = setup();
  await t.m.addLocation("60601"); await flush(t.clock, 1000);
  t.m.start();
  const f0 = count(t.w, "/forecast/hourly"), a0 = count(t.w, "/alerts/active");
  for (let i = 0; i < 15; i++) { await flush(t.clock, 20e3); t.m.tick(); }   // 5 minutes
  assert.equal(count(t.w, "/forecast/hourly"), f0, "no forecast refresh before 10 min");
  assert.ok(count(t.w, "/alerts/active") >= a0 + 2, "alerts checked on their own");
  for (let i = 0; i < 18; i++) { await flush(t.clock, 20e3); t.m.tick(); }   // to 11 minutes
  assert.ok(count(t.w, "/forecast/hourly") > f0, "refreshed after 10 min");
  t.m.stop();
});

test("an automatic failure stays quiet until the data is 20 minutes old; one you asked for shows at once", async () => {
  const t = setup();
  await t.m.addLocation("60601"); await flush(t.clock, 1000);
  t.fail["api.weather.gov"] = "network"; t.fail["open-meteo"] = "network";
  await flush(t.clock, 11 * MIN);
  t.m.tick(); await flush(t.clock, 40e3);
  assert.equal(plain(t.m.state()).stale, false, "quiet at 11 min");
  await flush(t.clock, 10 * MIN); t.m.tick(); await flush(t.clock, 40e3);
  const s = plain(t.m.state());
  assert.equal(s.stale, true, "stale after 20 min");
  assert.match(s.error, /Couldn’t reach/);
  const t2 = setup();
  await t2.m.addLocation("60601"); await flush(t2.clock, 1000);
  t2.fail["api.weather.gov"] = "network"; t2.fail["open-meteo"] = "network";
  await settle(t2.m.refresh(), t2.clock);
  assert.equal(plain(t2.m.state()).stale, true, "asked: reported at once");
  delete t2.fail["api.weather.gov"]; delete t2.fail["open-meteo"];
  await settle(t2.m.refresh(), t2.clock);
  assert.equal(plain(t2.m.state()).stale, false, "recovers");
});

test("the hours move on without the network", async () => {
  const t = setup();
  await t.m.addLocation("60601"); await flush(t.clock, 1000);
  const first = plain(t.m.state()).hourly[0].time;
  t.fail["api.weather.gov"] = "network"; t.fail["open-meteo"] = "network";
  await flush(t.clock, 3 * 3600e3); t.m.tick(); await flush(t.clock, 40e3);
  const s = plain(t.m.state());
  assert.ok(Date.parse(s.hourly[0].time) > Date.parse(first));
  assert.ok(Date.parse(s.hourly[0].time) + 3600e3 > t.clock.now());
  for (const a of s.alerts) assert.ok(!a.ends || Date.parse(a.ends) > t.clock.now());
});

test("reopening shows the kept forecast at once, a day-old one never", async () => {
  const store = memoryStore();
  const clock = fakeClock(both.now);
  const t = setup({ store, clock });
  await t.m.addLocation("60601"); await flush(clock, 1000);
  await flush(clock, 30 * MIN);
  const again = setup({ store, clock });
  assert.equal(plain(again.m.state()).status, "ok", "kept forecast shown before any fetch");
  clock.set(clock.now() + 25 * 3600e3);
  const later = setup({ store, clock });
  assert.equal(plain(later.m.state()).status, "loading", "a day-old forecast is not shown");
});

test("a clock set back does not stop the refreshes", async () => {
  const t = setup();
  await t.m.addLocation("60601"); await flush(t.clock, 1000);
  const n = count(t.w, "/forecast/hourly");
  t.clock.set(t.clock.now() - 3600e3);
  t.m.tick(); await flush(t.clock, 1000);
  assert.ok(count(t.w, "/forecast/hourly") > n);
});

test("places: twelve at most, the last one stays, removing the shown one shows another", async () => {
  const t = setup();
  await t.m.addLocation("60601"); await flush(t.clock, 1000);
  await t.m.addLocation("62701"); await flush(t.clock, 1000);
  assert.equal(plain(t.m.places()).activeZip, "62701");
  t.m.removeLocation("62701"); await flush(t.clock, 1000);
  assert.deepEqual(plain(t.m.places()).locations.map((l) => l.zip), ["60601"]);
  assert.equal(plain(t.m.places()).activeZip, "60601");
  t.m.removeLocation("60601");
  assert.equal(plain(t.m.places()).locations.length, 1, "the last place stays");
  const saved = t.store.load("places");
  saved.locations = Array.from({ length: 12 }, (_, i) => ({ zip: String(10000 + i), city: "C" + i, state: "NY", lat: 40, lon: -74 }));
  t.store.save("places", saved);
  const full = setup({ store: t.store, clock: t.clock });
  assert.match(plain(await full.m.addLocation("62701")).error, /up to 12 places/);
});

test("a place opened from a widget is shown and never saved", async () => {
  const t = setup({ transient: { zip: "60601", city: "Chicago", state: "IL", lat: 41.8858, lon: -87.6181 } });
  t.m.start(); await flush(t.clock, 2000);
  assert.equal(plain(t.m.state()).status, "ok");
  assert.equal(t.store.map.size === 0 || [...t.store.map.keys()].every((k) => k === "net"), true, [...t.store.map.keys()].join());
  t.m.stop();
});

test("switching places shows the kept forecast first and fetches only if it is old", async () => {
  const t = setup();
  await t.m.addLocation("60601"); await flush(t.clock, 1000);
  await t.m.addLocation("62701"); await flush(t.clock, 1000);
  const n = count(t.w, "/forecast/hourly");
  t.m.setActive("60601"); await flush(t.clock, 1000);
  assert.equal(plain(t.m.state()).location.city, "Chicago");
  assert.equal(count(t.w, "/forecast/hourly"), n, "fresh enough: no fetch");
  await flush(t.clock, 6 * MIN);
  t.m.setActive("62701"); await flush(t.clock, 1000);
  assert.ok(count(t.w, "/forecast/hourly") > n, "older than 5 min: fetched");
});
