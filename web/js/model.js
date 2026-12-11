/* The web app's main process: what src-tauri/src/main.rs does on Windows (places, the cached
   forecast per place, compose/present, refresh with quiet retries, alert checks every two minutes,
   a 20-second clock), kept in the browser's storage under wd_ keys. The page draws what `state`
   says and never ages anything itself: WD.core's `advance` does that. */
(function (G) {
  'use strict';
  var WD = G.WD = G.WD || {};
  var MIN = 60000;
  var REFRESH_MS = 10 * MIN;      /* Windows' default refresh interval */
  var WAKE_REFRESH_MS = 5 * MIN;  /* coming back to the app refreshes data older than this */
  var ALERTS_EVERY_MS = 2 * MIN;
  var MAX_PLACES = 12;

  WD.Model = function (opts) {
    var core = WD.core.call;
    var store = opts.store;               /* { load(key), save(key, v) } */
    var io = opts.io;                     /* see net.js */
    var net = WD.Net(io);
    var now = io.now;
    var transient = opts.transient || null; /* a place opened from a widget link: shown, never saved */
    var places = transient ? { locations: [transient], activeZip: transient.zip } : (store.load('places') || { locations: [], activeZip: null });
    var cache = transient ? {} : (store.load('cache') || {});
    var listeners = { state: [], places: [] };
    var shown = null, failure = null, partial = false;
    var lastAttempt = 0, lastAlertCheck = 0, refreshing = null;
    var timer = null;

    /* A day-old forecast is no use: start again rather than show it (main.rs load_cache). */
    Object.keys(cache).forEach(function (zip) {
      var t = Date.parse(cache[zip] && cache[zip].updatedAt);
      if (!(t > 0) || now() - t > 24 * 60 * MIN || t - now() > 10 * MIN) delete cache[zip];
    });

    function emit(kind, v) { listeners[kind].forEach(function (f) { try { f(v); } catch (e) { setTimeout(function () { throw e; }); } }); }
    function savePlaces() { if (!transient) store.save('places', places); emit('places', placesView()); }
    function saveCache() { if (!transient) store.save('cache', cache); }
    function active() {
      var z = places.activeZip;
      return places.locations.filter(function (l) { return l.zip === z; })[0] || places.locations[0] || null;
    }
    function placesView() { return { locations: places.locations.slice(), activeZip: (active() || {}).zip || null, transient: !!transient }; }
    function updatedMs(s) { var t = Date.parse(s && s.updatedAt); return t > 0 ? t : null; }

    /* What to show now for a place (main.rs compose). */
    function compose(zip) {
      var loc = zip ? places.locations.filter(function (l) { return l.zip === zip; })[0] : active();
      if (!loc) return core('empty_state', { status: 'loading', error: null, loc: null });
      var isActive = loc.zip === (active() || {}).zip;
      var base = cache[loc.zip];
      var f = isActive ? failure : null;
      if (!base) {
        /* nothing kept to show: a failure is reported once the quiet retries are over (a refresh
           only records one after them), so a first open with no network says so in seconds */
        var report = f || null;
        return core('empty_state', { status: report ? 'error' : 'loading', error: report ? report.message : null, loc: loc });
      }
      var s = core('advance', { state: base, now: now() }) || base;
      if (f && (f.asked || now() - (updatedMs(s) || 0) >= 2 * REFRESH_MS)) {
        s.stale = true;
        s.error = f.message;
      }
      return s;
    }
    function present() {
      var next = compose();
      var a = JSON.stringify(next);
      if (a !== JSON.stringify(shown)) { shown = next; emit('state', next); }
    }

    /* Fetch the selected place. `asked`: the person asked (pull or the button), so a failure is
       reported at once; automatic refreshes first retry quietly after 5 and 15 seconds. */
    function refresh(asked) {
      if (refreshing) {
        return refreshing.then(function () {
          var t = updatedMs(cache[(active() || {}).zip]);
          if (t && now() - t < 30000 && now() >= t) return;
          return refresh(asked);
        });
      }
      var loc = active();
      if (!loc) return Promise.resolve();
      var zip = loc.zip, t0 = now();
      var selected = function () { return (active() || {}).zip === zip; };
      var pauses = [0, 5, 15], i = 0;
      function attempt() {
        lastAttempt = now();
        return net.fetchWeather(loc, cache[zip] || null).then(function (s) { return { ok: s }; }, function (e) { return { err: (e && e.message) || net.FAILED }; });
      }
      function loop(res) {
        if (res.ok || ++i >= pauses.length || asked || !selected() || now() - t0 > 30000 || !online()) return res;
        return io.sleep(pauses[i] * 1000).then(attempt).then(loop);
      }
      refreshing = attempt().then(loop).then(function (res) {
        if (res.ok) {
          cache[zip] = res.ok; saveCache();
          if (!selected()) return;
          partial = !(res.ok.sources && res.ok.sources.nws && res.ok.sources.openMeteo);
          if (res.ok.alertsAt && res.ok.alertsAt === res.ok.updatedAt) lastAlertCheck = now();
          failure = null;
        } else {
          if (!selected()) return;
          failure = { message: online() ? res.err : 'You’re offline. Showing the last forecast.', asked: asked || !!(failure && failure.asked) };
        }
      }).then(function () { refreshing = null; present(); }, function (e) { refreshing = null; present(); throw e; });
      return refreshing;
    }

    function checkAlerts() {
      var loc = active();
      if (!loc || refreshing || !cache[loc.zip]) return Promise.resolve();
      lastAlertCheck = now();
      return net.fetchAlerts(loc).then(function (features) {
        if (!features || (active() || {}).zip !== loc.zip || !cache[loc.zip]) return;
        cache[loc.zip] = core('with_alerts', { state: cache[loc.zip], features: features, now: now() });
        saveCache();
        present();
      });
    }

    function online() { return typeof navigator === 'undefined' || navigator.onLine !== false; }

    /* Every 20 seconds while the app is on screen (main.rs start_scheduler). */
    function tick() {
      if (!active()) return;
      present();
      var wait = failure ? MIN : partial ? 2 * MIN : REFRESH_MS;
      var t = now();
      var sinceRefresh = t - lastAttempt, sinceAlerts = t - lastAlertCheck;
      /* negative: the clock was set back; that must not stop the refreshes */
      if (!(sinceRefresh >= 0 && sinceRefresh < wait)) refresh(false);
      else if (!(sinceAlerts >= 0 && sinceAlerts < ALERTS_EVERY_MS)) checkAlerts();
    }
    /* Coming back to the app: show the truth for this minute first, then refresh what is old. */
    function wake() {
      present();
      var t = updatedMs(cache[(active() || {}).zip]);
      if (!t || now() - t >= WAKE_REFRESH_MS || now() < t) { lastAttempt = 0; }
      tick();
    }
    function start() {
      stop();
      wake();
      timer = setInterval(tick, 20000);
    }
    function stop() { if (timer) clearInterval(timer); timer = null; }

    function setActive(zip) {
      if (!places.locations.some(function (l) { return l.zip === zip; }) || zip === places.activeZip) return;
      places.activeZip = zip; failure = null; partial = false;
      savePlaces();
      present();
      var t = updatedMs(cache[zip]);
      if (!t || now() - t >= WAKE_REFRESH_MS || now() < t) refresh(false);
      else { lastAttempt = t; lastAlertCheck = 0; }
    }
    function addLocation(zip) {
      zip = String(zip || '').trim();
      if (places.locations.some(function (l) { return l.zip === zip; })) {
        var known = places.locations.filter(function (l) { return l.zip === zip; })[0];
        return Promise.resolve({ ok: false, error: WD.fmt.place(known) + ' is already in your list.' });
      }
      if (places.locations.length >= MAX_PLACES) return Promise.resolve({ ok: false, error: 'You can keep up to ' + MAX_PLACES + ' places. Remove one first.' });
      return net.lookupZip(zip).then(function (r) {
        if (!r.ok) return r;
        var place = { zip: r.zip, city: r.city, state: r.state, lat: r.lat, lon: r.lon };
        places.locations.push(place);
        places.activeZip = place.zip; failure = null;
        savePlaces();
        present();
        refresh(true);
        return { ok: true, place: place };
      });
    }
    function removeLocation(zip) {
      if (places.locations.length <= 1) return;
      places.locations = places.locations.filter(function (l) { return l.zip !== zip; });
      delete cache[zip]; saveCache(); net.forget(zip);
      if (places.activeZip === zip) { places.activeZip = places.locations[0].zip; failure = null; refresh(false); }
      savePlaces();
      present();
    }
    function moveLocation(zip, by) {
      var i = places.locations.findIndex(function (l) { return l.zip === zip; }), j = i + by;
      if (i < 0 || j < 0 || j >= places.locations.length) return;
      var l = places.locations.splice(i, 1)[0];
      places.locations.splice(j, 0, l);
      savePlaces();
    }

    return {
      on: function (kind, f) { listeners[kind].push(f); },
      state: function () { return shown || compose(); },
      stateOf: compose,
      places: placesView,
      refresh: function () { return refresh(true); },
      start: start, stop: stop, wake: wake, tick: tick,
      setActive: setActive, addLocation: addLocation, removeLocation: removeLocation, moveLocation: moveLocation,
      lookupZip: net.lookupZip,
      isRefreshing: function () { return !!refreshing; }
    };
  };
})(typeof globalThis !== 'undefined' ? globalThis : this);
