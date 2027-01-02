import assert from 'node:assert/strict';
import test from 'node:test';
import { openEngine, presentationLoop, presenter, simulationWake, watchProgress } from './runtime.mjs';

function host(overrides, reply) {
  const workers = [];
  class Worker {
    constructor(url, options) {
      assert.equal(url.href, new URL('./engine.mjs', import.meta.url).href);
      assert.equal(options.type, 'module');
      workers.push(this);
    }
    postMessage({ prepare, threads }) {
      assert.equal(prepare, true);
      this.threads = threads;
      queueMicrotask(() => {
        if (reply && threads > 1) return reply(this);
        this.onmessage({ data: { prepared: true, shared: threads > 1, helpers: threads - 1 } });
      });
    }
    terminate() { this.terminated = true; }
  }
  return {
    Worker, workers, crossOriginIsolated: true, SharedArrayBuffer, Atomics,
    location: {}, navigator: { hardwareConcurrency: 8 }, ...overrides
  };
}

test('selects a bounded simulation pool and counts its coordinator once', async () => {
  for (const [cores, threads] of [[2, 2], [3, 3], [4, 4], [32, 4]]) {
    const platform = host({ navigator: { hardwareConcurrency: cores } });
    const { worker, stats } = await openEngine(platform);
    assert.equal(worker.threads, threads);
    assert.equal(platform.workers.length, 1);
    assert.deepEqual(stats, {
      threads, helpers: threads - 1, completedTasks: 0, renderTasks: 0, shared: true, fallbackReason: null
    });
  }
});

test('unsupported contexts and a serial comparison never fetch a parallel client', async () => {
  for (const [overrides, reason] of [
    [{ crossOriginIsolated: false }, 'not-isolated'],
    [{ SharedArrayBuffer: undefined }, 'no-shared-memory'],
    [{ Atomics: undefined }, 'no-shared-memory'],
    [{ navigator: {} }, 'single-core'],
    [{ navigator: { hardwareConcurrency: 1 } }, 'single-core'],
    [{ location: { hostname: 'rera21.invalid' } }, 'embedded'],
    [{ location: { search: '?lang=en&threads=1' } }, 'requested']
  ]) {
    const platform = host(overrides);
    const { stats } = await openEngine(platform);
    assert.deepEqual(platform.workers.map(w => w.threads), [1]);
    assert.deepEqual(stats, {
      threads: 1, helpers: 0, completedTasks: 0, renderTasks: 0, shared: false, fallbackReason: reason
    });
  }
});

test('startup errors discard the original pool before a fresh serial attempt', async () => {
  for (const [reply, reason] of [
    [w => w.onmessage({ data: { error: 'module unavailable' } }), 'module unavailable'],
    [w => w.onmessage({ data: { prepared: true, shared: false, helpers: 3 } }), 'invalid-handshake'],
    [w => w.onmessage({ data: { prepared: true, shared: true, helpers: 2 } }), 'invalid-handshake'],
    [w => w.onerror({ preventDefault() {} }), 'worker-error'],
    [w => w.onmessageerror(), 'message-error'],
    [w => w.onmessage({ data: { poolStarting: true } }), 'pool-timeout'],
    [() => {}, 'startup-timeout']
  ]) {
    const platform = host({}, reply);
    const { worker, stats } = await openEngine(platform, { startupMs: 100, poolMs: 10 });
    assert.deepEqual(platform.workers.map(w => w.threads), [4, 1]);
    assert.ok(platform.workers[0].terminated);
    assert.equal(platform.workers[0].onmessage, null);
    assert.equal(worker, platform.workers[1]);
    assert.ok(!worker.terminated);
    assert.equal(stats.fallbackReason, reason);
    assert.equal(stats.shared, false);
  }
});

test('a broken serial module stops without retrying', async () => {
  const platform = host({ crossOriginIsolated: false });
  platform.Worker.prototype.postMessage = function () {
    this.onmessage({ data: { error: 'bad module' } });
  };
  await assert.rejects(openEngine(platform), /bad module/);
  assert.equal(platform.workers.length, 1);
  assert.ok(platform.workers[0].terminated);
});

test('shared pixels reuse a private image when the Wasm heap grows or pixels move', () => {
  let allocations = 0;
  const out = [];
  const draw = presenter({
    createImageData(w, h) {
      allocations++;
      return { data: new Uint8ClampedArray(w * h * 4) };
    },
    putImageData(image) {
      assert.ok(image.data.buffer instanceof ArrayBuffer);
      out.push(image.data.slice());
    }
  }, 1, 1, true);
  const heap = new WebAssembly.Memory({ initial: 1, maximum: 2, shared: true });
  new Uint8Array(heap.buffer, 0, 8).set([1,2,3,4,5,6,7,8]);
  draw(heap.buffer, 0);
  draw(heap.buffer, 4);
  heap.grow(1);
  new Uint8Array(heap.buffer, 65536, 4).set([9,10,11,12]);
  draw(heap.buffer, 65536);
  assert.equal(allocations, 1);
  assert.deepEqual(out.map(a => [...a]), [[1,2,3,4],[5,6,7,8],[9,10,11,12]]);
});

test('unshared pixels are presented in place and refresh the view after memory growth', t => {
  const prior = globalThis.ImageData;
  globalThis.ImageData = class { constructor(data) { this.data = data; } };
  t.after(() => {
    if (prior) globalThis.ImageData = prior;
    else delete globalThis.ImageData;
  });
  const images = [];
  const draw = presenter({ putImageData: image => images.push(image) }, 1, 1, false);
  const heap = new WebAssembly.Memory({ initial: 1, maximum: 2 });
  draw(heap.buffer, 0);
  draw(heap.buffer, 0);
  assert.equal(images[0], images[1]);
  assert.equal(images[0].data.buffer, heap.buffer);
  heap.grow(1);
  draw(heap.buffer, 0);
  assert.notEqual(images[2], images[1]);
  assert.equal(images[2].data.buffer, heap.buffer);
});

test('a lost frame times out only after sustained foreground inactivity', t => {
  const page = new EventTarget();
  let now = 0, failed = 0, waiting = true;
  t.mock.timers.enable({ apis: ['setInterval'] });
  t.mock.method(performance, 'now', () => now);
  const visit = ms => {
    now += ms;
    t.mock.timers.tick(10000);
  };
  const watch = watchProgress(page, () => waiting, () => failed++);
  visit(0);
  visit(110000);
  watch.progress();
  visit(20000);
  page.hidden = true;
  page.dispatchEvent(new Event('visibilitychange'));
  visit(300000);
  page.hidden = false;
  page.dispatchEvent(new Event('visibilitychange'));
  visit(10000);
  waiting = false;
  visit(130000);
  waiting = true;
  visit(10000);
  visit(119999);
  assert.equal(failed, 0);
  visit(1);
  assert.equal(failed, 1);
  watch.dispose();
  visit(300000);
  assert.equal(failed, 1);
});

test('cancelling during pool startup releases the engine without trying serial', async () => {
  const controller = new AbortController();
  const platform = host({}, worker => {
    worker.onmessage({ data: { poolStarting: true } });
    controller.abort();
  });
  await assert.rejects(openEngine(platform, undefined, controller.signal), { name: 'AbortError' });
  assert.equal(platform.workers.length, 1);
  assert.equal(platform.workers[0].terminated, true);
  await assert.rejects(openEngine(platform, undefined, controller.signal), { name: 'AbortError' });
  assert.equal(platform.workers.length, 1);
});

test('simulation wakes interleave input, retain a single dispatch and cancel on hide', () => {
  const pending = [], timers = new Map(), seen = [];
  let id = 0;
  const host = {
    MessageChannel: class {
      port1 = {};
      port2 = { postMessage: () => pending.push(() => this.port1.onmessage()) };
    },
    setTimeout(fn, delay) {
      assert.equal(delay, 3);
      timers.set(++id, fn);
      return id;
    },
    clearTimeout(token) { timers.delete(token); }
  };
  const turns = [0, 2.3, -1];
  const wake = simulationWake(host, () => {
    seen.push('turn');
    if (!turns.length) throw Error('worker failed');
    return turns.shift();
  }, e => seen.push(e.message));
  wake.start();
  wake.start();
  pending.push(() => seen.push('input'));
  while (pending.length) pending.shift()();
  assert.deepEqual(seen, ['turn', 'input', 'turn']);
  assert.equal(timers.size, 1);
  wake.stop();
  assert.equal(timers.size, 0);
  wake.start();
  wake.stop();
  pending.shift()();
  assert.equal(seen.length, 3);
  wake.start();
  pending.shift()();
  assert.equal(pending.length + timers.size, 0);
  wake.start();
  pending.shift()();
  assert.equal(seen.at(-1), 'worker failed');
  assert.equal(pending.length + timers.size, 0);
});

test('restoring focus during an in-flight frame retains one request', () => {
  let active = true, drawn = 0;
  const callbacks = [];
  const loop = presentationLoop(cb => callbacks.push(cb), () => active, () => drawn++);
  loop.boot();
  active = false;
  callbacks.shift()();
  active = true;
  loop.resume();
  loop.resume();
  assert.equal(drawn, 0);
  assert.ok(loop.waiting());
  loop.complete();
  assert.equal(drawn, 1);
  assert.equal(callbacks.length, 1);
  callbacks.shift()();
  assert.equal(drawn, 1);
  loop.complete();
  assert.equal(drawn, 2);
  loop.complete();
  assert.ok(!loop.waiting());
  active = false;
  callbacks.shift()();
  assert.equal(callbacks.length, 0);
  assert.equal(drawn, 2);
});
