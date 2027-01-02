// The installed document points at exactly one immutable build. Keep the
// previous worker alive until its tabs close, including any running game.
const root = self.registration.scope;
const build = new URL('./', import.meta.url);
const prefix = 'rera21-web-shell:';
const cacheName = prefix + build.pathname;
const config = new URL('/launcher.json', root).href;
const assets = new Set([
  'style.css', 'page.mjs', 'input.mjs', 'lock.mjs', 'engine.mjs', 'resources.mjs', 'runtime.mjs',
  'client.js', 'client_bg.wasm', 'library.mjs', 'launcher.mjs', 'download.mjs',
  'app-icon.png', 'brand.png', 'site.webmanifest'
].map(file => new URL(file, build).href));

// Keep serial startup available even when shared memory is unsupported.
// The larger parallel client enters this build's cache only when requested.
const optional = new Set(['threaded.js', 'threaded_bg.wasm', 'pool.mjs']
  .map(file => new URL(file, build).href));

async function onDemand(event) {
  const { request } = event;
  const hit = await caches.match(request, { cacheName }).catch(() => null);
  if (hit) return hit;
  const response = await fetch(request);
  if (response.status === 200) {
    const copy = response.clone();
    event.waitUntil(caches.open(cacheName).then(cache => cache.put(request, copy)).catch(() => {}));
  }
  return response;
}

async function install() {
  // Never use the current tab URL, which can contain user-supplied parameters.
  const options = { credentials: 'omit', redirect: 'error', cache: 'no-store' };
  const [page, settings] = await Promise.all([fetch(root, options), fetch(config, options)]);
  if (page.status !== 200) throw Error('Unable to cache the launcher');
  const base = /<base\s+href=["']([^"']+)["']/i.exec(await page.clone().text());
  if (new URL(base?.[1] ?? './', root).href !== build.href) {
    throw Error('Launcher changed while preparing offline play');
  }

  const cache = await caches.open(cacheName);
  // A standalone local build can run without the hosted download catalog.
  if (settings.status === 200 && settings.headers.get('Content-Type')?.startsWith('application/json')) {
    const catalog = await settings.clone().json();
    if (!catalog.fonts?.cjk?.path && build.pathname.startsWith('/builds/')) {
      throw Error('Missing font configuration');
    }
    await cache.put(config, settings);
  } else if (build.pathname.startsWith('/builds/')) {
    throw Error('Unable to cache the launcher configuration');
  }
  await cache.addAll([...assets].map(url => new Request(url, {
    credentials: 'omit', redirect: 'error'
  })));
  await cache.put(root, page);
}

self.addEventListener('install', event => event.waitUntil(install()));
self.addEventListener('activate', event => {
  event.waitUntil(caches.keys().then(names => Promise.all(names
    .filter(name => name.startsWith(prefix) && name !== cacheName)
    .map(name => caches.delete(name)))));
});

async function latest(request, key) {
  try {
    const response = await fetch(request, { cache: 'no-store' });
    if (!response.ok || (key === config && !response.headers.get('Content-Type')?.startsWith('application/json'))) {
      return (await caches.match(key, { cacheName })) ?? response;
    }
    return response;
  } catch {
    return (await caches.match(key, { cacheName })) ?? Response.error();
  }
}

self.addEventListener('fetch', event => {
  const { request } = event;
  if (request.method !== 'GET' || request.headers.has('Range') || request.headers.has('Authorization')) return;
  const url = new URL(request.url);
  if (url.origin !== build.origin) return;
  if (request.mode === 'navigate' && (url.pathname === '/' || url.pathname === '/index.html')) {
    event.respondWith(latest(request, root));
  } else if (url.href === config) {
    event.respondWith(latest(request, config));
  } else if (optional.has(url.href)) {
    event.respondWith(onDemand(event));
  } else if (assets.has(url.href)) {
    event.respondWith(caches.match(url.href, { cacheName }).then(hit => hit ?? fetch(request)));
  }
});
