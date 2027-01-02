import assert from 'node:assert/strict';
import test from 'node:test';

test('the offline shell keeps the serial path and caches parallel assets on demand', async t => {
  const handlers = {};
  const base = new URL('./', import.meta.url);
  const files = new Set();
  const cached = new Map();
  let responseCode = 200;
  let requests = 0;
  t.after(() => {
    delete globalThis.self;
    delete globalThis.caches;
  });
  globalThis.self = {
    registration: { scope: base.href },
    addEventListener(event, fn) { handlers[event] = fn; }
  };
  globalThis.caches = {
    async open() {
      return {
        async addAll(requests) { for (const req of requests) files.add(req.url); },
        async put(req, response) { cached.set(req.url || req, response); }
      };
    },
    async match(req) { return cached.get(req.url); }
  };
  t.mock.method(globalThis, 'fetch', async req => {
    if (req === base.href) return new Response('<head></head>');
    if (typeof req === 'string') return new Response(null, { status: 404 });
    requests++;
    return new Response(req.url, { status: responseCode });
  });
  await import('./offline.mjs');
  let installation;
  handlers.install({ waitUntil: task => { installation = task; } });
  await installation;
  const url = file => new URL(file, base).href;
  assert.ok(files.has(url('runtime.mjs')));
  assert.ok(files.has(url('client_bg.wasm')));
  const load = async file => {
    let result, pending;
    handlers.fetch({
      request: new Request(url(file)),
      respondWith: task => { result = task; },
      waitUntil: task => { pending = task; }
    });
    const response = await result;
    await pending;
    return response.status;
  };
  for (const file of ['threaded.js', 'threaded_bg.wasm', 'pool.mjs']) {
    assert.ok(!files.has(url(file)));
    responseCode = 404;
    assert.equal(await load(file), 404);
    assert.ok(!cached.has(url(file)));
    responseCode = 200;
    assert.equal(await load(file), 200);
    assert.ok(cached.has(url(file)));
    responseCode = 503;
    assert.equal(await load(file), 200);
  }
  assert.equal(requests, 6);
});
