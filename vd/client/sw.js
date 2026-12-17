// Keeps the page's files cached and makes the page installable (the connection itself
// always needs the computer).
const CACHE = "nexus-vd-8";
const FILES = ["/", "/app.js", "/caps.js", "/player.js", "/input.js", "/style.css", "/manifest.webmanifest", "/icon-192.png", "/icon-512.png"];

self.addEventListener("install", (e) => {
  // A file that fails to load must not stop the worker from installing.
  e.waitUntil(
    caches
      .open(CACHE)
      .then((c) => Promise.all(FILES.map((f) => c.add(f).catch(() => {}))))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches.keys().then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k)))).then(() => self.clients.claim()),
  );
});

// Network first, so an updated NEXUS serves its new page; the cache is the fallback for
// the page's files. Page loads are left to the browser: if this worker loads them and the
// browser doesn't accept the certificate, the load just fails here, and the browser's
// question to accept it never appears. The device is then locked out, including from
// /nexus-ca.mobileconfig, which would fix it.
self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.origin !== location.origin) return;
  if (e.request.mode === "navigate" || !FILES.includes(url.pathname)) return;
  e.respondWith(
    fetch(e.request)
      .then((r) => {
        if (r.ok) {
          const copy = r.clone();
          caches.open(CACHE).then((c) => c.put(url.pathname, copy)).catch(() => {});
        }
        return r;
      })
      .catch(async () => (await caches.match(url.pathname)) || Response.error()),
  );
});
