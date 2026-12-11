/* WeathaDock widgets for Scriptable (Home Screen: small, medium, large; Lock Screen: circular,
   rectangular, inline). Downloaded and run by the small WeathaDock script the web app hands over
   (WeathaDock.js), so it updates itself. The weather rules are the Windows app's own (WD.core).
   A widget is a picture iOS keeps for a while, so it never says anything that goes wrong as time
   passes: clock times only ("Rain at 3:45 PM"), never "in 25 min", and every family but the
   one-line one shows when its data is from. */
(function (G) {
  'use strict';
  var WD = G.WD = G.WD || {};
  var F = WD.fmt;
  var MIN = 60000;
  var FRESH_MS = 10 * MIN;          /* widgets on the same place share one fetch this long */
  var NEXT_MS = 15 * MIN;           /* ask iOS to run again after this (it decides) */
  var STALE_MS = 20 * MIN;          /* two refresh intervals without news: say "Offline" */

  var SYMBOL = {
    clear: ['sun.max.fill', 'moon.stars.fill'], 'mostly-clear': ['sun.max.fill', 'moon.fill'], 'partly-cloudy': ['cloud.sun.fill', 'cloud.moon.fill'],
    cloudy: ['cloud.fill', 'cloud.fill'], fog: ['cloud.fog.fill', 'cloud.fog.fill'], drizzle: ['cloud.drizzle.fill', 'cloud.drizzle.fill'],
    rain: ['cloud.rain.fill', 'cloud.rain.fill'], 'heavy-rain': ['cloud.heavyrain.fill', 'cloud.heavyrain.fill'], thunderstorm: ['cloud.bolt.rain.fill', 'cloud.bolt.rain.fill'],
    snow: ['cloud.snow.fill', 'cloud.snow.fill'], sleet: ['cloud.sleet.fill', 'cloud.sleet.fill'], wind: ['wind', 'wind']
  };
  var TINT = { clear: ['#FFC94A', '#DCE3FF'], 'mostly-clear': ['#FFC94A', '#DCE3FF'], 'partly-cloudy': ['#FFFFFF', '#FFFFFF'], cloudy: ['#E4EAF4', '#C9D2E3'], fog: ['#D5DCE6', '#C2CAD6'],
    drizzle: ['#9BD6FF', '#9BD6FF'], rain: ['#7CC0FF', '#7CC0FF'], 'heavy-rain': ['#5CB6FF', '#5CB6FF'], thunderstorm: ['#FFD866', '#FFD866'], snow: ['#FFFFFF', '#FFFFFF'], sleet: ['#C9D7F5', '#C9D7F5'], wind: ['#FFFFFF', '#FFFFFF'] };
  var SKY = {
    'day-clear': ['#1d5fa6', '#13294a'], 'day-cloud': ['#3a5372', '#1a2537'], 'day-fog': ['#4b5a6b', '#1e2632'], 'day-rain': ['#2e4a68', '#162336'],
    'day-storm': ['#34344f', '#181a29'], 'day-snow': ['#4a6584', '#1d2b3f'], 'night-clear': ['#0f1d3d', '#0c1222'], 'night-cloud': ['#1c2533', '#11161f'],
    'night-fog': ['#252c36', '#13181f'], 'night-rain': ['#14233a', '#0e1522'], 'night-storm': ['#1d1b33', '#12121e'], 'night-snow': ['#1e2c42', '#111824']
  };
  var SEV = { Extreme: '#ff4f6d', Severe: '#ff7a45', Moderate: '#ffb638', Minor: '#f0d74e', Unknown: '#9db0c9' };
  var RAIN = '#7cc0ff';

  /* ---------------------------------------------------------------- the platform */
  function makeIo(fm, dir) {
    return {
      now: function () { return Date.now(); },
      sleep: function (ms) { return new Promise(function (r) { Timer.schedule(ms, false, r); }); },
      load: function (k) { var p = fm.joinPath(dir, k + '.json'); try { return fm.fileExists(p) ? JSON.parse(fm.readString(p)) : null; } catch (e) { return null; } },
      save: function (k, v) { writeAtomic(fm, fm.joinPath(dir, k + '.json'), JSON.stringify(v)); },
      get: function (url, accept, ms) {
        var r = new Request(url);
        r.headers = { Accept: accept, 'User-Agent': 'WeathaDock/1.0 (weather widget)' };
        r.timeoutInterval = Math.max(1, Math.round(ms / 1000));
        return r.loadString().then(function (text) {
          var status = (r.response && r.response.statusCode) || 0;
          var json = null;
          try { json = JSON.parse(text); } catch (e) { json = null; }
          return { status: status, json: json };
        });
      }
    };
  }
  function writeAtomic(fm, path, text) {
    var tmp = path + '.tmp';
    fm.writeString(tmp, text);
    if (fm.fileExists(path)) fm.remove(path);
    fm.move(tmp, path);
  }

  /* ---------------------------------------------------------------- one run */
  async function run(ctx) {
    var fm = ctx.fm, dir = ctx.dir, site = ctx.site;
    var io = makeIo(fm, dir);
    var core = WD.core.call;
    var param = String((ctx.args && ctx.args.widgetParameter) || '').trim();
    var zip = /^\d{5}$/.test(param) ? param : ctx.zip;
    var family = (ctx.config && ctx.config.widgetFamily) || 'medium';
    var inApp = !!(ctx.config && ctx.config.runsInApp);
    if (!/^\d{5}$/.test(zip || '')) return finish(ctx, message(family, 'Type a 5-digit ZIP code as this widget’s Parameter.', site), null, inApp);

    var key = 'place-' + zip;
    var saved = io.load(key) || {};
    var now = io.now();
    var fetched = saved.fetchedAt || 0;
    var fresh = saved.state && now - fetched >= 0 && now - fetched < FRESH_MS && !inApp;
    var failure = null, fetchedNow = false;

    if (!fresh) {
      var net = WD.Net(io);
      try {
        var place = saved.place;
        if (!place) {
          var found = await net.lookupZip(zip);
          if (!found.ok) throw new Error(found.error);
          place = { zip: found.zip, city: found.city, state: found.state, lat: found.lat, lon: found.lon };
        }
        var st = await withDeadline(io, 20000, net.fetchWeather(place, saved.state || null));
        saved = { place: place, state: st, fetchedAt: io.now(), failedAt: null };
        fetchedNow = true;
      } catch (e) {
        failure = (e && e.message) || net.FAILED;
        saved.failedAt = io.now();
      }
      io.save(key, saved);
    }

    if (!saved.state) return finish(ctx, message(family, failure || 'Couldn’t get the forecast.', site), null, inApp);
    var s = core('advance', { state: saved.state, now: io.now() }) || saved.state;
    var stale = !!saved.failedAt && io.now() - (Date.parse(s.updatedAt) || 0) >= STALE_MS;
    if (fetchedNow) announce(core, io, s, zip, site);
    if (inApp) await welcome(s, zip, failure);
    var w = draw(family, s, { stale: stale, zip: zip, site: site });
    w.refreshAfterDate = new Date(nextRun(s, io.now()));
    return finish(ctx, w, s, inApp);
  }

  function withDeadline(io, ms, p) {
    return new Promise(function (resolve, reject) {
      var done = false;
      io.sleep(ms).then(function () { if (!done) { done = true; reject(new Error('The weather services took too long to answer.')); } });
      p.then(function (v) { if (!done) { done = true; resolve(v); } }, function (e) { if (!done) { done = true; reject(e); } });
    });
  }

  /* when to ask iOS for the next run: soon, and at the next change the widget would otherwise miss */
  function nextRun(s, now) {
    var t = now + NEXT_MS;
    var np = s.nextPrecip || {};
    [np.startsAt, np.endsAt].concat((s.alerts || []).map(function (a) { return a.ends; }), (s.alerts || []).map(function (a) { return a.onset; })).forEach(function (iso) {
      var x = Date.parse(iso);
      if (x > now + 5 * MIN && x < t) t = x;
    });
    return Math.max(now + 5 * MIN, t);
  }

  async function finish(ctx, w, s, inApp) {
    if (inApp) {
      await w.presentMedium();
    } else Script.setWidget(w);
    Script.complete();
    return w;
  }

  /* ---------------------------------------------------------------- alerts -> notifications */
  function announce(core, io, s, zip, site) {
    if (!s.alerts || (s.sources && s.sources.alerts === false)) return;
    var seen = io.load('seen') || [];
    var r = core('alerts_to_announce', { alerts: s.alerts, seen: seen, limit: 3 });
    /* schedule first, then save: a repeat is better than a miss */
    r.news.forEach(function (a) {
      var t = core('alert_notice', { alert: a, place: F.place(s.location), now: io.now(), offset: s.utcOffset, timeZone: (s.location && s.location.timeZone) || '' });
      var n = new Notification();
      n.identifier = 'wd-' + a.id;
      n.threadIdentifier = 'wd-' + zip;
      n.title = t.title;
      n.body = t.body;
      n.openURL = site + '#z=' + zip + '&v=alerts';
      n.sound = a.severity === 'Extreme' || a.severity === 'Severe' ? 'failure' : 'default';
      n.schedule();
    });
    io.save('seen', r.record);
  }

  async function welcome(s, zip, failure) {
    var a = new Alert();
    var where = F.place(s.location);
    a.title = 'WeathaDock is ready';
    a.message = (failure ? 'Showing the last forecast: ' + failure + '\n\n' : '') +
      'Add a Scriptable widget to your Home Screen or Lock Screen, long-press it, choose Edit Widget, and pick WeathaDock as the script.\n\n' +
      'It shows ' + where + '. For another place, type its ZIP code as the widget’s Parameter.\n\n' +
      'New National Weather Service alerts arrive as notifications when iOS refreshes the widget.';
    a.addAction('Show preview');
    await a.presentAlert();
    /* asks for permission to notify, in the app where iOS can ask */
    var n = new Notification();
    n.identifier = 'wd-ready-' + zip;
    n.title = 'Alerts on for ' + where;
    n.body = 'You’ll get a notification here when the National Weather Service issues an alert.';
    n.schedule();
  }

  /* ---------------------------------------------------------------- drawing */
  function col(hex, a) { return new Color(hex, a == null ? 1 : a); }
  var WHITE = '#FFFFFF';
  function txt(stack, text, size, weight, color, opts) {
    var t = stack.addText(String(text));
    t.font = weight === 'bold' ? Font.boldSystemFont(size) : weight === 'semibold' ? Font.semiboldSystemFont(size) : weight === 'medium' ? Font.mediumSystemFont(size) : weight === 'light' ? Font.lightSystemFont(size) : Font.systemFont(size);
    t.textColor = col(color || WHITE, opts && opts.alpha);
    t.lineLimit = (opts && opts.lines) || 1;
    if (opts && opts.min) t.minimumScaleFactor = opts.min;
    if (opts && opts.right) t.rightAlignText();
    if (opts && opts.center) t.centerAlignText();
    return t;
  }
  function sym(stack, key, isDay, size, tint) {
    var names = SYMBOL[key] || SYMBOL.cloudy;
    var s = SFSymbol.named(names[isDay === false ? 1 : 0]);
    s.applyFont(Font.systemFont(size));
    var img = stack.addImage(s.image);
    img.imageSize = new Size(size, size);
    if (tint !== false) img.tintColor = col(tint || (TINT[key] || TINT.cloudy)[isDay === false ? 1 : 0]);
    return img;
  }
  function vstack(p) { var s = p.addStack(); s.layoutVertically(); return s; }
  function hstack(p) { var s = p.addStack(); s.layoutHorizontally(); return s; }

  function skyKey(s) {
    var c = s.current || {};
    var fam = { clear: 'clear', 'mostly-clear': 'clear', 'partly-cloudy': 'cloud', cloudy: 'cloud', fog: 'fog', wind: 'cloud', drizzle: 'rain', rain: 'rain', 'heavy-rain': 'rain', thunderstorm: 'storm', snow: 'snow', sleet: 'snow' }[c.icon] || 'cloud';
    return (c.isDay === false ? 'night-' : 'day-') + fam;
  }
  function background(w, s) {
    var k = SKY[skyKey(s)] || SKY['night-cloud'];
    var g = new LinearGradient();
    g.colors = [col(k[0]), col(k[1])];
    g.locations = [0, 1];
    w.backgroundGradient = g;
  }

  /* "As of 2:31 PM" or "Offline · 2:31 PM": the data's own time, which stays true */
  function stamp(s, o) { return (o.stale ? 'Offline · ' : 'As of ') + F.time(s.updatedAt, tz(s)); }
  function tz(s) { return (s.location && s.location.timeZone) || undefined; }

  /* the one line that matters most: an alert, else rain, else what it feels like */
  function priority(s) {
    var a = (s.alerts || [])[0], t = tz(s);
    if (a) return { text: F.alertName(a), sub: [a.amount, F.alertTiming(a, t, new Date())].filter(Boolean).join(' · '), color: SEV[F.sev(a)], alert: a };
    var r = F.rainAt(s.nextPrecip, t);
    if (r) return { text: r, color: RAIN };
    var c = s.current || {};
    if (c.feelsLike != null && c.temp != null && Math.round(c.feelsLike) !== Math.round(c.temp)) return { text: 'Feels like ' + F.deg(c.feelsLike), color: WHITE, quiet: true };
    return null;
  }
  function hl(s) { var d = s.today || {}; return 'H ' + F.deg(d.high) + '  L ' + F.deg(d.low); }

  function draw(family, s, o) {
    var w = new ListWidget();
    var a = (s.alerts || [])[0];
    w.url = o.site + '#z=' + o.zip + (a ? '&v=alerts' : '');
    if (family === 'accessoryInline') return inline(w, s);
    if (family === 'accessoryCircular') return circular(w, s, o);
    if (family === 'accessoryRectangular') return rectangular(w, s, o);
    background(w, s);
    if (family === 'small') return small(w, s, o);
    if (family === 'large' || family === 'extraLarge') return large(w, s, o);
    return medium(w, s, o);
  }

  function heroBlock(p, s, size) {
    var c = s.current || {};
    var row = hstack(p);
    row.centerAlignContent();
    txt(row, c.temp == null ? '–' : F.deg(c.temp), size, 'light', WHITE, { min: 0.6 });
    row.addSpacer();
    sym(row, c.icon, c.isDay, Math.round(size * 0.72));
    return row;
  }

  function small(w, s, o) {
    w.setPadding(14, 14, 12, 14);
    txt(w, (s.location && s.location.city) || '', 13, 'semibold', WHITE, { min: 0.7 });
    w.addSpacer(2);
    heroBlock(w, s, 38);
    txt(w, (s.current && s.current.condition) || '', 12, 'medium', WHITE, { min: 0.75 });
    txt(w, hl(s), 12, 'regular', WHITE, { alpha: 0.8 });
    w.addSpacer();
    var pr = priority(s);
    if (pr) txt(w, pr.text, 11, 'semibold', pr.color, { lines: 2, min: 0.8, alpha: pr.quiet ? 0.85 : 1 });
    txt(w, stamp(s, o), 10, 'regular', o.stale ? '#ffcf8a' : WHITE, { alpha: o.stale ? 1 : 0.62 });
    return w;
  }

  function hoursRow(p, s, n) {
    var t = tz(s), hs = (s.hourly || []).slice(0, n);
    var row = hstack(p);
    hs.forEach(function (h, i) {
      if (i) row.addSpacer();
      var c = vstack(row);
      c.centerAlignContent();
      c.size = new Size(36, 0);   /* "12 PM" fits; columns never push each other */
      txt(c, F.hour(h.time, t), 10, 'medium', WHITE, { alpha: 0.75, center: true, min: 0.8 });
      c.addSpacer(3);
      sym(c, h.icon, h.isDay, 18);
      c.addSpacer(3);
      txt(c, F.deg(h.temp), 12, 'semibold', WHITE, { center: true });
    });
    return row;
  }

  function medium(w, s, o) {
    w.setPadding(14, 16, 12, 16);
    var top = hstack(w);
    var left = vstack(top);
    left.size = new Size(118, 0);
    txt(left, (s.location && s.location.city) || '', 13, 'semibold', WHITE, { min: 0.7 });
    var tr = hstack(left);
    tr.centerAlignContent();
    txt(tr, s.current.temp == null ? '–' : F.deg(s.current.temp), 36, 'light', WHITE, { min: 0.6 });
    tr.addSpacer(6);
    sym(tr, s.current.icon, s.current.isDay, 24);
    txt(left, s.current.condition || '', 12, 'medium', WHITE, { min: 0.75 });
    txt(left, hl(s), 11, 'regular', WHITE, { alpha: 0.8 });
    top.addSpacer(10);
    var right = vstack(top);
    right.addSpacer(4);
    hoursRow(right, s, 5);
    w.addSpacer();
    var pr = priority(s);
    var bottom = hstack(w);
    bottom.bottomAlignContent();
    if (pr) {
      var b = vstack(bottom);
      txt(b, pr.text, 12, 'semibold', pr.color, { min: 0.8, alpha: pr.quiet ? 0.85 : 1 });
      if (pr.sub) txt(b, pr.sub, 10, 'regular', WHITE, { alpha: 0.78, min: 0.8 });
    }
    bottom.addSpacer();
    txt(bottom, stamp(s, o), 10, 'regular', o.stale ? '#ffcf8a' : WHITE, { alpha: o.stale ? 1 : 0.62, right: true });
    return w;
  }

  /* 6 hours of rain in quarter hours, as bars (meaning in shape, so tinted modes still read it) */
  function rainChart(s, width, height) {
    var steps = (s.minutely || []).slice(0, 24);
    var dc = new DrawContext();
    dc.size = new Size(width, height);
    dc.opaque = false;
    dc.respectScreenScale = true;
    var gap = 2, bw = (width - gap * (steps.length - 1)) / Math.max(1, steps.length);
    steps.forEach(function (m, i) {
      var p = Math.max(0, m.precip || 0);
      var k = p <= 0 ? 0 : Math.min(1, 0.16 + 0.84 * Math.sqrt(p / 0.1));
      var h = p > 0 ? Math.max(4, k * (height - 2)) : 2;
      var path = new Path();
      path.addRoundedRect(new Rect(i * (bw + gap), height - h, bw, h), 1.5, 1.5);
      dc.addPath(path);
      dc.setFillColor(p > 0 ? col(m.kind === 'snow' ? '#FFFFFF' : m.kind === 'mix' ? '#C9BFFF' : m.kind === 'storm' ? '#FFD866' : RAIN) : col(WHITE, 0.18));
      dc.fillPath();
    });
    return dc.getImage();
  }

  function large(w, s, o) {
    w.setPadding(16, 16, 14, 16);
    var t = tz(s);
    var head = hstack(w);
    txt(head, (s.location && s.location.city) || '', 14, 'semibold', WHITE, { min: 0.7 });
    head.addSpacer();
    txt(head, stamp(s, o), 11, 'regular', o.stale ? '#ffcf8a' : WHITE, { alpha: o.stale ? 1 : 0.62 });
    w.addSpacer(4);
    var hero = hstack(w);
    hero.centerAlignContent();
    txt(hero, s.current.temp == null ? '–' : F.deg(s.current.temp), 44, 'light', WHITE);
    hero.addSpacer(10);
    var cond = vstack(hero);
    txt(cond, s.current.condition || '', 14, 'semibold', WHITE, { min: 0.7 });
    txt(cond, hl(s), 12, 'regular', WHITE, { alpha: 0.8 });
    hero.addSpacer();
    sym(hero, s.current.icon, s.current.isDay, 36);
    w.addSpacer(8);

    var al = s.alerts || [];
    /* as many days as the space left holds (the large widget is 382 pt tall on most iPhones) */
    var dayRows = 6;
    if (al.length) {
      var a = al[0];
      var box = vstack(w);
      box.backgroundColor = col(SEV[F.sev(a)], 0.22);
      box.cornerRadius = 10;
      box.setPadding(7, 10, 7, 10);
      var r1 = hstack(box);
      txt(r1, F.alertName(a), 13, 'bold', WHITE, { min: 0.75 });
      r1.addSpacer();
      if (al.length > 1) txt(r1, '+' + (al.length - 1), 11, 'bold', WHITE, { alpha: 0.85 });
      if (a.topic) txt(box, a.event, 11, 'medium', WHITE, { alpha: 0.85 });
      txt(box, [a.amount, F.alertTiming(a, t, new Date())].filter(Boolean).join(' · '), 11, 'regular', WHITE, { alpha: 0.9, min: 0.8 });
      w.addSpacer(8);
      dayRows = a.topic ? 4 : 5;
    }
    var np = s.nextPrecip || {};
    var wet = np.kind && (s.minutely || []).slice(0, 24).some(function (m) { return m.precip > 0; });
    if (np.kind) txt(w, F.rainAt(np, t), 12, 'semibold', RAIN, { min: 0.8 });
    if (wet) {
      w.addSpacer(4);
      var img = w.addImage(rainChart(s, 300, 30));
      img.imageSize = new Size(300, 30);
      w.addSpacer(8);
    } else {
      w.addSpacer(np.kind ? 6 : 2);
      hoursRow(w, s, 6);
      w.addSpacer(8);
    }
    var ds = (s.daily || []).slice(0, dayRows);
    var lo = Infinity, hi = -Infinity;
    ds.forEach(function (d) { if (d.low != null) lo = Math.min(lo, d.low); if (d.high != null) hi = Math.max(hi, d.high); });
    ds.forEach(function (d, i) {
      if (i) w.addSpacer(4);
      var r = hstack(w);
      r.centerAlignContent();
      var n = r.addStack(); n.size = new Size(42, 0);
      txt(n, F.dateWeekday(d.date), 13, 'semibold', WHITE);
      sym(r, d.icon, d.dayPart !== false, 18);
      r.addSpacer(6);
      var p = r.addStack(); p.size = new Size(34, 0);
      txt(p, d.precipProb != null && d.precipProb >= 20 ? d.precipProb + '%' : '', 11, 'semibold', RAIN);
      r.addSpacer();
      txt(r, F.deg(d.low), 13, 'regular', WHITE, { alpha: 0.72 });
      r.addSpacer(8);
      if (d.low != null && d.high != null && hi > lo) r.addImage(rangeBar(d, lo, hi)).imageSize = new Size(80, 6);
      r.addSpacer(8);
      var hiStack = r.addStack(); hiStack.size = new Size(32, 0);
      txt(hiStack, F.deg(d.high), 13, 'semibold', WHITE, { right: true });
    });
    w.addSpacer();
    return w;
  }
  function rangeBar(d, lo, hi) {
    var dc = new DrawContext();
    dc.size = new Size(80, 6); dc.opaque = false; dc.respectScreenScale = true;
    var bg = new Path(); bg.addRoundedRect(new Rect(0, 0, 80, 6), 3, 3); dc.addPath(bg); dc.setFillColor(col(WHITE, 0.16)); dc.fillPath();
    var x0 = ((d.low - lo) / (hi - lo)) * 80, x1 = ((d.high - lo) / (hi - lo)) * 80;
    var fg = new Path(); fg.addRoundedRect(new Rect(x0, 0, Math.max(6, x1 - x0), 6), 3, 3); dc.addPath(fg); dc.setFillColor(col('#FFC94A')); dc.fillPath();
    return dc.getImage();
  }

  /* ---------------------------------------------------------------- Lock Screen */
  function circular(w, s, o) {
    var a = (s.alerts || [])[0];
    var c = s.current || {};
    w.addAccessoryWidgetBackground = true;
    var v = vstack(w);
    v.centerAlignContent();
    if (a) {
      var tri = SFSymbol.named('exclamationmark.triangle.fill'); tri.applyFont(Font.systemFont(14));
      var im = v.addImage(tri.image); im.imageSize = new Size(14, 14); im.tintColor = col(WHITE);
    } else sym(v, c.icon, c.isDay, 14, WHITE);
    txt(v, c.temp == null ? '–' : F.deg(c.temp), 20, 'semibold', WHITE, { center: true, min: 0.6 });
    txt(v, F.time(s.updatedAt, tz(s)).replace(/ [AP]M$/, ''), 9, 'medium', WHITE, { center: true, alpha: o.stale ? 0.5 : 0.75 });
    return w;
  }

  function rectangular(w, s, o) {
    var c = s.current || {}, t = tz(s);
    var top = hstack(w);
    top.centerAlignContent();
    sym(top, c.icon, c.isDay, 14, WHITE);
    top.addSpacer(4);
    txt(top, (c.temp == null ? '–' : F.deg(c.temp)) + ' ' + (c.condition || ''), 15, 'semibold', WHITE, { min: 0.7 });
    var pr = priority(s);
    if (pr && !pr.quiet) txt(w, pr.text, 13, 'semibold', WHITE, { min: 0.75 });
    var third = pr && pr.alert ? (pr.sub || '') : hl(s);
    txt(w, third + (third ? ' · ' : '') + F.time(s.updatedAt, t), 12, 'regular', WHITE, { alpha: o.stale ? 0.5 : 0.8, min: 0.75 });
    return w;
  }

  /* one line, no room for a time: only facts that carry their own date */
  function inline(w, s) {
    var a = (s.alerts || [])[0], t = tz(s), text;
    if (a) text = F.alertName(a) + (a.amount ? ' · ' + a.amount : '');
    else if (s.nextPrecip && s.nextPrecip.kind) text = F.rainAt(s.nextPrecip, t);
    else {
      var d = (s.daily || [])[0] || {};
      text = F.dateWeekday(d.date) + ' ↑' + F.deg(d.high) + ' ↓' + F.deg(d.low);
    }
    var row = hstack(w);
    var c = s.current || {};
    var name = a ? 'exclamationmark.triangle.fill' : (SYMBOL[c.icon] || SYMBOL.cloudy)[c.isDay === false ? 1 : 0];
    var img = row.addImage(SFSymbol.named(name).image); img.imageSize = new Size(12, 12);
    txt(row, ' ' + text, 12, 'medium', WHITE);
    return w;
  }

  /* when there is nothing to show: the reason where there is room, a short word where there isn't */
  function message(family, text, site) {
    var w = new ListWidget();
    w.url = site;
    var short = /ZIP/.test(text) ? 'Set a ZIP code' : 'Can’t update';
    if (family === 'accessoryInline') { txt(w, 'WeathaDock · ' + short, 12, 'medium', WHITE); return w; }
    if (family === 'accessoryCircular') {
      w.addAccessoryWidgetBackground = true;
      var v = vstack(w); v.centerAlignContent();
      var s = SFSymbol.named('exclamationmark.icloud'); s.applyFont(Font.systemFont(18));
      var im = v.addImage(s.image); im.imageSize = new Size(20, 20); im.tintColor = col(WHITE);
      return w;
    }
    if (family === 'accessoryRectangular') {
      txt(w, 'WeathaDock', 13, 'semibold', WHITE);
      txt(w, text, 12, 'regular', WHITE, { lines: 2, min: 0.7, alpha: 0.85 });
      return w;
    }
    var g = new LinearGradient(); g.colors = [col('#1c2533'), col('#11161f')]; g.locations = [0, 1]; w.backgroundGradient = g; w.setPadding(14, 14, 14, 14);
    txt(w, 'WeathaDock', 12, 'semibold', WHITE, { alpha: 0.8 });
    w.addSpacer(4);
    txt(w, text, 12, 'regular', WHITE, { lines: family === 'small' ? 5 : 4, min: 0.7 });
    w.addSpacer();
    return w;
  }

  WD.widget = { run: run, draw: draw, nextRun: nextRun, priority: priority };
})(typeof globalThis !== 'undefined' ? globalThis : this);
