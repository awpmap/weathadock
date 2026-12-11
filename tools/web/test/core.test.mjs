// The core as the phone runs it: plain JavaScript (wasm2js), in a context without TextEncoder,
// timers or WebAssembly. Every call made here is recorded with its reply into dist/parity.json;
// `cargo test -p weathadock-web` then checks the native core gives byte-identical replies.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { builtCore, fixture, DIST } from "./helpers.mjs";

const { ctx, WD } = builtCore();
assert.equal(typeof ctx.TextEncoder, "undefined");
assert.equal(typeof ctx.WebAssembly, "undefined");
const pairs = [];
function call(fn, args = {}) {
  const request = JSON.stringify({ ...args, fn });
  const reply = WD.core.raw(request);
  pairs.push({ request, reply });
  const r = JSON.parse(reply);
  if ("err" in r) throw new Error(r.err);
  return r.ok;
}
after(() => writeFileSync(join(DIST, "parity.json"), JSON.stringify(pairs)));

function diff(path, a, b, out) {
  if (typeof a === "number" && typeof b === "number") { if (Math.abs(a - b) > 1e-9) out.push(`${path}: ${a} != ${b}`); return; }
  if (a && b && typeof a === "object" && typeof b === "object" && !Array.isArray(a) && !Array.isArray(b)) {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) diff(`${path}.${k}`, a[k] ?? null, b[k] ?? null, out);
    return;
  }
  if (Array.isArray(a) && Array.isArray(b)) { if (a.length !== b.length) out.push(`${path}: length ${a.length} != ${b.length}`); a.forEach((v, i) => i < b.length && diff(`${path}[${i}]`, v, b[i], out)); return; }
  if (JSON.stringify(a) !== JSON.stringify(b)) out.push(`${path}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}

const cases = fixture("cases.json");
const stations = fixture("stations-chicago.json");
const report = fixture("station-report-kmdw.json");
const H = 3600e3;

test("version", () => assert.deepEqual(call("version"), { core: "0.1.0", abi: 1 }));

test("build_state equals the recorded states (crates/core/tests/snapshot.rs)", () => {
  for (const c of cases) {
    const nws = c.nws ? { ...c.nws, elevation: null } : null;
    const st = call("build_state", { loc: c.loc, nws, om: c.om, reading: null, now: c.now, previous: { alerts: c.previousAlerts } });
    const out = [];
    diff("state", st, c.expected, out);
    assert.deepEqual(out, [], c.name);
  }
});

test("advance every 15 minutes for 72 hours, past midnight", () => {
  for (const c of cases) {
    const st = call("build_state", { loc: c.loc, nws: c.nws, om: c.om, reading: null, now: c.now, previous: null });
    let days = new Set();
    for (let m = 0; m <= 72 * 60; m += 15) {
      const now = c.now + m * 60e3;
      const next = call("advance", { state: st, now }) ?? st;
      for (const h of next.hourly) assert.ok(Date.parse(h.time) + H > now, `${c.name}: passed hour shown at +${m} min`);
      for (const a of next.alerts) assert.ok(!a.ends || Date.parse(a.ends) > now, `${c.name}: ended alert shown at +${m} min`);
      if (next.daily[0]) days.add(next.daily[0].date);
      if (next.today && next.current && next.current.temp != null && next.today.high != null) assert.ok(next.today.high >= next.current.temp, `${c.name}: high below now at +${m}`);
    }
    assert.ok(days.size >= Math.min(3, st.daily.length), `${c.name}: the days rolled over (${[...days]})`);
  }
});

test("alerts: with_alerts, announce once, notice text in the place's time", () => {
  const c = cases[0];
  const st = call("build_state", { loc: c.loc, nws: c.nws, om: c.om, reading: null, now: c.now, previous: null });
  assert.ok(st.alerts.length >= 1);
  const cleared = call("with_alerts", { state: st, features: [], now: c.now + 60e3 });
  assert.equal(cleared.alerts.length, 0);
  assert.equal(cleared.sources.alerts, true);
  const back = call("with_alerts", { state: st, features: c.nws.alerts, now: c.now + 120e3 });
  assert.equal(back.alerts.length, st.alerts.length);
  const first = call("alerts_to_announce", { alerts: st.alerts, seen: [], limit: 3 });
  assert.equal(first.news.length, Math.min(3, st.alerts.length));
  const again = call("alerts_to_announce", { alerts: st.alerts, seen: first.record, limit: 3 });
  assert.equal(again.news.length, 0, "never announced twice");
  for (const a of st.alerts) {
    const n = call("alert_notice", { alert: a, place: "Chicago, IL", now: c.now, offset: st.utcOffset, timeZone: st.location.timeZone });
    assert.ok(n.title.length > 0 && n.body.endsWith("Chicago, IL"), JSON.stringify(n));
  }
  // across the end of daylight saving time (the Windows app said 7 AM here before)
  const dst = call("alert_notice", { alert: { id: "x", event: "Winter Storm Warning", ends: "2026-11-01T06:00:00-06:00" }, place: "", now: 1793502000000, offset: -18000, timeZone: "America/Chicago" });
  assert.equal(dst.body, "Until Sun 6 AM");
});

test("stations, reading, places", () => {
  const c = cases[0];
  const near = call("nearby_stations", { list: stations, lat: c.loc.lat, lon: c.loc.lon });
  assert.ok(near.length > 0 && near.every((s) => /^[A-Z0-9]{4}$/.test(s.id)));
  const level = call("level_stations", { stations: near, ground: 180 });
  assert.ok(level.length <= near.length);
  const kmdw = near.find((s) => s.id === "KMDW") || near[0];
  const at = Date.parse(report.properties.timestamp);
  const r = call("read_station", { report, station: kmdw, now: at + 10 * 60e3 });
  assert.ok(r.reading && r.reading.station.id === kmdw.id, JSON.stringify(r));
  const old = call("read_station", { report, station: kmdw, now: at + 5 * H });
  assert.ok(old.skip, "a five-hour-old report is not used");
  const st = call("build_state", { loc: c.loc, nws: c.nws, om: c.om, reading: r.reading, now: at + 10 * 60e3, previous: null });
  if (st) assert.ok(st.current.station === null || st.current.station.id === kmdw.id);
  const g = call("ground_elevation", { nws: { ...c.nws, elevation: 181.1 }, om: c.om });
  assert.equal(typeof g, "number");
  assert.match(call("open_meteo_url", { lat: 41.8858, lon: -87.6181 }), /^https:\/\/api\.open-meteo\.com\/v1\/forecast\?latitude=41\.8858&longitude=-87\.6181&/);
  assert.deepEqual(call("place_from_zippopotam", { zip: "62701", body: { places: [{ "place name": "Springfield", "state abbreviation": "IL", latitude: "39.8017", longitude: "-89.6437" }] } }),
    { zip: "62701", city: "Springfield", state: "IL", lat: 39.8017, lon: -89.6437 });
  assert.equal(call("place_from_zippopotam", { zip: "00000", body: {} }), null);
  assert.equal(call("place_from_geocoder", { zip: "62701", body: { results: [{ name: "Springfield", country_code: "US", postcodes: ["62701"], latitude: 39.8, longitude: -89.64, admin1: "Illinois" }] } }).state, "IL");
  assert.equal(call("empty_state", { status: "loading", error: null, loc: c.loc }).status, "loading");
  assert.equal(call("offset_at", { timeZone: "America/Chicago", offset: -18000, at: 1793502000000, ms: 1793502000000 + 10 * 24 * H }), -21600);
});

test("text survives the trip both ways (UTF-8 without TextEncoder)", () => {
  const s = call("empty_state", { status: "error", error: "Couldn’t reach — “quotes” · 4–8 in ½ ❄️ 𝓍", loc: { zip: "00000", city: "Mayagüez", state: "PR", lat: 18.2, lon: -67.1 } });
  assert.equal(s.error, "Couldn’t reach — “quotes” · 4–8 in ½ ❄️ 𝓍");
  assert.equal(s.location.city, "Mayagüez");
});

test("garbage in: an error or a value, never a crash", () => {
  const junk = [null, 0, -1, 1e308, "", "x", [], {}, [null], { now: "soon" }, { state: [] }, { alerts: "a" }, { features: [{}] }, { report: { properties: {} } }];
  const fns = ["build_state", "advance", "with_alerts", "empty_state", "ground_elevation", "nearby_stations", "level_stations", "read_station", "alerts_to_announce", "alert_notice", "open_meteo_url", "place_from_zippopotam", "place_from_geocoder", "offset_at", "settings_load", "nope"];
  for (const fn of fns) for (const j of junk) {
    const args = j && typeof j === "object" && !Array.isArray(j) ? j : { state: j, alerts: j, loc: j, now: j, lat: j, lon: j };
    const request = JSON.stringify({ ...args, fn });
    const reply = WD.core.raw(request);
    pairs.push({ request, reply });
    const r = JSON.parse(reply);
    assert.ok("ok" in r || "err" in r, `${fn}: ${reply}`);
  }
  assert.match(WD.core.raw("{not json"), /bad request/);
});

test("fast enough to redraw every 20 seconds", () => {
  const c = cases[0];
  const t0 = performance.now();
  for (let i = 0; i < 20; i++) WD.core.call("build_state", { loc: c.loc, nws: c.nws, om: c.om, reading: null, now: c.now, previous: null });
  const ms = (performance.now() - t0) / 20;
  assert.ok(ms < 250, `build_state took ${ms.toFixed(1)} ms`);
});
