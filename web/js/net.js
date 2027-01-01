/* Network access for the web app: what src-tauri/src/net.rs does on Windows, step
   for step (grid lookup remembered per place, nearest official station, one retry, 404 = not found).
   Merging the answers is the core's job (WD.core), so both platforms show the same thing.
   `io` is the platform: { get(url, accept, ms) -> Promise<{status, json}>, sleep(ms) -> Promise,
   now() -> ms, load(key) -> value|null, save(key, value) }. */
(function (G) {
  'use strict';
  var WD = G.WD = G.WD || {};
  var GEO = 'application/geo+json';
  var DAY = 86400000;
  var CACHE_KEY = 'net';

  function NotFound() { this.notFound = true; this.message = 'not found'; }

  WD.Net = function (io) {
    var core = WD.core.call;
    var mem = io.load(CACHE_KEY) || {};
    if (!mem.points) mem.points = {};
    if (!mem.stations) mem.stations = {};
    function keep() { try { io.save(CACHE_KEY, mem); } catch (e) { /* storage full: the next refresh asks again */ } }
    /* The grid and the station list for a place rarely change; still ask again after a day. */
    function fresh(entry) { return entry && entry.at && io.now() - entry.at < DAY && io.now() >= entry.at; }

    function getOnce(url, accept) {
      return io.get(url, accept, 12000).then(function (r) {
        if (r.status === 404) throw new NotFound();
        if (r.status < 200 || r.status > 299) throw new Error('HTTP ' + r.status);
        if (r.json == null) throw new Error('not JSON');
        return r.json;
      });
    }
    /* JSON with `retries` more tries after 800 ms (the Weather Service fails now and then). */
    function getJson(url, accept, retries) {
      var attempt = 0;
      function go() {
        return getOnce(url, accept).catch(function (e) {
          if (e && e.notFound) throw e;
          if (attempt++ >= retries) throw e;
          return io.sleep(800).then(go);
        });
      }
      return go();
    }
    function soft(p) { return p.then(function (v) { return { ok: true, v: v }; }, function (e) { return { ok: false, e: e }; }); }

    function fetchAlerts(loc) {
      var url = 'https://api.weather.gov/alerts/active?point=' + loc.lat + ',' + loc.lon;
      return getJson(url, GEO, 1).then(function (j) { return Array.isArray(j.features) ? j.features : null; }, function () { return null; });
    }

    function fetchForecasts(loc) {
      var zip = loc.zip;
      var known = fresh(mem.points[zip]) ? mem.points[zip] : null;
      var point = known ? Promise.resolve(known) : getJson('https://api.weather.gov/points/' + loc.lat + ',' + loc.lon, GEO, 1).then(function (j) {
        var p = (j && j.properties) || {};
        if (typeof p.forecast !== 'string' || typeof p.forecastHourly !== 'string') throw new Error('no grid');
        var entry = { forecast: p.forecast, hourly: p.forecastHourly, timeZone: typeof p.timeZone === 'string' ? p.timeZone : null,
          stations: typeof p.observationStations === 'string' ? p.observationStations : null,
          radar: typeof p.radarStation === 'string' ? p.radarStation : null, at: io.now() };
        mem.points[zip] = entry; keep();
        return entry;
      });
      return point.then(function (pt) {
        return Promise.all([soft(getJson(pt.forecast, GEO, 1)), soft(getJson(pt.hourly, GEO, 1))]).then(function (rs) {
          /* the service moves a place to another grid now and then: look it up afresh next time */
          if (rs.some(function (r) { return !r.ok && r.e && r.e.notFound; })) { delete mem.points[zip]; keep(); }
          var elevation = null;
          rs.forEach(function (r) {
            var v = r.ok && r.v && r.v.properties && r.v.properties.elevation && r.v.properties.elevation.value;
            if (elevation == null && typeof v === 'number') elevation = v;
          });
          var periods = function (r) { return (r.ok && r.v && r.v.properties && Array.isArray(r.v.properties.periods)) ? r.v.properties.periods : []; };
          return { timeZone: pt.timeZone, daily: periods(rs[0]), hourly: periods(rs[1]), alerts: null, elevation: elevation, radar: pt.radar };
        });
      }, function () { return null; });
    }

    /* Forecasts and alerts; the alerts are asked for on their own, so they arrive even when the
       grid lookup or the forecasts fail. */
    function fetchNws(loc) {
      return Promise.all([fetchForecasts(loc), fetchAlerts(loc)]).then(function (r) {
        var nws = r[0] || { timeZone: null, daily: [], hourly: [], alerts: null, elevation: null };
        nws.alerts = r[1];
        return nws.alerts || nws.daily.length || nws.hourly.length ? nws : null;
      });
    }

    /* The latest report of an official station that may speak for the place, or null: the nearest
       one that reported within the hour, else the newest. `held.late` keeps the best late one, for
       when time runs out. */
    function fetchReading(loc, ground, held) {
      var zip = loc.zip;
      var known = fresh(mem.stations[zip]) ? mem.stations[zip].list : null;
      var list;
      if (known) list = Promise.resolve(known);
      else {
        var pt = mem.points[zip];
        if (!pt || !pt.stations) return Promise.resolve(null);
        list = getJson(pt.stations, GEO, 0).then(function (j) {
          var near = core('nearby_stations', { list: j, lat: loc.lat, lon: loc.lon });
          mem.stations[zip] = { list: near, at: io.now() }; keep();
          return near;
        });
      }
      return list.then(function (stations) {
        var level = core('level_stations', { stations: stations, ground: ground }).slice(0, 3);
        var i = 0;
        function next() {
          if (i >= level.length) return held.late;
          var st = level[i++];
          return getJson('https://api.weather.gov/stations/' + encodeURIComponent(st.id) + '/observations/latest', GEO, 0).then(function (report) {
            var r = core('read_station', { report: report, station: st, now: io.now() });
            if (r.reading && r.recent) return r.reading;
            if (r.reading && !(held.late && held.late.at >= r.reading.at)) held.late = r.reading;
            return next();
          }, function (e) {
            if (e && e.notFound && mem.stations[zip]) {
              /* the service lists stations that stopped reporting for good */
              mem.stations[zip].list = mem.stations[zip].list.filter(function (s) { return s.id !== st.id; }); keep();
            }
            return next();
          });
        }
        return next();
      }, function () { return null; });
    }

    function within(ms, p) {
      return new Promise(function (resolve) {
        var done = false;
        io.sleep(ms).then(function () { if (!done) { done = true; resolve(null); } });
        p.then(function (v) { if (!done) { done = true; resolve(v); } }, function () { if (!done) { done = true; resolve(null); } });
      });
    }

    var FAILED = 'Couldn’t reach the National Weather Service or Open-Meteo. Check your internet connection.';

    /* Everything for a place -> the state (rejects with a message when neither source answered).
       `previous` is the state built last time for this place. */
    function fetchWeather(loc, previous) {
      var omUrl = core('open_meteo_url', { lat: loc.lat, lon: loc.lon }), old = previous || {};
      /* how far the ensemble's runs spread in days 8 to 14: an extra, asked a few times a day and never waited for long */
      var spread = !core('spread_due', { previous: old, now: io.now() }) ? Promise.resolve(null)
        : within(6000, getJson(core('ensemble_url', { lat: loc.lat, lon: loc.lon }), 'application/json', 0).then(function (b) { return core('read_spread', { body: b, now: io.now() }); }));
      return Promise.all([fetchNws(loc), soft(getJson(omUrl, 'application/json', 1)), spread]).then(function (r) {
        var nws = r[0], om = r[1].ok ? r[1].v : null;
        var reading = Promise.resolve(null);
        if (nws || om) {
          var ground = core('ground_elevation', { nws: nws, om: om });
          /* the station is asked last and gets 8 seconds at most: a silent one never holds the forecast back */
          var held = { late: null };
          reading = within(8000, fetchReading(loc, ground, held)).then(function (rd) { return rd || held.late; });
        }
        return reading.then(function (rd) {
          var st = core('build_state', { loc: loc, nws: nws, om: om, reading: rd, now: io.now(), previous: previous || null });
          if (!st) throw new Error(FAILED);
          return core('with_spread', { state: st, spread: r[2] || old.spread || null, now: io.now() });
        });
      });
    }

    function lookupZip(input) {
      var zip = String(input == null ? '' : input).trim();
      if (!/^\d{5}$/.test(zip)) return Promise.resolve({ ok: false, error: 'Enter a 5-digit US ZIP code.' });
      var networkError = false;
      return getJson('https://api.zippopotam.us/us/' + zip, 'application/json', 0).then(function (body) {
        return core('place_from_zippopotam', { zip: zip, body: body });
      }, function (e) { if (!(e && e.notFound)) networkError = true; return null; }).then(function (place) {
        if (place) return place;
        var url = 'https://geocoding-api.open-meteo.com/v1/search?name=' + zip + '&count=10&language=en&format=json';
        return getJson(url, 'application/json', 0).then(function (body) {
          return core('place_from_geocoder', { zip: zip, body: body });
        }, function () { networkError = true; return null; });
      }).then(function (place) {
        if (place) { place.ok = true; return place; }
        return networkError
          ? { ok: false, error: 'Couldn’t reach the ZIP code lookup service. Check your connection and try again.' }
          : { ok: false, error: 'No US location found for ' + zip + '.' };
      });
    }

    function forget(zip) { delete mem.points[zip]; delete mem.stations[zip]; keep(); }

    return { fetchWeather: fetchWeather, fetchAlerts: fetchAlerts, lookupZip: lookupZip, forget: forget, FAILED: FAILED };
  };
})(typeof globalThis !== 'undefined' ? globalThis : this);
