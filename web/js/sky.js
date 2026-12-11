/* The page's sky follows the place's weather and time of day: one of twelve backdrops, plus a
   warm glow near sunrise and sunset. Every backdrop is dark enough below the text for white ink
   (see the screenshots the screen tests take). */
(function (G) {
  'use strict';
  var WD = G.WD = G.WD || {};
  var FAMILY = {
    clear: 'clear', 'mostly-clear': 'clear', 'partly-cloudy': 'cloud', cloudy: 'cloud', fog: 'fog', wind: 'cloud',
    drizzle: 'rain', rain: 'rain', 'heavy-rain': 'rain', thunderstorm: 'storm', snow: 'snow', sleet: 'snow'
  };
  function key(s) {
    var c = s && s.current;
    if (!c) return 'night-clear';
    return (c.isDay === false ? 'night-' : 'day-') + (FAMILY[c.icon] || 'cloud');
  }
  function glow(s, now) {
    var t = s && s.today;
    if (!t) return false;
    var n = now, near = function (iso) { var x = Date.parse(iso); return x > 0 && Math.abs(n - x) < 40 * 60000; };
    return near(t.sunrise) || near(t.sunset);
  }
  WD.sky = { key: key, glow: glow, FAMILIES: ['clear', 'cloud', 'fog', 'rain', 'storm', 'snow'] };
})(typeof globalThis !== 'undefined' ? globalThis : this);
