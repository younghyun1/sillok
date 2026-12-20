// Only cache the build-time static manifest. Authorization redirects and all API calls bypass it.
const scope = globalThis as unknown as ServiceWorkerGlobalScope;
const revision = "SILLOK_ASSET_VERSION";
const prefix = "sillok-static-";
const version = prefix + revision;
const paths = new Set<string>(JSON.parse("SILLOK_STATIC_FILES") as string[]);

scope.addEventListener("install", event => {
  event.waitUntil(caches.open(version).then(cache =>
    cache.addAll([...paths].map(path => new Request(path, {
      credentials: "omit", cache: path.startsWith("/assets/") ? "default" : "reload", redirect: "error",
    })))));
  // Updates wait until the last previous client closes, including an unlocked writer.
});

scope.addEventListener("activate", event => {
  event.waitUntil(caches.keys().then(names =>
    Promise.all(names.filter(n => n.startsWith(prefix) && n !== version).map(n => caches.delete(n)))));
});

scope.addEventListener("fetch", event => {
  const request = event.request;
  const url = new URL(request.url);
  if (request.method !== "GET" || url.origin !== location.origin || url.search ||
      request.headers.has("authorization") || !paths.has(url.pathname)) return;
  event.respondWith(caches.open(version).then(async cache =>
    await cache.match(url.pathname) ?? fetch(request)));
});

scope.addEventListener("push", event => {
  // No archive name, notification payload, lock-screen action or service credential is needed.
  event.waitUntil((async () => {
    const windows = await scope.clients.matchAll({ type: "window", includeUncontrolled: true });
    for (const client of windows) client.postMessage("refresh");
    await scope.registration.showNotification("Sillok", {
      body: "There are changes to sync. Open Sillok to review them.",
      icon: "/brand/sillok-192.png", tag: "sillok-sync",
    });
  })());
});

scope.addEventListener("notificationclick", event => {
  event.notification.close();
  event.waitUntil((async () => {
    const windows = await scope.clients.matchAll({ type: "window", includeUncontrolled: true });
    const target = windows.find(client => new URL(client.url).origin === location.origin);
    if (target) await target.focus();
    else await scope.clients.openWindow("/");
  })());
});

export {};
