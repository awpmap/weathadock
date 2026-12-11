/* WeathaDock for iPhone: the screens. One page per place (swipe sideways), each one scroll:
   alerts, now, rain timing, the next hours, the week, the details. Depth opens in sheets.
   The model (model.js) owns the data; this file only draws what it says. */
(function () {
  'use strict';
  var WD = window.WD, F = WD.fmt, I = window.SkyIcons;
  var $ = function (id) { return document.getElementById(id); };
  var esc = function (v) { return String(v == null ? '' : v).replace(/[&<>"']/g, function (c) { return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]; }); };
  var VERSION = (document.querySelector('meta[name="wd-build"]') || {}).content || 'dev';

  /* ---------------------------------------------------------------- platform */
  var PREFIX = 'wd_';
  var store = {
    load: function (k) { try { var v = localStorage.getItem(PREFIX + k); return v ? JSON.parse(v) : null; } catch (e) { return null; } },
    save: function (k, v) { try { localStorage.setItem(PREFIX + k, JSON.stringify(v)); } catch (e) { /* full or private mode: works for this visit */ } }
  };
  var clockOffset = 0;
  var io = {
    now: function () { return Date.now() + clockOffset; },
    sleep: function (ms) { return new Promise(function (r) { setTimeout(r, ms); }); },
    load: store.load, save: store.save,
    get: function (url, accept, ms) {
      var ctl = typeof AbortController !== 'undefined' ? new AbortController() : null;
      var t = setTimeout(function () { if (ctl) ctl.abort(); }, ms);
      /* no-store: a cached answer would make an offline phone look up to date */
      return fetch(url, { headers: { Accept: accept }, cache: 'no-store', signal: ctl ? ctl.signal : undefined, credentials: 'omit', referrerPolicy: 'no-referrer' })
        .then(function (res) {
          if (res.status === 404) return { status: 404, json: null };
          return res.text().then(function (text) {
            var json = null;
            try { json = JSON.parse(text); } catch (e) { json = null; }
            return { status: res.status, json: json };
          });
        })
        .finally(function () { clearTimeout(t); });
    }
  };
  /* test hook: a pinned clock for screenshots (never set in normal use) */
  if (window.__WD_TEST__ && window.__WD_TEST__.io) Object.assign(io, window.__WD_TEST__.io);

  var standalone = document.documentElement.classList.contains('is-standalone');

  /* A widget tap opens Safari with the place in the address (#z=62701&v=alerts): show it, save nothing. */
  function readHash() {
    var h = new URLSearchParams((location.hash || '').replace(/^#/, ''));
    var z = h.get('z'), v = h.get('v');
    return { zip: /^\d{5}$/.test(z || '') ? z : null, view: ['alerts', 'hourly', 'overview', 'places'].indexOf(v) >= 0 ? v : null };
  }

  var model = null, ui = { pages: {}, order: [], open: {}, hourSel: 0, docked: false };

  function start(transient) {
    model = WD.Model({ store: store, io: io, transient: transient });
    model.on('state', function () { renderAll(); });
    model.on('places', function () { buildPages(); renderAll(); });
    buildPages();
    renderAll();
    if (model.places().locations.length) model.start();
    var h = readHash();
    if (h.view && h.view !== 'overview') setTimeout(function () { openSheet(h.view); }, 60);
  }

  function boot() {
    var h = readHash();
    var saved = (store.load('places') || {}).locations || [];
    var known = h.zip && saved.filter(function (l) { return l.zip === h.zip; })[0];
    if (h.zip && !known) {
      /* opened from a widget for a place this browser doesn't keep */
      WD.Net(io).lookupZip(h.zip).then(function (r) {
        if (r.ok) start({ zip: r.zip, city: r.city, state: r.state, lat: r.lat, lon: r.lon });
        else start(null);
      });
      return;
    }
    start(null);
    if (known) model.setActive(known.zip);
  }

  /* ---------------------------------------------------------------- pages */
  function buildPages() {
    var pl = model.places();
    var pager = $('pager');
    var zips = pl.locations.map(function (l) { return l.zip; });
    if (!zips.length) {
      pager.innerHTML = '<section class="page" data-zip=""><div class="page-in" id="welcome"></div></section>';
      ui.pages = {}; ui.order = [];
      renderWelcome();
      return;
    }
    if (zips.join() !== ui.order.join()) {
      pager.innerHTML = zips.map(function (z) {
        return '<section class="page" data-zip="' + esc(z) + '" aria-label="' + esc(placeName(z)) + '"><div class="page-in"></div></section>';
      }).join('');
      ui.pages = {};
      Array.prototype.forEach.call(pager.children, function (sec) {
        ui.pages[sec.dataset.zip] = { el: sec, html: '' };
        sec.addEventListener('scroll', onPageScroll, { passive: true });
        attachPull(sec);
      });
      ui.order = zips;
      scrollToActive(false);
    }
  }
  function placeName(zip) {
    var l = model.places().locations.filter(function (p) { return p.zip === zip; })[0];
    return l ? F.place(l) : '';
  }
  function activeZip() { return model.places().activeZip; }
  function scrollToActive(smooth) {
    var i = ui.order.indexOf(activeZip());
    if (i < 0) return;
    var pager = $('pager');
    var x = i * pager.clientWidth;
    if (Math.abs(pager.scrollLeft - x) > 2) pager.scrollTo({ left: x, behavior: smooth ? 'smooth' : 'auto' });
  }
  var pageTimer = null;
  $('pager').addEventListener('scroll', function () {
    clearTimeout(pageTimer);
    pageTimer = setTimeout(function () {
      var pager = $('pager'), w = pager.clientWidth || 1;
      var i = Math.round(pager.scrollLeft / w);
      var z = ui.order[i];
      if (z && z !== activeZip()) model.setActive(z);
    }, 120);
  }, { passive: true });
  window.addEventListener('resize', function () { scrollToActive(false); renderBar(); });

  function renderAll() {
    if (!model) return;
    var s = model.state();
    var key = WD.sky.key(s);
    if (s.current) {
      document.documentElement.setAttribute('data-sky', key);
      store.save('sky', key);
      try { localStorage.setItem('wd_sky', key); } catch (e) { /* fine */ }
    }
    document.documentElement.classList.toggle('has-glow', !!(s.current && WD.sky.glow(s, io.now())));
    ui.order.forEach(function (z) {
      var st = z === activeZip() ? s : model.stateOf(z);
      var p = ui.pages[z];
      var html = renderPage(st, z);
      if (p && html !== p.html) {
        p.html = html;
        p.el.firstChild.innerHTML = html;
        /* places that aren't on screen stay out of VoiceOver's reach */
        p.el.inert = z !== activeZip();
      } else if (p) p.el.inert = z !== activeZip();
    });
    renderBar();
    if ($('sheet-alerts').open) renderAlerts();
    if ($('sheet-hourly').open) renderHourly(true);
    if ($('sheet-places').open) renderPlaces();
    announce(s);
  }

  var lastAnnounce = '';
  function announce(s) {
    var msg = '';
    if (s.stale) msg = 'Offline. Showing the forecast from ' + F.time(s.updatedAt, tz(s)) + '.';
    else if (s.sources && s.sources.alerts === false && s.status === 'ok') msg = 'Alerts couldn’t be checked.';
    if (msg && msg !== lastAnnounce) $('live').textContent = msg;
    lastAnnounce = msg;
  }

  function tz(s) { return (s && s.location && s.location.timeZone) || undefined; }
  function nowIso() { return new Date(io.now()).toISOString(); }

  /* ---------------------------------------------------------------- top bar */
  function renderBar() {
    var s = model.state(), pl = model.places();
    var loc = s.location || pl.locations.filter(function (l) { return l.zip === pl.activeZip; })[0];
    $('bar-name').textContent = loc ? loc.city : 'WeathaDock';
    $('bar-place').setAttribute('aria-label', (loc ? F.place(loc) + '. ' : '') + 'Places' + (pl.locations.length > 1 ? ', ' + (pl.locations.indexOf(pl.locations.filter(function (l) { return l.zip === pl.activeZip; })[0]) + 1) + ' of ' + pl.locations.length : ''));
    $('bar-dots').innerHTML = pl.locations.length > 1 ? pl.locations.map(function (l) { return '<i' + (l.zip === pl.activeZip ? ' class="is-on"' : '') + '></i>'; }).join('') : '';
    var st = $('bar-status'), busy = model.isRefreshing();
    st.className = 'bar-status' + (s.stale ? ' is-stale' : '');
    st.textContent = !pl.locations.length ? '' : busy || s.status === 'loading' ? 'Updating…' : s.stale ? 'Offline · ' + F.when(s.updatedAt, tz(s), nowIso()) : s.updatedAt ? 'Updated ' + F.time(s.updatedAt, tz(s)) : '';
    var rb = $('bar-refresh');
    rb.hidden = !pl.locations.length;
    rb.classList.toggle('is-busy', busy);
    rb.setAttribute('aria-busy', busy ? 'true' : 'false');
    if (!rb.firstChild.firstChild) rb.firstChild.innerHTML = I.gl('refresh');
    /* the docked strip: what the taskbar strip shows on Windows, once the hero has scrolled away */
    var mid = '';
    if (s.current) {
      var a = (s.alerts || [])[0];
      var hint = a ? '<span class="mid-alert" style="--sev:var(--sev-' + F.sev(a) + ')">' + esc(F.alertName(a)) + '</span>'
        : s.stale ? '<span class="mid-hint">As of ' + esc(F.time(s.updatedAt, tz(s))) + '</span>'
        : F.rainSoon(s.nextPrecip, tz(s)) ? '<span class="mid-hint">' + esc(F.rainSoon(s.nextPrecip, tz(s))) + '</span>'
        : '<span class="mid-hint">' + esc(s.current.condition || '') + '</span>';
      mid = I.wx(s.current.icon, s.current.isDay) + '<span>' + F.deg(s.current.temp) + '</span>' + hint;
    }
    $('bar-mid').innerHTML = mid;
    $('bar').classList.toggle('is-docked', ui.docked && !!s.current);
  }
  function onPageScroll(e) {
    if (e.currentTarget.dataset.zip !== activeZip()) return;
    var hero = e.currentTarget.querySelector('.hero');
    var docked = hero ? hero.getBoundingClientRect().bottom < ($('bar').offsetHeight + 8) : e.currentTarget.scrollTop > 120;
    if (docked !== ui.docked) { ui.docked = docked; renderBar(); }
  }
  $('bar-mid').addEventListener('click', function () { var p = ui.pages[activeZip()]; if (p) p.el.scrollTo({ top: 0, behavior: 'smooth' }); });
  $('bar-place').addEventListener('click', function () { openSheet('places'); });
  $('bar-refresh').addEventListener('click', function () { doRefresh(); });
  function doRefresh() {
    if (model.isRefreshing()) return;
    var p = model.refresh();
    renderBar();
    p.then(function () { var s = model.state(); $('live').textContent = s.stale ? 'Couldn’t refresh.' : 'Updated.'; });
  }

  /* pull to refresh (touch only; the button does the same) */
  function attachPull(sec) {
    var y0 = null, pulled = 0, ptr = $('ptr');
    sec.addEventListener('touchstart', function (e) {
      y0 = sec.scrollTop <= 0 && e.touches.length === 1 ? e.touches[0].clientY : null; pulled = 0;
    }, { passive: true });
    sec.addEventListener('touchmove', function (e) {
      if (y0 == null) return;
      pulled = Math.max(0, e.touches[0].clientY - y0 - Math.max(0, sec.scrollTop));
      var k = Math.min(1, pulled / 80);
      if (!ptr.firstChild) ptr.innerHTML = I.gl('refresh');
      ptr.style.opacity = k;
      ptr.style.transform = 'translateY(' + (k * 1.5 - 1) + 'rem) rotate(' + Math.round(k * 270) + 'deg) scale(' + (0.8 + 0.2 * k) + ')';
      ptr.classList.toggle('is-ready', k >= 1);
    }, { passive: true });
    sec.addEventListener('touchend', function () {
      if (y0 == null) return;
      var go = pulled >= 80; y0 = null;
      if (go && !model.isRefreshing()) {
        ptr.classList.add('is-busy');
        doRefresh();
        var done = function () { if (model.isRefreshing()) return setTimeout(done, 200); ptr.classList.remove('is-busy', 'is-ready'); ptr.style.opacity = 0; };
        setTimeout(done, 300);
      } else { ptr.style.opacity = 0; ptr.classList.remove('is-ready'); }
    }, { passive: true });
  }

  /* ---------------------------------------------------------------- one place's page */
  function renderPage(s, zip) {
    if (!s || s.status !== 'ok' || !s.current) return placeholder(s, zip);
    var t = tz(s), now = nowIso();
    var html = '';
    if (model.places().transient) html += '<div class="peek">' + I.gl('info') + '<span>Opened from a widget. Add WeathaDock to your Home Screen to keep places.</span></div>';
    html += alertsBlock(s, t, now);
    if (s.stale) html += '<div class="notice">' + I.gl('offline') + '<span>' + esc(s.error || 'Couldn’t refresh the forecast.') + ' Last updated ' + esc(F.when(s.updatedAt, t, now)) + '.</span><button class="notice-btn" data-act="refresh">Retry</button></div>';
    html += heroBlock(s, t, now) + rainBlock(s, t) + hoursBlock(s, t) + daysBlock(s, t) + tilesBlock(s) + sunBlock(s, t) + footBlock(s, t, now);
    return html;
  }

  function placeholder(s, zip) {
    if (s && s.status === 'error') {
      return '<div class="empty">' + I.gl('offline') + '<h2>Weather unavailable</h2><p>' + esc(s.error || 'Something went wrong while getting the forecast.') + '</p><button class="btn is-primary" data-act="refresh">' + I.gl('refresh') + 'Try again</button></div>';
    }
    var b = function (w, h, st) { return '<span class="skel" style="width:' + w + ';height:' + h + 'rem;' + (st || '') + '"></span>'; };
    return '<div aria-busy="true" aria-label="Loading the forecast for ' + esc(placeName(zip)) + '" style="display:flex;flex-direction:column;gap:.75rem;padding-top:.5rem">' +
      '<div style="display:flex;justify-content:space-between;align-items:center">' + b('9rem', 6, 'border-radius:1rem') + b('6rem', 6, 'border-radius:50%') + '</div>' +
      b('12rem', 1.3) + b('15rem', 1) + b('100%', 7, 'border-radius:1.1rem') + b('100%', 9, 'border-radius:1.1rem') + b('100%', 14, 'border-radius:1.1rem') + '</div>';
  }

  function alertsBlock(s, t, now) {
    var al = s.alerts || [];
    if (!al.length) {
      /* "no alerts" is never said; when they couldn't be checked, say that */
      if (s.sources && s.sources.alerts === false) {
        return '<button class="al-unchecked" data-sheet="alerts">' + I.gl('offline') + '<span>Alerts couldn’t be checked' + (s.alertsAt ? ' since ' + esc(F.when(s.alertsAt, t, now)) : '') + '.</span></button>';
      }
      return '';
    }
    var a = al[0];
    var sub = [a.amount, F.alertTiming(a, t, now)].filter(Boolean).join(' · ');
    var label = F.alertName(a) + (a.topic ? ' (' + a.event + ')' : '') + '. ' + sub + (al.length > 1 ? '. ' + (al.length - 1) + ' more.' : '');
    return '<div class="alerts"><button class="al-row" style="--sev:var(--sev-' + F.sev(a) + ')" data-sheet="alerts" aria-label="' + esc(label) + '">' +
      '<span class="al-ic">' + I.gl('alert') + '</span><span class="al-tx"><span class="al-name">' + esc(F.alertName(a)) + '</span>' +
      (a.topic ? '<span class="al-sub" style="display:block">' + esc(a.event) + '</span>' : '') +
      '<span class="al-sub" style="display:block">' + esc(sub) + '</span></span>' +
      (al.length > 1 ? '<span class="al-more">+' + (al.length - 1) + '</span>' : I.gl('chevron-right')) + '</button>' +
      (s.sources && s.sources.alerts === false ? '<div class="al-unchecked">' + I.gl('offline') + '<span>Last checked ' + esc(F.when(s.alertsAt, t, now)) + '; newer alerts may be missing.</span></div>' : '') + '</div>';
  }

  function heroBlock(s, t, now) {
    var c = s.current, d = s.today || {};
    var hl = '<span>High <b>' + F.deg(d.high) + '</b></span><span>Low <b>' + F.deg(d.low) + '</b></span>' +
      (c.feelsLike != null && c.temp != null && Math.round(c.feelsLike) !== Math.round(c.temp) ? '<span>Feels like <b>' + F.deg(c.feelsLike) + '</b></span>' : '');
    /* where and when "now" was measured; the time first, so a long name is cut before it */
    var src = c.station && c.observedAt ? '<div class="hero-src">Measured ' + esc(F.when(c.observedAt, t, now)) + ' at ' + esc(c.station.name) + '</div>' : '';
    var spoken = 'Now ' + (c.temp == null ? 'not reported' : F.whole(c.temp) + ' degrees') + ', ' + (c.condition || '') + '. High ' + (d.high == null ? 'not known' : F.whole(d.high)) + ', low ' + (d.low == null ? 'not known' : F.whole(d.low)) + '.';
    return '<section class="hero" aria-label="' + esc(spoken) + '"><div class="hero-temp" aria-hidden="true">' + (c.temp == null ? '–' : F.whole(c.temp) + '<sup>°</sup>') + '</div>' +
      '<div class="hero-icon" aria-hidden="true">' + I.wx(c.icon, c.isDay, { animated: !reduceMotion() }) + '</div>' +
      '<h1 class="hero-cond">' + esc(c.condition || '') + '</h1><div class="hero-hl">' + hl + '</div>' + src +
      (d.summary ? '<p class="hero-sum">' + esc(d.summary) + '</p>' : '') + '</section>';
  }
  function reduceMotion() { return window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches; }

  function rainBlock(s, t) {
    var np = s.nextPrecip || {}, all = s.minutely || [], steps = all.slice(0, 24);
    var known = all.length > 0 || (s.hourly || []).length > 0;
    var head = F.rainSoon(np, t) && np.kind ? np.headline || F.rainSoon(np, t) : np.headline || (known ? 'No rain or snow expected' : 'Precipitation timing unavailable');
    var sub = '', body = '';
    if (np.kind && np.chance != null) sub = 'Based on the hourly chance of precipitation.';
    else if (np.kind) {
      var parts = [];
      if (!np.isNow && np.startsAt) parts.push('Starts around ' + F.time(np.startsAt, t));
      if (np.endsAt) parts.push((np.isNow ? 'Expected to end around ' : 'ends around ') + F.time(np.endsAt, t));
      sub = parts.join(', ');
    }
    if (np.kind && steps.some(function (m) { return m.precip > 0; })) {
      var bars = steps.map(function (m) {
        var p = Math.max(0, m.precip || 0), k = p <= 0 ? 0 : Math.min(1, 0.16 + 0.84 * Math.sqrt(p / 0.1));
        return '<i class="' + (p > 0 ? 'k-' + (m.kind || 'rain') : '') + '" style="height:' + (p > 0 ? Math.max(8, Math.round(k * 100)) : 4) + '%"></i>';
      }).join('');
      var ticks = '<span style="left:0">Now</span>', last = 0;
      for (var j = 4; j < steps.length; j++) {
        var hn = F.hourNum(steps[j].time, t), mins = new Date(steps[j].time).getUTCMinutes();
        if (mins !== 0 || hn % 2) continue;
        var left = (j / steps.length) * 100;
        if (left - last < 22) continue;
        last = left;
        ticks += '<span class="' + (left > 86 ? 'is-end' : '') + '" style="left:' + left.toFixed(1) + '%">' + esc(F.hour(steps[j].time, t)) + '</span>';
      }
      body = '<div class="bars" role="img" aria-label="' + esc(barsSpoken(steps, t)) + '">' + bars + '</div><div class="ticks" aria-hidden="true">' + ticks + '</div>';
    } else if (!np.kind && known) body = '<div class="dry-line" aria-hidden="true"></div>';
    var color = { rain: 'var(--rain)', snow: 'var(--snow)', mix: 'var(--mix)', storm: 'var(--storm)' }[np.kind] || 'var(--good)';
    return '<section class="card pad is-tap" data-sheet="hourly" aria-label="Rain and snow. ' + esc(head) + '"><div class="card-h"><span>' + I.gl('umbrella') + 'Next hours</span><span class="more">Hourly' + I.gl('chevron-right') + '</span></div>' +
      '<div class="rain-head" style="--kind:' + color + '">' + I.gl(np.kind ? { rain: 'drop', snow: 'flake', mix: 'mix', storm: 'bolt' }[np.kind] : known ? 'check' : 'info') + '<span>' + esc(head) + '</span></div>' +
      (sub ? '<div class="rain-sub">' + esc(sub) + '</div>' : '') + body + '</section>';
  }
  function barsSpoken(steps, t) {
    var wet = steps.filter(function (m) { return m.precip > 0; });
    if (!wet.length) return 'Dry for the next 6 hours';
    return F.kindWord(wet[0].kind || 'rain') + ' from ' + F.time(wet[0].time, t) + ' to ' + F.time(new Date(new Date(wet[wet.length - 1].time).getTime() + 900000), t) + ' in the next 6 hours';
  }

  function hoursBlock(s, t) {
    var hs = (s.hourly || []).slice(0, 12);
    if (!hs.length) return '';
    return '<section class="card pad is-tap" data-sheet="hourly" aria-label="Next 12 hours. Opens the 48-hour forecast."><div class="card-h"><span>' + I.gl('clock') + 'Next 12 hours</span><span class="more">48 hours' + I.gl('chevron-right') + '</span></div><div class="hours" aria-hidden="true">' +
      hs.map(function (h, i) {
        return '<div class="hr"><span class="hr-t">' + (i === 0 ? 'Now' : esc(F.hour(h.time, t))) + '</span>' + I.wx(h.icon, h.isDay) + '<span class="hr-v">' + F.deg(h.temp) + '</span><span class="hr-p">' + (h.precipProb >= 15 ? h.precipProb + '%' : '') + '</span></div>';
      }).join('') + '</div></section>';
  }

  function daysBlock(s, t) {
    var ds = s.daily || [];
    if (!ds.length) return '';
    var lo = Infinity, hi = -Infinity, cur = s.current && s.current.temp;
    ds.forEach(function (d) { if (d.low != null) lo = Math.min(lo, d.low); if (d.high != null) hi = Math.max(hi, d.high); });
    if (cur != null) { lo = Math.min(lo, cur); hi = Math.max(hi, cur); }
    var span = Math.max(1, hi - lo);
    var open = ui.open[s.location ? s.location.zip : ''] || {};
    return '<section class="card pad" aria-labelledby="wk-' + esc(s.location && s.location.zip) + '"><div class="card-h"><span id="wk-' + esc(s.location && s.location.zip) + '">' + I.gl('calendar') + '7-day forecast</span></div><div class="days">' +
      ds.map(function (d, i) {
        var name = i === 0 ? 'Today' : F.dateWeekday(d.date) || d.name;
        var bar = d.low == null || d.high == null ? '<span class="range"></span>' :
          '<span class="range" aria-hidden="true"><i style="left:' + (((d.low - lo) / span) * 100).toFixed(1) + '%;right:' + (((hi - d.high) / span) * 100).toFixed(1) + '%;background:linear-gradient(90deg,' + tempColor(d.low) + ',' + tempColor(d.high) + ')"></i>' +
          (i === 0 && cur != null ? '<b style="left:' + (((cur - lo) / span) * 100).toFixed(1) + '%"></b>' : '') + '</span>';
        var isOpen = !!open[d.date];
        var spoken = (i === 0 ? 'Today' : F.dateWeekday(d.date, true)) + ', ' + d.condition + ', high ' + (d.high == null ? 'not known' : F.whole(d.high)) + ', low ' + (d.low == null ? 'not known' : F.whole(d.low)) + (d.precipProb >= 20 ? ', ' + d.precipProb + ' percent chance of precipitation' : '');
        return '<div class="day' + (isOpen ? ' is-open' : '') + '"><button class="day-row" data-day="' + esc(d.date) + '" aria-expanded="' + isOpen + '" aria-label="' + esc(spoken) + '">' +
          '<span class="day-n">' + esc(name) + '</span>' + I.wx(d.icon, d.dayPart !== false) +
          '<span class="day-p">' + (d.precipProb != null && d.precipProb >= 20 ? d.precipProb + '%' : '') + '</span>' +
          '<span class="day-hl"><span class="day-lo">' + F.deg(d.low) + '</span>' + bar + '<span class="day-hi">' + F.deg(d.high) + '</span></span></button>' +
          '<div class="day-more">' +
          (d.dayText ? '<div class="day-part"><h4>' + I.wx(d.icon, true) + 'Day</h4><p>' + esc(d.dayText) + '</p></div>' : '') +
          (d.nightText ? '<div class="day-part"><h4>' + I.wx(d.nightIcon || d.icon, false) + 'Night</h4><p>' + esc(d.nightText) + '</p></div>' : '') +
          (!d.dayText && !d.nightText ? '<p>No detailed forecast text for this day yet.</p>' : '') +
          (d.sunrise || d.sunset ? '<div class="day-sun">' + (d.sunrise ? '<span>Sunrise <b>' + esc(F.time(d.sunrise, t)) + '</b></span>' : '') + (d.sunset ? '<span>Sunset <b>' + esc(F.time(d.sunset, t)) + '</b></span>' : '') + '</div>' : '') +
          '</div></div>';
      }).join('') + '</div></section>';
  }

  var STOPS = [[0, [150, 170, 255]], [25, [116, 176, 255]], [42, [92, 205, 240]], [56, [108, 224, 186]], [68, [246, 219, 96]], [80, [255, 176, 72]], [95, [255, 110, 78]]];
  function tempColor(v) {
    if (v == null) return 'rgb(180,190,205)';
    if (v <= STOPS[0][0]) return 'rgb(' + STOPS[0][1].join(',') + ')';
    for (var i = 1; i < STOPS.length; i++) {
      if (v <= STOPS[i][0]) {
        var a = STOPS[i - 1], b = STOPS[i], k = (v - a[0]) / (b[0] - a[0]);
        return 'rgb(' + a[1].map(function (c, j) { return Math.round(c + (b[1][j] - c) * k); }).join(',') + ')';
      }
    }
    return 'rgb(' + STOPS[STOPS.length - 1][1].join(',') + ')';
  }

  function tile(gl, name, value, unit, sub, extra) {
    /* no reading: a dash and a reason, never a dash with a unit beside it */
    var none = value == null || value === '–';
    return '<div class="card tile"><div class="tile-h">' + I.gl(gl) + esc(name) + '</div><div class="tile-v">' + (none ? '–' : value + (unit ? '<small>' + unit + '</small>' : '')) + '</div>' +
      '<div class="tile-s' + (none ? ' is-none' : '') + '">' + (none ? 'Not reported' : sub || '&nbsp;') + '</div>' + (none ? '' : extra || '') + '</div>';
  }
  function tilesBlock(s) {
    var c = s.current;
    var n = function (v) { return v == null || isNaN(v) ? null : v; };
    var windWord = function (v) { return v == null ? '' : v < 1 ? 'Calm' : v < 8 ? 'Light breeze' : v < 13 ? 'Gentle breeze' : v < 19 ? 'Moderate breeze' : v < 25 ? 'Fresh breeze' : v < 32 ? 'Strong breeze' : v < 39 ? 'Near gale' : 'Gale'; };
    var uvWord = function (v) { return v == null ? '' : v < 3 ? 'Low' : v < 6 ? 'Moderate' : v < 8 ? 'High' : v < 11 ? 'Very high' : 'Extreme'; };
    var visWord = function (v) { return v == null ? '' : v >= 10 ? 'Clear view' : v >= 6 ? 'Good' : v >= 3 ? 'Moderate' : v >= 1 ? 'Poor' : 'Very poor'; };
    var gust = c.windGust != null && c.windGust > (c.windSpeed || 0) ? 'Gusts to ' + c.windGust + ' mph' : windWord(c.windSpeed);
    var feels = c.feelsLike == null || c.temp == null ? '' : c.feelsLike < c.temp - 2 ? (c.temp >= 80 ? 'Dry air makes it feel cooler' : 'Wind makes it feel colder') : c.feelsLike > c.temp + 2 ? 'Humidity makes it feel warmer' : 'Close to the actual temperature';
    return '<section class="tiles" aria-label="Details">' +
      tile('wind', 'Wind', n(c.windSpeed), 'mph ' + esc(c.windDir || ''), esc(gust)) +
      tile('humidity', 'Humidity', n(c.humidity), '%', c.dewPoint != null ? 'Dew point ' + F.deg(c.dewPoint) : '') +
      tile('thermo', 'Feels like', c.feelsLike == null ? null : F.deg(c.feelsLike), '', esc(feels)) +
      tile('sunny', 'UV index', n(c.uvIndex), esc(uvWord(c.uvIndex)), '', '<div class="uv-bar"><i style="left:' + Math.min(100, ((c.uvIndex || 0) / 11) * 100).toFixed(0) + '%"></i></div>') +
      tile('gauge', 'Pressure', c.pressure == null ? null : Number(c.pressure).toFixed(2), 'inHg', c.pressure == null ? '' : c.pressure >= 30.2 ? 'High pressure' : c.pressure <= 29.7 ? 'Low pressure' : 'Near normal') +
      tile('eye', 'Visibility', n(c.visibility), 'mi', esc(visWord(c.visibility))) +
      '</section>';
  }

  function sunBlock(s, t) {
    var d = s.today || {};
    if (!d.sunrise || !d.sunset) return '';
    var r = Date.parse(d.sunrise), e = Date.parse(d.sunset), n = io.now();
    var f = (n - r) / (e - r), up = f > 0 && f < 1;
    var pt = function (k) { return [(120 - 100 * Math.cos(Math.PI * k)), (66 - 54 * Math.sin(Math.PI * k))]; };
    var path = function (a, b) { var p = ''; for (var i = 0; i <= 40; i++) { var q = pt(a + ((b - a) * i) / 40); p += (i ? 'L' : 'M') + q[0].toFixed(1) + ' ' + q[1].toFixed(1); } return p; };
    var dot = '';
    if (up) { var q = pt(f); dot = '<circle cx="' + q[0].toFixed(1) + '" cy="' + q[1].toFixed(1) + '" r="11" fill="#ffc94a" opacity=".2"/><circle cx="' + q[0].toFixed(1) + '" cy="' + q[1].toFixed(1) + '" r="6" fill="#ffcb52" stroke="rgba(16,20,28,.8)" stroke-width="2"/>'; }
    var mins = Math.round((e - r) / 60000), left = up ? Math.round((e - n) / 60000) : 0;
    var note = up ? (Math.floor(left / 60) ? Math.floor(left / 60) + ' h ' : '') + (left % 60) + ' min of daylight left' : (n < r ? 'Sun rises at ' + F.time(d.sunrise, t) : 'The sun has set');
    return '<section class="card pad sun" aria-label="Sun. Sunrise ' + esc(F.time(d.sunrise, t)) + ', sunset ' + esc(F.time(d.sunset, t)) + '. ' + esc(note) + '"><div class="card-h"><span>' + I.gl('sunrise') + 'Sun</span><span style="text-transform:none;letter-spacing:0;font-weight:500">' + Math.floor(mins / 60) + ' h ' + (mins % 60) + ' min of daylight</span></div>' +
      '<svg viewBox="0 0 240 76" aria-hidden="true"><path d="' + path(0, 1) + '" fill="none" stroke="rgba(255,255,255,.22)" stroke-width="1.5" stroke-dasharray="1 5" stroke-linecap="round"/>' +
      (up ? '<path d="' + path(0, f) + '" fill="none" stroke="#ffc94a" stroke-width="2" stroke-linecap="round"/>' : '') +
      '<line x1="6" y1="66" x2="234" y2="66" stroke="rgba(255,255,255,.18)"/>' + dot + '</svg>' +
      '<div class="sun-row" aria-hidden="true"><div>Sunrise<b>' + esc(F.time(d.sunrise, t)) + '</b></div><div class="mid">' + esc(note) + '</div><div>Sunset<b>' + esc(F.time(d.sunset, t)) + '</b></div></div></section>';
  }

  function footBlock(s, t, now) {
    var src = s.sources || {};
    var parts = [];
    parts.push((src.nws ? 'National Weather Service' : '') + (src.nws && src.openMeteo ? ' and ' : '') + (src.openMeteo ? 'Open-Meteo' : ''));
    if (src.nws === false || src.openMeteo === false) parts.push((src.nws ? 'Open-Meteo' : 'The National Weather Service') + ' didn’t answer; showing what is available.');
    parts.push((s.stale ? 'Last updated ' : 'Updated ') + F.when(s.updatedAt, t, now));
    return '<p class="foot">' + parts.filter(Boolean).map(esc).join('<br>') + '</p>';
  }

  /* ---------------------------------------------------------------- page interactions */
  $('pager').addEventListener('click', function (e) {
    var el = e.target.closest('[data-sheet],[data-act],[data-day]');
    if (!el) return;
    if (el.dataset.sheet) openSheet(el.dataset.sheet, el);
    else if (el.dataset.act === 'refresh') doRefresh();
    else if (el.dataset.day) {
      var zip = el.closest('.page').dataset.zip, key = el.dataset.day;
      var o = ui.open[zip] = ui.open[zip] || {};
      o[key] = !o[key];
      el.setAttribute('aria-expanded', o[key]);
      el.parentNode.classList.toggle('is-open', o[key]);
      var p = ui.pages[zip]; if (p) p.html = p.el.firstChild.innerHTML;
    }
  });

  /* ---------------------------------------------------------------- sheets */
  var opener = null;
  function openSheet(name, from) {
    var d = $('sheet-' + name);
    if (!d || d.open) return;
    opener = from || document.activeElement;
    if (name === 'alerts') renderAlerts();
    if (name === 'hourly') { ui.hourSel = 0; renderHourly(false); }
    if (name === 'places') renderPlaces();
    if (d.showModal) d.showModal(); else d.setAttribute('open', '');
    d.querySelector('.sheet-body').scrollTop = 0;
    if (name === 'hourly') drawChart();
  }
  Array.prototype.forEach.call(document.querySelectorAll('dialog.sheet'), function (d) {
    d.addEventListener('click', function (e) {
      if (e.target.closest('[data-close]') || e.target === d && !d.querySelector('.sheet-head').contains(e.target)) closeSheet(d);
    });
    d.addEventListener('close', function () { if (opener && opener.focus) try { opener.focus({ preventScroll: true }); } catch (err) { /* gone */ } });
    /* tap on the dimmed area above the sheet closes it */
    d.addEventListener('pointerdown', function (e) {
      if (e.target !== d) return;
      var r = d.getBoundingClientRect();
      if (e.clientY < r.top) closeSheet(d);
    });
    /* drag the header down to close */
    var head = d.querySelector('.sheet-head'), y0 = null;
    head.addEventListener('touchstart', function (e) { y0 = e.touches[0].clientY; }, { passive: true });
    head.addEventListener('touchmove', function (e) { if (y0 != null) { var dy = Math.max(0, e.touches[0].clientY - y0); d.style.transform = dy ? 'translateY(' + dy + 'px)' : ''; } }, { passive: true });
    head.addEventListener('touchend', function (e) {
      var dy = y0 == null ? 0 : e.changedTouches[0].clientY - y0; y0 = null; d.style.transform = '';
      if (dy > 90) closeSheet(d);
    }, { passive: true });
  });
  function closeSheet(d) { if (d.close) d.close(); else d.removeAttribute('open'); }

  /* alerts */
  function renderAlerts() {
    var s = model.state(), al = s.alerts || [], t = tz(s), now = nowIso();
    var where = s.location ? esc(F.place(s.location)) : 'this place';
    var unchecked = !!(s.sources && s.sources.alerts === false);
    var html;
    if (!al.length) {
      html = unchecked
        ? '<div class="empty">' + I.gl('offline') + '<h2>Alerts couldn’t be checked</h2><p>The National Weather Service hasn’t answered, so there may be alerts for ' + where + ' that aren’t shown here. WeathaDock checks again every two minutes while it is open.</p></div>'
        : '<div class="empty">' + I.gl('check-circle') + '<h2>No active alerts</h2><p>The National Weather Service has no watches, warnings or advisories in effect for ' + where + '.</p></div>';
    } else {
      html = '<p class="sub">' + al.length + ' official ' + (al.length === 1 ? 'alert' : 'alerts') + ' in effect for ' + where + ', most severe first.' +
        (unchecked ? (s.alertsAt ? ' Last checked ' + esc(F.when(s.alertsAt, t, now)) + ', so newer alerts may be missing.' : ' The list couldn’t be checked again, so newer alerts may be missing.') : '') + '</p>';
      html += al.map(function (a) {
        var sv = F.sev(a);
        return '<article class="card al-card" style="--sev:var(--sev-' + sv + ')">' +
          (a.topic ? '<div class="topic">' + esc(a.topic) + '</div>' : '') + '<h3>' + esc(a.event) + '</h3>' +
          '<div class="when">' + esc(F.alertTiming(a, t, now)) + '</div>' +
          '<div class="chips"><span class="chip is-sev">' + esc(sv === 'Unknown' ? 'Severity unknown' : sv) + '</span>' +
          (a.amount ? '<span class="chip">Expected <b>' + esc(a.amount) + '</b></span>' : '') +
          (a.urgency ? '<span class="chip">Urgency <b>' + esc(a.urgency) + '</b></span>' : '') +
          (a.certainty ? '<span class="chip">Certainty <b>' + esc(a.certainty) + '</b></span>' : '') + '</div>' +
          (a.headline && a.headline.trim().toLowerCase() !== String(a.event || '').trim().toLowerCase() ? '<p class="al-headline">' + esc(a.headline) + '</p>' : '') +
          (a.instruction ? '<div class="al-do"><h4>What to do</h4><p>' + esc(a.instruction) + '</p></div>' : '') +
          (a.description ? '<div class="al-text">' + esc(a.description) + '</div>' : '') +
          '<div class="al-foot">' + (a.areaDesc ? '<b>Area</b> ' + esc(a.areaDesc) + '<br>' : '') + (a.sender ? '<b>Issued by</b> ' + esc(a.sender) : '') + '</div></article>';
      }).join('');
    }
    $('sheet-alerts-title').textContent = al.length ? 'Alerts (' + al.length + ')' : 'Alerts';
    $('alerts-body').innerHTML = html;
  }

  /* hourly: the whole 48 hours fit; a finger scrubs, the readout sits above it */
  var chart = null;
  function renderHourly(keep) {
    var s = model.state(), hs = (s.hourly || []).slice(0, 48), t = tz(s);
    $('sheet-hourly-title').textContent = hs.length ? 'Next ' + hs.length + ' hours' : 'Hourly';
    if (!hs.length) { $('hourly-body').innerHTML = '<div class="empty">' + I.gl('clock') + '<h2>No hourly forecast</h2><p>Hourly data isn’t available right now.</p></div>'; return; }
    if (ui.hourSel >= hs.length) ui.hourSel = 0;
    var html = '<div class="readout" id="readout" aria-live="polite"></div><div class="card pad"><div class="chart" id="chart" role="slider" tabindex="0" aria-label="Hour" aria-valuemin="0" aria-valuemax="' + (hs.length - 1) + '"></div></div>' +
      '<p class="sub">' + esc((s.nextPrecip && s.nextPrecip.headline) || '') + '</p><div class="card hlist" id="hlist">';
    var last = '';
    hs.forEach(function (h, i) {
      var dk = F.dayKey(h.time, t);
      if (dk !== last) { last = dk; html += '<div class="hday" role="heading" aria-level="3">' + esc(i === 0 ? 'Today' : F.weekday(h.time, t)) + '</div>'; }
      html += '<button class="hrow" data-h="' + i + '" aria-expanded="false" aria-label="' + esc(hourSpoken(h, i, t)) + '"><span class="h-t">' + (i === 0 ? 'Now' : esc(F.hour(h.time, t))) + '</span>' + I.wx(h.icon, h.isDay) +
        '<span class="h-c">' + esc(h.condition) + '</span><span class="h-p">' + (h.precipProb != null && h.precipProb >= 10 ? h.precipProb + '%' : '') + '</span><span class="h-v">' + F.deg(h.temp) + '</span></button>' +
        '<div class="hmore"><span>Feels like <b>' + F.deg(h.feelsLike) + '</b></span><span>Precipitation <b>' + (h.precipProb == null ? '–' : h.precipProb + '%') + '</b>' + (h.precipAmount ? ' · <b>' + h.precipAmount.toFixed(2) + '″</b>' : '') + '</span>' +
        '<span>Wind <b>' + (h.windSpeed == null ? '–' : h.windSpeed + ' mph ' + esc(h.windDir || '')) + '</b></span><span>Humidity <b>' + (h.humidity == null ? '–' : h.humidity + '%') + '</b></span></div>';
    });
    html += '</div>';
    var body = $('hourly-body'), top = body.scrollTop;
    body.innerHTML = html;
    if (keep) body.scrollTop = top;
    if ($('sheet-hourly').open) drawChart();
  }
  function hourSpoken(h, i, t) {
    return (i === 0 ? 'Now' : F.weekday(h.time, t) + ' ' + F.hour(h.time, t)) + ', ' + F.whole(h.temp) + ' degrees, ' + h.condition + (h.precipProb != null ? ', ' + h.precipProb + ' percent chance of precipitation' : '');
  }
  function drawChart() {
    var el = $('chart');
    if (!el) return;
    var s = model.state(), hs = (s.hourly || []).slice(0, 48), t = tz(s);
    var W = Math.max(260, Math.floor(el.clientWidth || 320)), n = hs.length;
    var L = 30, R = 8, top = 22, tH = 132, gap = 26, pH = 48, axis = 20, H = top + tH + gap + pH + axis;
    var step = (W - L - R) / n, x = function (i) { return L + (i + 0.5) * step; };
    var temps = hs.map(function (h) { return h.temp; });
    var mn = Math.min.apply(null, temps), mx = Math.max.apply(null, temps);
    var tick = mx - mn > 28 ? 10 : 5, y0 = Math.floor((mn - 2) / tick) * tick, y1 = Math.ceil((mx + 2) / tick) * tick;
    if (y1 - y0 < tick * 2) y1 += tick;
    while ((y1 - mx) / (y1 - y0) * tH < 20) y1 += tick;
    var ty = function (v) { return top + tH - ((v - y0) / (y1 - y0)) * tH; };
    var pTop = top + tH + gap, pBase = pTop + pH;
    var sv = '<svg viewBox="0 0 ' + W + ' ' + H + '" aria-hidden="true"><defs><linearGradient id="c-temp" gradientUnits="userSpaceOnUse" x1="0" y1="' + ty(y1) + '" x2="0" y2="' + ty(y0) + '">';
    for (var k = 0; k <= 6; k++) sv += '<stop offset="' + (k / 6).toFixed(3) + '" stop-color="' + tempColor(y1 - ((y1 - y0) * k) / 6) + '"/>';
    sv += '</linearGradient><linearGradient id="c-pop" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#8fd0ff"/><stop offset="1" stop-color="#3f97f5"/></linearGradient></defs>';
    var i, run = -1;
    for (i = 0; i <= n; i++) {
      var night = i < n && !hs[i].isDay;
      if (night && run < 0) run = i;
      if (!night && run >= 0) { sv += '<rect class="c-night" x="' + (L + run * step).toFixed(1) + '" y="' + top + '" width="' + ((i - run) * step).toFixed(1) + '" height="' + (pBase - top) + '" rx="3"/>'; run = -1; }
    }
    var lastDay = '';
    for (i = 0; i < n; i++) {
      var dk = F.dayKey(hs[i].time, t);
      if (dk === lastDay) continue;
      lastDay = dk;
      var bx = L + i * step;
      if (i > 0) sv += '<line class="c-mid" x1="' + bx.toFixed(1) + '" y1="' + (top - 14) + '" x2="' + bx.toFixed(1) + '" y2="' + pBase + '"/>';
      var name = i === 0 ? 'Today' : F.weekday(hs[i].time, t);
      if (bx + 40 < W) sv += '<text class="c-day" x="' + (bx + (i > 0 ? 4 : 0)).toFixed(1) + '" y="' + (top - 8) + '">' + esc(name) + '</text>';
    }
    for (var v = y0; v <= y1 + 0.01; v += tick) sv += '<line class="' + (v === y0 ? 'c-base' : 'c-grid') + '" x1="' + L + '" x2="' + (W - R) + '" y1="' + ty(v).toFixed(1) + '" y2="' + ty(v).toFixed(1) + '"/><text x="' + (L - 5) + '" y="' + (ty(v) + 3.5).toFixed(1) + '" text-anchor="end">' + v + '°</text>';
    var pts = hs.map(function (h, j) { return [x(j), ty(h.temp)]; });
    var d = 'M' + pts.map(function (p) { return p[0].toFixed(1) + ' ' + p[1].toFixed(1); }).join('L');
    sv += '<path d="' + d + '" fill="none" stroke="url(#c-temp)" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>';
    sv += '<line class="c-base" x1="' + L + '" x2="' + (W - R) + '" y1="' + pBase + '" y2="' + pBase + '"/><text x="' + (L - 5) + '" y="' + (pTop + 8) + '" text-anchor="end">%</text>';
    var bw = Math.max(1.5, step - 1.5);
    hs.forEach(function (h, j) {
      var p = h.precipProb || 0;
      if (p <= 0) return;
      var bh = Math.max(2, (p / 100) * pH);
      sv += '<rect x="' + (x(j) - bw / 2).toFixed(1) + '" y="' + (pBase - bh).toFixed(1) + '" width="' + bw.toFixed(1) + '" height="' + bh.toFixed(1) + '" rx="1" fill="url(#c-pop)" opacity="' + (0.45 + 0.55 * p / 100).toFixed(2) + '"/>';
    });
    for (i = 0; i < n; i++) {
      var hn = F.hourNum(hs[i].time, t);
      if (hn % 6 !== 0 || x(i) < L + 12 || x(i) > W - R - 12) continue;
      sv += '<text x="' + x(i).toFixed(1) + '" y="' + (pBase + 15) + '" text-anchor="middle">' + esc(F.hour(hs[i].time, t)) + '</text>';
    }
    sv += '<g id="c-sel"><line class="c-cross" id="c-line" y1="' + top + '" y2="' + pBase + '"/><circle id="c-dot" r="5" fill="#fff" stroke="rgba(18,22,30,.9)" stroke-width="2"/></g></svg>';
    el.innerHTML = sv;
    chart = { L: L, step: step, n: n, pts: pts, W: W };
    selectHour(ui.hourSel, false);
  }
  function selectHour(i, fromList) {
    var s = model.state(), hs = (s.hourly || []).slice(0, 48), t = tz(s);
    if (!chart || !hs[i]) return;
    ui.hourSel = i;
    var h = hs[i], p = chart.pts[i];
    var line = $('c-line'), dot = $('c-dot');
    if (line) { line.setAttribute('x1', p[0]); line.setAttribute('x2', p[0]); dot.setAttribute('cx', p[0]); dot.setAttribute('cy', p[1]); }
    $('readout').innerHTML = I.wx(h.icon, h.isDay) + '<div><div class="ro-t">' + esc(i === 0 ? 'Now' : F.weekday(h.time, t) + ' ' + F.hour(h.time, t)) + '</div><div class="ro-s">' + esc(h.condition) +
      (h.precipProb != null ? ' · ' + h.precipProb + '% precip' : '') + (h.windSpeed != null ? ' · ' + h.windSpeed + ' mph' : '') + '</div></div><div class="ro-v">' + F.deg(h.temp) + '</div>';
    var c = $('chart');
    c.setAttribute('aria-valuenow', i);
    c.setAttribute('aria-valuetext', hourSpoken(h, i, t));
    Array.prototype.forEach.call(document.querySelectorAll('.hrow.is-sel'), function (r) { r.classList.remove('is-sel'); });
    var row = document.querySelector('.hrow[data-h="' + i + '"]');
    if (row) row.classList.add('is-sel');
  }
  $('hourly-body').addEventListener('pointerdown', function (e) {
    var c = e.target.closest('#chart');
    if (!c || !chart) return;
    var move = function (ev) {
      var box = c.getBoundingClientRect();
      var scale = chart.W / box.width;
      var i = Math.max(0, Math.min(chart.n - 1, Math.floor(((ev.clientX - box.left) * scale - chart.L) / chart.step)));
      if (i !== ui.hourSel) selectHour(i);
    };
    move(e);
    try { c.setPointerCapture(e.pointerId); } catch (err) { /* fine */ }
    var up = function () { c.removeEventListener('pointermove', move); c.removeEventListener('pointerup', up); c.removeEventListener('pointercancel', up); };
    c.addEventListener('pointermove', move); c.addEventListener('pointerup', up); c.addEventListener('pointercancel', up);
  });
  $('hourly-body').addEventListener('keydown', function (e) {
    if (e.target.id !== 'chart' || !chart) return;
    var i = ui.hourSel;
    if (e.key === 'ArrowRight' || e.key === 'ArrowUp') i++; else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') i--; else return;
    e.preventDefault();
    selectHour(Math.max(0, Math.min(chart.n - 1, i)));
  });
  $('hourly-body').addEventListener('click', function (e) {
    var r = e.target.closest('.hrow');
    if (!r) return;
    var open = r.getAttribute('aria-expanded') !== 'true';
    r.setAttribute('aria-expanded', open);
    selectHour(Number(r.dataset.h), true);
  });
  window.addEventListener('resize', function () { if ($('sheet-hourly').open) drawChart(); });

  /* places */
  function renderPlaces() {
    var pl = model.places(), s = model.state();
    var many = pl.locations.length > 1;
    $('place-list').innerHTML = pl.locations.map(function (l) {
      var on = l.zip === pl.activeZip;
      return '<div class="prow"><button class="ppick" role="radio" aria-checked="' + on + '" data-zip="' + esc(l.zip) + '"><span class="radio"></span><span><div class="pname">' + esc(F.place(l)) + '</div><div class="pzip">' + esc(l.zip) + '</div></span></button>' +
        (on ? '<span class="ptag">Showing</span>' : '') +
        (many && !pl.transient ? '<button class="pdel" data-del="' + esc(l.zip) + '" aria-label="Remove ' + esc(F.place(l)) + '">' + I.gl('trash') + '</button>' : '') + '</div>';
    }).join('');
    $('zip-form').hidden = !!pl.transient;
    renderWidgetCard(s);
    var src = s.sources || {}, known = !!s.updatedAt, c = s.status === 'ok' && !s.stale && s.current;
    var dot = function (on) { return '<i class="' + (known ? (on ? 'is-on' : 'is-off') : '') + '"></i>'; };
    var where = !c ? '' : c.station ? 'Now measured at ' + c.station.name + ', ' + away(c.station.miles) + '.' : 'No official station close by has a recent report right now.';
    $('sources').innerHTML =
      '<div class="src">' + dot(src.nws) + 'National Weather Service<span>' + (known ? (src.nws ? (src.alerts === false ? 'Alerts not checked' : 'Connected') : 'No response') : '') + '</span></div>' +
      '<div class="src">' + dot(src.openMeteo) + 'Open-Meteo<span>' + (known ? (src.openMeteo ? 'Connected' : 'No response') : '') + '</span></div>' +
      (where ? '<p class="src-note">' + esc(where) + '</p>' : '') +
      '<p class="src-note">Forecasts, alerts and station readings from the National Weather Service (weather.gov); sky, rain timing, UV and sun times from Open-Meteo (open-meteo.com, CC BY 4.0); ZIP codes from Zippopotam.us. WeathaDock is not affiliated with any of them.</p>';
    var vv = window.visualViewport;
    $('about').innerHTML = '<p><b>WeathaDock</b> for iPhone, build ' + esc(VERSION) + '.</p><p class="sub">Places and forecasts stay on this iPhone. No account, no tracking.</p>' +
      '<p class="diag">' + esc([standalone ? 'Home Screen app' : 'Safari', 'top inset ' + topInset() + ' pt', 'view ' + innerWidth + '×' + innerHeight + (vv ? ' (' + Math.round(vv.height) + ')' : ''), 'screen ' + screen.width + '×' + screen.height, 'text ' + getComputedStyle(document.documentElement).fontSize].join(' · ')) + '</p>';
  }
  function topInset() {
    var d = document.createElement('div');
    d.style.cssText = 'position:fixed;visibility:hidden;padding-top:env(safe-area-inset-top,0px)';
    document.body.appendChild(d);
    var v = Math.round(parseFloat(getComputedStyle(d).paddingTop) || 0);
    d.remove();
    return v;
  }
  function away(miles) { var n = Math.round(miles); return n < 1 ? 'less than a mile away' : n === 1 ? '1 mile away' : n + ' miles away'; }
  $('place-list').addEventListener('click', function (e) {
    var del = e.target.closest('[data-del]');
    if (del) { model.removeLocation(del.dataset.del); renderPlaces(); return; }
    var p = e.target.closest('.ppick');
    if (p) { model.setActive(p.dataset.zip); scrollToActive(false); renderPlaces(); closeSheet($('sheet-places')); }
  });

  /* ZIP entry: the same steps and words as the Windows setup */
  function zipForm(form, input, btn, msg, onAdded) {
    var token = 0, timer = null, busy = false;
    var HINT = msg.textContent;
    function set(kind, text) { msg.className = 'zip-msg' + (kind ? ' is-' + kind : ''); msg.textContent = text; }
    function digits() { return input.value.replace(/\D/g, '').slice(0, 5); }
    input.addEventListener('input', function () {
      var v = digits();
      if (v !== input.value) input.value = v;
      clearTimeout(timer);
      var my = ++token;
      /* the button (and the keyboard's Go) work as soon as there are five digits */
      btn.disabled = busy || v.length !== 5;
      if (!v) return set('', HINT);
      if (v.length < 5) return set('', (5 - v.length) + ' more digit' + (v.length === 4 ? '' : 's'));
      set('', 'Finding ' + v + '…');
      timer = setTimeout(function () {
        model.lookupZip(v).then(function (r) {
          if (my !== token || busy) return;
          set(r.ok ? 'good' : 'bad', r.ok ? F.place(r) : r.error);
        });
      }, 250);
    });
    form.addEventListener('submit', function (e) {
      e.preventDefault();
      var v = digits();
      if (busy) return;
      if (v.length !== 5) { set('bad', 'Enter a 5-digit US ZIP code.'); return; }
      clearTimeout(timer);
      ++token;
      busy = true; btn.disabled = true;
      set('', 'Adding ' + v + '…');
      model.addLocation(v).then(function (r) {
        busy = false;
        if (!r.ok) { set('bad', r.error); btn.disabled = digits().length !== 5; return; }
        input.value = ''; set('', HINT); input.blur();
        /* iOS can leave the page scrolled after the keyboard goes away */
        window.scrollTo(0, 0);
        onAdded && onAdded(r.place);
      });
    });
  }
  zipForm($('zip-form'), $('zip-in'), $('zip-add'), $('zip-msg'), function () { scrollToActive(true); renderPlaces(); });

  /* widgets: a Scriptable script with this place in it */
  function renderWidgetCard(s) {
    var pl = model.places(), loc = s.location || pl.locations[0];
    var card = $('widget-card');
    if (!loc) { card.innerHTML = '<p class="sub">Add a place first.</p>'; return; }
    card.innerHTML = '<p class="sub">Home Screen and Lock Screen widgets come from <b>Scriptable</b>, a free app from the App Store. Its widgets also send a notification when a new alert is issued for ' + esc(F.place(loc)) + '. iOS decides when widgets refresh, usually every 15 to 60 minutes, so a notice can be late; Emergency Alerts still bring the most dangerous warnings at once.</p>' +
      '<ol class="wg-steps"><li>Install <b>Scriptable</b> from the App Store.</li><li>Tap <b>Add to Scriptable</b> below and choose Scriptable (or tap <b>Copy script</b>, open Scriptable, tap +, and paste).</li><li>Run it once in Scriptable, then add a Scriptable widget and pick <b>WeathaDock</b> as its script. For another place, type its ZIP code as the widget’s Parameter.</li></ol>' +
      '<div class="wg-btns"><button class="btn is-primary" id="wg-share">' + I.gl('download') + 'Add to Scriptable</button><button class="btn" id="wg-copy">Copy script</button></div><p class="wg-msg" id="wg-msg" aria-live="polite"></p>';
    /* built before the tap: iOS only shares from a tap handler that hasn't awaited anything */
    var file = WD.widgetFile(loc.zip, location.href.replace(/[#?].*$/, '').replace(/[^/]*$/, ''));
    $('wg-share').onclick = function () {
      var blob = new Blob([file.scriptable], { type: 'application/octet-stream' });
      var f = typeof File !== 'undefined' ? new File([blob], 'WeathaDock.scriptable', { type: 'application/octet-stream' }) : null;
      if (f && navigator.canShare && navigator.canShare({ files: [f] })) {
        navigator.share({ files: [f], title: 'WeathaDock widget' }).catch(function () { /* cancelled */ });
      } else {
        var a = document.createElement('a');
        a.href = URL.createObjectURL(blob); a.download = 'WeathaDock.scriptable';
        document.body.appendChild(a); a.click(); a.remove();
        setTimeout(function () { URL.revokeObjectURL(a.href); }, 5000);
      }
    };
    $('wg-copy').onclick = function () {
      var done = function () { $('wg-msg').textContent = 'Copied. Open Scriptable, tap +, paste, and name it WeathaDock.'; };
      if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(file.script).then(done, function () { $('wg-msg').textContent = 'Couldn’t copy. Use Add to Scriptable instead.'; });
    };
  }

  /* ---------------------------------------------------------------- first run */
  function renderWelcome() {
    var el = $('welcome');
    var logo = '<img class="logo" src="icons/icon-192.png" alt="">';
    var install = !standalone && !store.load('skipInstall');
    if (install) {
      el.innerHTML = '<div class="empty welcome">' + logo + '<h1>WeathaDock</h1>' +
        '<p>Add it to your Home Screen first, so it opens full screen and keeps your places:</p>' +
        '<ol class="steps"><li>Tap the <b>Share</b> button in Safari.</li><li>Choose <b>Add to Home Screen</b>, then <b>Add</b>.</li><li>Open <b>WeathaDock</b> from your Home Screen.</li></ol>' +
        '<button class="link-btn" id="skip-install">Use it in Safari instead</button></div>';
      $('skip-install').onclick = function () { store.save('skipInstall', true); renderWelcome(); };
      return;
    }
    el.innerHTML = '<div class="empty welcome">' + logo + '<h1>WeathaDock</h1><p>Current conditions, rain timing to the quarter hour, and official National Weather Service alerts.</p>' +
      '<form class="card zip-form" id="w-form" autocomplete="off" novalidate><label class="zip-label" for="w-zip">Your ZIP code</label><div class="zip-row">' +
      '<input id="w-zip" class="zip-in" type="text" inputmode="numeric" pattern="[0-9]*" maxlength="5" autocomplete="postal-code" enterkeyhint="go" placeholder="ZIP code" aria-describedby="w-msg">' +
      '<button class="btn is-primary" id="w-add" type="submit" disabled>Start</button></div><p class="zip-msg" id="w-msg" aria-live="polite">A 5-digit US ZIP code.</p></form></div>';
    zipForm($('w-form'), $('w-zip'), $('w-add'), $('w-msg'), function () { model.start(); });
  }

  /* ---------------------------------------------------------------- life cycle */
  function onShow() {
    if (!model) return;
    if (document.visibilityState === 'visible') { model.start(); renderAll(); updateApp(); }
    else model.stop();
  }
  document.addEventListener('visibilitychange', onShow);
  window.addEventListener('pageshow', function (e) { if (e.persisted) onShow(); });
  window.addEventListener('online', function () { if (model && document.visibilityState === 'visible') model.wake(); });
  window.addEventListener('hashchange', function () { var h = readHash(); if (h.view && h.view !== 'overview') openSheet(h.view); });

  /* text size: rows restack when the phone's text is large */
  function sizeClass() {
    var px = parseFloat(getComputedStyle(document.documentElement).fontSize) || 17;
    document.documentElement.classList.toggle('is-big', px >= 23 || innerWidth / px < 20);
  }
  sizeClass();
  window.addEventListener('resize', sizeClass);

  var reg = null;
  function updateApp() { if (reg) reg.update().catch(function () { /* offline */ }); }
  if ('serviceWorker' in navigator && location.protocol === 'https:') {
    navigator.serviceWorker.register('sw.js', { scope: './' }).then(function (r) { reg = r; }).catch(function () { /* the app works without it */ });
  }
  if (navigator.storage && navigator.storage.persist) navigator.storage.persist().catch(function () { /* fine */ });

  I.ensureDefs && I.ensureDefs();
  boot();
  window.__WD_APP__ = { model: function () { return model; }, openSheet: openSheet };
})();
