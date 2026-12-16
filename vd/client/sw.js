// Keeps the page's files cached and explains when the computer can't be reached (the
// connection itself always needs the computer). Browsers only run this once the
// computer's certificate is trusted.
const CACHE = "nexus-vd-5";
const FILES = ["/", "/app.js", "/caps.js", "/player.js", "/style.css", "/manifest.webmanifest", "/icon-192.png", "/icon-512.png"];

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

// Shown when the computer doesn't answer. The worker must never answer with nothing:
// Safari then shows "FetchEvent.respondWith received an error: Returned response is null".
function offlinePage() {
  const port = location.port || "443";
  const html = `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>NEXUS Virtual Desktop</title>
<style>body{font:16px/1.5 system-ui,-apple-system,sans-serif;margin:0;min-height:100vh;display:grid;place-items:center;background:#f4f5f7;color:#1d2330}
main{max-width:440px;padding:24px}h1{font-size:1.3em;margin:0 0 8px}p{margin:0 0 12px;color:#4a5163}
button{font:inherit;padding:10px 18px;border:0;border-radius:8px;background:#2f8fe0;color:#fff}
@media (prefers-color-scheme:dark){body{background:#15181e;color:#e6e8ee}p{color:#a4abbb}}</style></head>
<body><main><h1>Can't reach the computer</h1>
<p>${location.hostname} isn't answering on port ${port}. On the computer, open NEXUS and check that Virtual Desktop is on: its Overview should say <b>Listening</b>. Virtual Desktop stops when NEXUS is quit.</p>
<p>This device and the computer need to be on the same Wi-Fi. If the computer has a firewall, allow port ${port}/tcp.</p>
<button onclick="location.reload()">Try again</button></main></body></html>`;
  return new Response(html, { status: 503, headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" } });
}

// Network first, so an updated NEXUS serves its new page; the cache is the fallback for
// the page's files. A page load that fails gets the explanation above, since the cached
// page couldn't connect anyway.
self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.origin !== location.origin) return;
  const navigation = e.request.mode === "navigate";
  if (!navigation && !FILES.includes(url.pathname)) return;
  e.respondWith(
    fetch(e.request)
      .then((r) => {
        if (r.ok && FILES.includes(url.pathname)) {
          const copy = r.clone();
          caches.open(CACHE).then((c) => c.put(url.pathname, copy)).catch(() => {});
        }
        return r;
      })
      .catch(async () => {
        if (navigation) return offlinePage();
        return (await caches.match(url.pathname)) || Response.error();
      }),
  );
});
