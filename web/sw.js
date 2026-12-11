/* WeathaDock's service worker: keeps the app itself (never the weather) for offline starts.
   Weather requests go to other hosts and are never touched here, so a forecast is never served
   from a cache as if it were new. Shares its origin with other apps of the same owner: it only
   ever deletes its own caches (wd-shell-*). */
var BUILD = '@BUILD@';
var CACHE = 'wd-shell-' + BUILD;
var ASSETS = [/*@ASSETS@*/];

self.addEventListener('install', function (e) {
  e.waitUntil(caches.open(CACHE).then(function (c) {
    return c.addAll(ASSETS.map(function (a) { return new Request(a, { cache: 'reload' }); }));
  }).then(function () { return self.skipWaiting(); }));
});

self.addEventListener('activate', function (e) {
  e.waitUntil(caches.keys().then(function (keys) {
    return Promise.all(keys.filter(function (k) { return k.indexOf('wd-shell-') === 0 && k !== CACHE; }).map(function (k) { return caches.delete(k); }));
  }).then(function () { return self.clients.claim(); }));
});

self.addEventListener('fetch', function (e) {
  var req = e.request;
  if (req.method !== 'GET') return;
  var url = new URL(req.url);
  if (url.origin !== self.location.origin) return;            /* weather hosts: straight to the network */
  if (url.pathname.indexOf(new URL('./', self.location).pathname) !== 0) return;
  if (url.pathname.indexOf('/widget/') >= 0 || /version\.json$/.test(url.pathname)) return; /* always fresh */
  if (req.mode === 'navigate') {
    /* the page: the newest build when online, the kept one offline */
    e.respondWith(fetch(req, { cache: 'no-cache' }).then(function (res) {
      if (res.ok && res.headers.get('content-type') && res.headers.get('content-type').indexOf('text/html') === 0) {
        /* keep it only when it is this build's page: an offline start must find every file it names */
        res.clone().text().then(function (t) {
          if (t.indexOf('content="' + BUILD + '"') < 0) return;
          return caches.open(CACHE).then(function (c) { return c.put('./', new Response(t, { headers: { 'content-type': 'text/html; charset=utf-8' } })); });
        });
      }
      return res;
    }).catch(function () {
      return caches.open(CACHE).then(function (c) { return c.match('./'); });
    }));
    return;
  }
  /* hashed assets never change under one name */
  e.respondWith(caches.open(CACHE).then(function (c) {
    return c.match(req).then(function (hit) {
      return hit || fetch(req).then(function (res) { if (res.ok) c.put(req, res.clone()); return res; });
    });
  }));
});
