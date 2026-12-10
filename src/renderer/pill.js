/* WeathaDock taskbar pill */
(function () {
  'use strict';
  var U = window.SkyUI, I = window.SkyIcons, esc = U.esc;
  var root = document.getElementById('root');
  var state = null, last = '', dock = false, wantDock = false, room = 0, opt = { condition: true, highLow: true, hint: true, hours: 4 }, batt = null;

  function shortEvent(ev) {
    /* "Severe Thunderstorm Warning" -> "Severe T-Storm Warning"; keep the official wording otherwise */
    return String(ev || 'Alert').replace(/Thunderstorm/i, 'T-Storm');
  }

  /* "Special Weather Statement" -> "Special statement": the second line under a statement's topic */
  function kindOf(ev) {
    var w = String(ev).replace(/\s+Weather\s+/i, ' ').split(' ');
    return w.map(function (x, i) { return i ? x.toLowerCase() : x; }).join(' ');
  }

  function alertBadge(a) {
    var ic = '<i class="p-alert-ic">' + I.gl('alert') + '</i>';
    /* a statement's name says nothing about the weather, so its topic leads ("Patchy dense fog");
       how much snow, ice or rain the alert expects goes under it ("Snow 4–8 in") */
    var lead = a.topic || shortEvent(a.event);
    var sub = a.amount || (a.topic ? kindOf(a.event) : '');
    var tip = esc(a.event + (a.topic ? ': ' + a.topic : '') + (a.amount ? ' · ' + a.amount : ''));
    if (!dock) return '<span class="p-alert" data-open="alerts" title="' + tip + '">' + ic + '<span>' + esc(lead) + '</span></span>';
    if (!sub) return '<span class="p-alert" data-open="alerts" title="' + tip + '">' + ic + '<span>' + esc(lead) + '</span></span>';
    return '<span class="p-alert is-topic' + (a.amount ? ' has-amount' : '') + '" data-open="alerts" title="' + tip + '">' + ic + '<span class="d-tx"><b>' + esc(lead) + '</b><span>' + esc(sub) + '</span></span></span>';
  }

  function render() {
    var s = state;
    if (!s) return;
    var html, asOf = '', cls = dock ? 'pill is-dock' : 'pill';
    if (!s.current) {
      html = s.status === 'error'
        ? '<span class="p-muted">' + I.gl('offline') + '<span>Weather unavailable</span></span>'
        : '<span class="p-muted">' + I.gl('refresh', 'spin') + '<span>Loading…</span></span>';
    } else {
      var c = s.current, t = s.today || {}, tz = s.location && s.location.timeZone;
      /* old data (the last refresh failed) says how old it is, so it is never read as current */
      asOf = dock && s.stale && s.updatedAt ? 'As of ' + U.when(s.updatedAt, tz, new Date(U.now(s)).toISOString()) : '';
      if (asOf) cls += ' is-stale';
      html = I.wx(c.icon, c.isDay) + '<span class="p-temp">' + U.deg(c.temp) + '</span>';
      if (dock) {
        /* docked on the taskbar: room for the conditions in words and the next few hours */
        var top = opt.condition ? esc(c.condition || '') : '';
        var hl = opt.highLow && (t.high != null || t.low != null) ? 'H ' + U.deg(t.high) + ' \u00b7 L ' + U.deg(t.low) : '';
        if (asOf && (top || hl)) hl = esc(asOf);
        /* one line when only one of the two is on, so nothing floats off the center line */
        if (top && hl) html += '<span class="d-tx"><b>' + top + '</b><span>' + hl + '</span></span>';
        else if (top || hl) html += '<span class="d-tx"><b>' + (top || hl) + '</b></span>';
      } else if (t.high != null || t.low != null) html += '<span class="p-hl" title="High / low"><b>' + U.deg(t.high) + '</b><i>/</i><span>' + U.deg(t.low) + '</span></span>';
      var a = s.alerts && s.alerts[0];
      var hint = dock && (!opt.hint || asOf) ? '' : U.shortHint(s.nextPrecip, tz);
      if (a) {
        cls += ' has-alert sev-' + U.sev(a);
        html += alertBadge(a);
      } else if (hint) {
        html += '<i class="p-sep"></i><span class="p-hint k-' + s.nextPrecip.kind + '">' + I.gl(U.kindGlyph(s.nextPrecip.kind)) + '<span>' + esc(hint) + '</span></span>';
      }
      if (dock) {
        var hs = (s.hourly || []).slice(1, 1 + opt.hours);
        if (hs.length) html += '<i class="p-sep"></i><span class="d-hours" data-open="hourly">' + hs.map(function (h) {
          return '<span class="d-h">' + I.wx(h.icon, h.isDay) + '<span class="d-tx"><b>' + U.deg(h.temp) + '</b><span>' + esc(U.hour(h.time, tz)) + '</span></span></span>';
        }).join('') + '</span>';
        if (batt) html += '<i class="p-sep d-bsep"></i><span class="d-h d-batt' + (batt.urgent ? ' is-urgent' : batt.low ? ' is-low' : '') + (batt.stale ? ' is-stale' : '') + '" title="' + (batt.stale ? 'Mouse battery, last read ' + batt.age + '. The mouse is asleep or off.' : 'Mouse battery') + '">' + I.gl('mouse') +
          '<span class="d-tx"><b>' + esc(batt.label) + '</b><span>' + (batt.stale ? batt.age : batt.charging ? 'Charging' : 'Mouse') + '</span></span></span>';
      }
    }
    var tip = asOf && !(opt.condition || opt.highLow) ? asOf : '';
    var sig = cls + tip + html;
    if (sig !== last) {
      last = sig; root.className = cls; root.innerHTML = html;
      if (tip) root.title = tip; else root.removeAttribute('title');
    }
    fit();
    reportSize();
  }

  /* Docked: drop the least important parts until the strip fits the free taskbar space. */
  function fit() {
    root.removeAttribute('data-fit'); root.style.maxWidth = '';
    var tight = root.querySelector('.p-alert.is-tight');
    if (tight) tight.classList.remove('is-tight');
    if (!dock) return;
    for (var level = 1; level <= 6 && root.scrollWidth > room; level++) root.setAttribute('data-fit', level);
    if (root.scrollWidth <= room) return;
    /* What is still too wide is a long alert name (or the note that the weather is
       unavailable). It is cut short, and when too little of an alert's name would be left to
       read, its badge alone stays. */
    root.style.maxWidth = room + 'px';
    /* a statement first gives up the line naming its kind, so its topic can be read whole;
       an expected amount is worth more than the rest of an alert's name, so it stays */
    var topic = root.querySelector('.p-alert.is-topic:not(.has-amount)');
    if (topic) {
      var b = topic.querySelector('b');
      if (b.scrollWidth > b.clientWidth) topic.classList.add('is-tight');
    }
    var name = root.querySelector('.p-alert span');
    if (name && name.offsetWidth < 56) root.setAttribute('data-fit', 7);
  }

  function reportSize() {
    var w = Math.ceil(root.getBoundingClientRect().width);
    if (w > 0) window.sky.setContentSize(w, window.innerHeight);
  }

  U.dragOrClick(root, function (target) {
    var el = target.closest && target.closest('[data-open]');
    window.sky.openDetail(el ? el.dataset.open : 'overview');
  }, null, function () { return dock; });

  U.ready().then(function (sky) {
    var glass = document.documentElement.dataset.glass;
    function apply() {
      dock = wantDock && room > 0;
      /* the docked strip is always bare content, whatever the widget's glass style */
      document.documentElement.dataset.glass = dock ? 'none' : glass;
      last = ''; render();
    }
    function place(st) { wantDock = !!st && st.placement === 'taskbar'; if (st && st.taskbar) opt = st.taskbar; apply(); }
    function bar(d) {
      room = (d && d.room) || 0;
      document.documentElement.dataset.bar = d && d.light ? 'light' : 'dark';
      apply();
    }
    sky.onSettings(place);
    sky.getSettings().then(place);
    if (sky.onBattery) { var power = function (b) { batt = b && b.tier ? b : null; last = ''; render(); }; sky.onBattery(power); sky.getBattery().then(power); }
    if (sky.onDock) { sky.onDock(bar); sky.getDock().then(bar); }
    sky.onState(function (s) { state = s; render(); });
    sky.getState().then(function (s) { state = s; render(); });
    new ResizeObserver(reportSize).observe(root);
    window.addEventListener('resize', reportSize);
  });
})();
