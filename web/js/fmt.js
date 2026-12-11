/* Formatting shared by the web app and the widget. Every time is shown in the PLACE's time zone,
   12-hour, as the core writes its own words ("Rain starting at 4:15 PM"), never in the phone's. */
(function (G) {
  'use strict';
  var WD = G.WD = G.WD || {};
  var cache = {};
  function fmt(tz, key, opts) {
    var k = (tz || '') + '|' + key;
    if (!cache[k]) {
      var o = {}, n;
      for (n in opts) o[n] = opts[n];
      if (tz) o.timeZone = tz;
      try { cache[k] = new Intl.DateTimeFormat('en-US', o); }
      catch (e) { delete o.timeZone; cache[k] = new Intl.DateTimeFormat('en-US', o); }
    }
    return cache[k];
  }
  function d(v) { if (v == null || v === '') return null; var t = new Date(v); return isNaN(t.getTime()) ? null : t; }
  /* "2:31 PM" */
  function time(v, tz) { var t = d(v); return t ? fmt(tz, 'time', { hour: 'numeric', minute: '2-digit', hour12: true }).format(t) : ''; }
  /* "4 PM", or "4:15 PM" when not on the hour */
  function clock(v, tz) {
    var t = d(v); if (!t) return '';
    var s = time(t, tz);
    return s.replace(':00 ', ' ');
  }
  function hour(v, tz) { var t = d(v); return t ? fmt(tz, 'hour', { hour: 'numeric', hour12: true }).format(t) : ''; }
  function hourNum(v, tz) { var t = d(v); return t ? Number(fmt(tz, 'h24', { hour: 'numeric', hourCycle: 'h23' }).format(t)) % 24 : 0; }
  function weekday(v, tz) { var t = d(v); return t ? fmt(tz, 'wd', { weekday: 'short' }).format(t) : ''; }
  function dayKey(v, tz) {
    var t = d(v); if (!t) return '';
    var p = fmt(tz, 'dk', { year: 'numeric', month: '2-digit', day: '2-digit' }).formatToParts(t), o = {};
    for (var i = 0; i < p.length; i++) o[p[i].type] = p[i].value;
    return o.year + '-' + o.month + '-' + o.day;
  }
  /* "Thu 6 AM" when not on the day of `now`, else "6 AM" (all in the place's zone) */
  function when(v, tz, now) {
    if (!v) return '';
    return (dayKey(v, tz) === dayKey(now, tz) ? '' : weekday(v, tz) + ' ') + clock(v, tz);
  }
  /* "2026-11-18" (a calendar date) -> "Wed", "Nov 18" */
  function dateOnly(s) { var m = /^(\d{4})-(\d{2})-(\d{2})/.exec(s || ''); return m ? new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], 12)) : null; }
  function dateWeekday(s, long) { var t = dateOnly(s); return t ? fmt('UTC', long ? 'dwl' : 'dw', { weekday: long ? 'long' : 'short' }).format(t) : ''; }
  function dateLabel(s) { var t = dateOnly(s); return t ? fmt('UTC', 'dl', { month: 'short', day: 'numeric' }).format(t) : ''; }
  /* whole degrees with a true minus sign */
  function whole(v) { return String(Math.round(v)).replace('-', '−'); }
  function deg(v) { return v == null || isNaN(v) ? '–' : whole(v) + '°'; }
  function kindWord(kind) { return { rain: 'Rain', snow: 'Snow', mix: 'Wintry mix', storm: 'Storms' }[kind] || ''; }
  var SEV = { Extreme: 4, Severe: 3, Moderate: 2, Minor: 1, Unknown: 0 };
  function sev(a) { return a && Object.prototype.hasOwnProperty.call(SEV, a.severity) ? a.severity : 'Unknown'; }
  function sevRank(a) { return SEV[sev(a)]; }
  /* What a short surface says for an alert: a statement's topic, else its name. */
  function alertName(a) { return (a && (a.topic || a.event)) || 'Weather alert'; }
  /* "Until 6 AM", "From Thu 6 PM until 10 PM", "In effect now": an alert ends at `ends`, never
     at `expires` (UI contract, revision 7). */
  function alertTiming(a, tz, now) {
    var n = d(now) || new Date();
    var onset = d(a && a.onset), ends = d(a && a.ends);
    if (onset && onset.getTime() <= n.getTime() + 10 * 60000) onset = null;
    if (ends && ends.getTime() <= n.getTime()) ends = null;
    if (onset && ends) return 'From ' + when(onset, tz, n) + ' until ' + when(ends, tz, n);
    if (onset) return 'From ' + when(onset, tz, n);
    if (ends) return 'Until ' + when(ends, tz, n);
    return 'In effect now';
  }
  /* The rain heads-up for surfaces that cannot update as time passes (widgets): clock times only,
     never "in 25 min", which would be wrong a few minutes later. */
  function rainAt(np, tz) {
    if (!np || !np.kind) return '';
    var w = kindWord(np.kind);
    if (np.isNow) return np.endsAt ? w + ' until ' + clock(np.endsAt, tz) : w + ' now';
    if (np.chance != null) return np.startsAt ? w + ' likely around ' + hour(np.startsAt, tz) + ' (' + np.chance + '%)' : w + ' likely';
    return np.startsAt ? w + ' at ' + clock(np.startsAt, tz) : w + ' soon';
  }
  /* The same, for the app, which updates every 20 seconds: minute counts are fine there. */
  function rainSoon(np, tz) {
    if (!np || !np.kind) return '';
    if (!np.isNow && np.chance == null && np.minutesUntil != null && np.minutesUntil <= 90) return kindWord(np.kind) + ' in ' + Math.max(1, Math.round(np.minutesUntil)) + ' min';
    return rainAt(np, tz);
  }
  function place(loc) { return loc ? [loc.city, loc.state].filter(Boolean).join(', ') : ''; }
  WD.fmt = {
    time: time, clock: clock, hour: hour, hourNum: hourNum, weekday: weekday, dayKey: dayKey, when: when,
    dateWeekday: dateWeekday, dateLabel: dateLabel, whole: whole, deg: deg, kindWord: kindWord,
    sev: sev, sevRank: sevRank, alertName: alertName, alertTiming: alertTiming, rainAt: rainAt, rainSoon: rainSoon, place: place
  };
})(typeof globalThis !== 'undefined' ? globalThis : this);
