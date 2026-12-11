/* Before first paint: the sky of the last forecast, so the app never flashes another colour. */
(function () {
  try {
    var k = localStorage.getItem('wd_sky');
    if (k && /^[a-z-]+$/.test(k)) document.documentElement.setAttribute('data-sky', k);
  } catch (e) { /* storage unavailable: default sky */ }
  var nav = window.navigator;
  if (nav.standalone === true || (window.matchMedia && window.matchMedia('(display-mode: standalone)').matches)) {
    document.documentElement.classList.add('is-standalone');
  }
})();
