const CACHE = 'cocktail-v2';
const SHELL = ['/', '/index.html', '/manifest.webmanifest', '/logo.png', '/icon-192.png', '/icon-512.png'];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE).then((cache) => cache.addAll(SHELL)).then(() => self.skipWaiting())
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => /^cocktail-v\d+$/.test(k) && k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

function isApi(url) {
  return url.pathname.startsWith('/api/') || url.pathname.startsWith('/ws') || url.pathname.startsWith('/events');
}

function isAsset(url) {
  return /\.(?:js|css|png|jpg|jpeg|svg|woff2?|ttf|webmanifest)$/i.test(url.pathname);
}

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;
  if (isApi(url)) return;

  if (req.mode === 'navigate') {
    event.respondWith(
      fetch(req).then(async (res) => {
        if (res.ok && !res.redirected && ['/', '/index.html'].includes(url.pathname)) {
          const copy = res.clone();
          await caches.open(CACHE).then(cache => cache.put('/index.html', copy)).catch(() => {});
        }
        return res;
      }).catch(() => caches.match('/index.html', { cacheName: CACHE }).then((r) => r || Response.error()))
    );
    return;
  }

  if (isAsset(url)) {
    event.respondWith(
      caches.match(req, { cacheName: CACHE }).then((hit) => {
        if (hit) return hit;
        return fetch(req).then(async (res) => {
          if (res && res.status === 200) {
            const copy = res.clone();
            await caches.open(CACHE).then((cache) => cache.put(req, copy)).catch(() => {});
          }
          return res;
        });
      })
    );
  }
});
