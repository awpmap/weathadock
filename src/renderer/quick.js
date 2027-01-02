/* The quick-look panel: an alert, when it rains, the next hours and the week, one click from the
   taskbar strip or the menu bar. It closes when something else is clicked, or with Escape. */
(function () {
  'use strict';
  var U = window.SkyUI, I = window.SkyIcons, W = window.WDWidget;
  var root = document.getElementById('root'), box = document.getElementById('quick'), gaps = document.getElementById('gaps'), open = document.getElementById('open'), radar = document.getElementById('radar');
  var state = null, places = { locations: [], activeZip: null }, refreshing = false;
  var CONFIG = W.normalize({ orientation: 'vertical', size: 'medium', align: 'left', ink: 'light', hours: 6, days: 7,
    show: { location: true, updated: true, refresh: true, icon: true, temp: true, condition: true, highLow: true, feelsLike: true, incoming: true, timeline: true, hourly: true, daily: true, alerts: true, wind: false, humidity: false, uv: false, sun: false } });

  function render() {
    if (!state) return;
    root.classList.add('no-anim');
    W.mount(root, state, CONFIG, { glass: 'clear', places: places, refreshing: refreshing });
    var note = U.gaps(state);
    gaps.hidden = !note;
    gaps.innerHTML = note ? I.gl('info') + '<span>' + U.esc(note) + '</span>' : '';
    open.innerHTML = ((state.outlook || []).length ? '14-day forecast and more' : 'Open WeathaDock') + I.gl('chevron-right');
    radar.hidden = !state.current;
    radar.innerHTML = 'Radar' + I.gl('arrow-out');
    report();
  }
  function report() {
    var r = box.getBoundingClientRect();
    if (r.height > 0) window.sky.setContentSize(Math.ceil(r.width), Math.ceil(r.height));
  }

  root.addEventListener('click', function (e) {
    var act = e.target.closest('[data-action]');
    if (act && act.dataset.action === 'refresh') {
      if (refreshing) return;
      refreshing = true; render();
      Promise.resolve(window.sky.refresh()).catch(function () {}).then(function () { refreshing = false; render(); });
      return;
    }
    if (act && act.dataset.action === 'next-place') {
      var ls = places.locations, i = ls.findIndex(function (p) { return p.zip === places.activeZip; });
      if (ls.length > 1) window.sky.setActiveLocation(ls[(i + 1) % ls.length].zip);
      return;
    }
    var part = e.target.closest('[data-open]');
    window.sky.openDetail(part ? part.dataset.open : 'overview');
  });
  open.addEventListener('click', function () { window.sky.openDetail(state && state.current ? 'daily' : 'overview'); });
  radar.addEventListener('click', function () { window.sky.openRadar(); });
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape') window.sky.windowControl('close');
    else if (e.key === 'Enter' && document.activeElement === document.body) window.sky.openDetail('overview');
  });

  U.ready().then(function (sky) {
    sky.onLocations(function (p) { places = p; render(); });
    sky.getLocations().then(function (p) { places = p; render(); });
    sky.onState(function (s) { state = s; render(); });
    sky.getState().then(function (s) { state = s; render(); });
    new ResizeObserver(report).observe(box);
  });
})();
