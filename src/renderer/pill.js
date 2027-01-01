/* WeathaDock taskbar pill */
(function () {
  'use strict';
  var U = window.SkyUI, I = window.SkyIcons, esc = U.esc;
  var root = document.getElementById('root');
  var state = null, label = null, words = null, last = '', dock = false, wantDock = false, room = 0, opt = { condition: true, highLow: true, hours: 8 };

  /* What the strip says in words (`strip`) is worked out in crates/core/src/bar.rs, the same for
     Windows and the Mac; this file only lays it out. */
  function alertBadge(w, a) {
    var ic = '<i class="p-alert-ic">' + I.gl('alert') + '</i>';
    var tip = esc(a ? a.event + (a.topic ? ': ' + a.topic : '') : w.lead) + esc((w.sub ? '\n' + w.sub : '') + (w.more ? '\n' + w.more + ' more' : ''));
    var open = '" data-open="alerts" title="' + tip + '">' + ic;
    /* something more pressing has the room: the badge alone says that there is an alert */
    if (w.badge) return '<span class="p-alert is-badge' + open + '</span>';
    var more = dock && w.more ? '<em class="p-more">+' + w.more + '</em>' : '';
    if (!dock || !w.sub) return '<span class="p-alert' + open + '<span>' + esc(w.lead) + '</span>' + more + '</span>';
    return '<span class="p-alert is-two' + open + '<span class="d-tx"><b>' + esc(w.lead) + '</b><span>' + esc(w.sub) + '</span></span>' + more + '</span>';
  }

  function hintPart(h) {
    var checked = h.kind !== 'unchecked';
    return '<i class="p-sep"></i><span class="p-hint k-' + h.kind + '" data-open="' + (checked ? 'hourly' : 'alerts') + '">' +
      I.gl(checked ? U.kindGlyph(h.kind) : 'info') + '<span>' + esc(h.text) + '</span></span>';
  }

  function render() {
    var s = state, w = words || {};
    if (!s) return;
    var name = label ? '<span class="p-place">' + esc(label) + '</span>' : '';
    var html, asOf = '', cls = dock ? 'pill is-dock' : 'pill';
    if (!s.current) {
      html = s.status === 'error'
        ? name + '<span class="p-muted">' + I.gl('offline') + '<span>Weather unavailable</span></span>'
        : name + '<span class="p-muted">' + I.gl('refresh', 'spin') + '<span>Loading…</span></span>';
    } else {
      var c = s.current, t = s.today || {}, tz = s.location && s.location.timeZone;
      /* old data (the last refresh failed) says how old it is, so it is never read as current */
      asOf = dock && s.stale && s.updatedAt ? 'As of ' + U.when(s.updatedAt, tz, new Date(U.now(s)).toISOString()) : '';
      if (asOf) cls += ' is-stale';
      html = I.wx(c.icon, c.isDay) + '<span class="p-temp">' + U.deg(c.temp) + '</span>';
      if (dock) {
        /* docked on the taskbar: room for the conditions in words and the next few hours */
        var top = esc(w.top || '');
        if (w.feels && !asOf) top += '<i class="d-feels">' + (top ? ' \u00b7 ' : '') + esc(w.feels) + '</i>';
        var below = esc(w.below || '');
        if (w.belowShort && w.belowShort !== w.below) below = '<i class="d-long">' + below + '</i><i class="d-short">' + esc(w.belowShort) + '</i>';
        /* high and low lead to the days ahead */
        var days = below ? ' data-open="daily"' : '';
        if (asOf && (top || below)) { below = esc(asOf); days = ''; }
        /* while places take turns, the place's name leads; the icon already tells the conditions */
        if (label) { below = below || (asOf ? esc(asOf) : top); top = esc(label); }
        var box = '<span class="d-tx' + (label ? ' d-place' : '') + '"' + days + '><b>';
        /* one line when only one of the two is on, so nothing floats off the center line */
        if (top && below) html += box + top + '</b><span>' + below + '</span></span>';
        else if (top || below) html += box + (top || below) + '</b></span>';
      } else if (label) html += name;
      else if (t.high != null || t.low != null) html += '<span class="p-hl" title="High / low"><b>' + U.deg(t.high) + '</b><i>/</i><span>' + U.deg(t.low) + '</span></span>';
      var hint = asOf ? null : w.hint;
      if (w.alert) {
        cls += ' has-alert sev-' + U.sev(w.alert);
        html += alertBadge(w.alert, s.alerts && s.alerts[0]);
      }
      if (hint) html += hintPart(hint);
      if (dock) {
        var hs = (s.hourly || []).slice(1, 1 + opt.hours);
        if (hs.length) html += '<i class="p-sep"></i><span class="d-hours" data-open="hourly">' + hs.map(function (h) {
          return '<span class="d-h">' + I.wx(h.icon, h.isDay) + '<span class="d-tx"><b>' + U.deg(h.temp) + '</b><span>' + esc(U.hour(h.time, tz)) + '</span></span></span>';
        }).join('') + '</span>';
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
    if (!dock) return;
    for (var level = 0; level <= 7 && root.scrollWidth > room; level++) root.setAttribute('data-fit', level);
    if (root.scrollWidth <= room) return;
    /* What is still too wide is a long alert name (or the note that the weather is
       unavailable). It is cut short, and when too little of an alert's name would be left to
       read, its badge alone stays. */
    root.style.maxWidth = room + 'px';
    var name = root.querySelector('.p-alert > span');
    if (name && name.offsetWidth < 56) root.setAttribute('data-fit', 8);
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
    if (sky.onDock) { sky.onDock(bar); sky.getDock().then(bar); }
    /* the strip's own feed: the selected place, or each of the places that take turns */
    function show(b) { if (b && b.state) { state = b.state; label = b.label || null; words = b.strip; render(); } }
    sky.onBar(show);
    sky.getBar().then(show);
    new ResizeObserver(reportSize).observe(root);
    window.addEventListener('resize', reportSize);
  });
})();
