// Count the engine worker as one lane. The simulation decides which jobs are
// large enough to split. Rendering and input never decide the work partition.
function plan(host) {
  const cores = host.navigator.hardwareConcurrency;
  if (host.location.hostname === 'rera21.invalid') return [1, 'embedded'];
  if (new URLSearchParams(host.location.search).get('threads') === '1') return [1, 'requested'];
  if (!Number.isInteger(cores) || cores < 2) return [1, 'single-core'];
  if (!host.crossOriginIsolated) return [1, 'not-isolated'];
  if (typeof host.SharedArrayBuffer !== 'function' || !host.Atomics) return [1, 'no-shared-memory'];
  return [Math.min(4, cores), null];
}

// Complete pool startup before transferring a canvas or mounting a game.
// A failed or stalled pool can then be discarded with its entire worker tree.
function prepare(host, threads, { startupMs, poolMs }, signal) {
  return new Promise((resolve, reject) => {
    signal?.throwIfAborted();
    const worker = new host.Worker(new URL('./engine.mjs', import.meta.url), { type: 'module' });
    let timer = setTimeout(() => finish('startup-timeout'), startupMs);
    const abort = () => finish(signal.reason);
    signal?.addEventListener('abort', abort, { once: true });
    function finish(reason) {
      signal?.removeEventListener('abort', abort);
      clearTimeout(timer);
      worker.onmessage = worker.onerror = worker.onmessageerror = null;
      if (reason) {
        worker.terminate();
        reject(reason instanceof Error ? reason : new Error(reason));
      } else {
        resolve(worker);
      }
    }
    worker.onmessage = ({ data }) => {
      if (data.poolStarting) {
        clearTimeout(timer);
        timer = setTimeout(() => finish('pool-timeout'), poolMs);
      } else if (data.prepared && data.helpers === threads - 1 && data.shared === (threads > 1)) {
        finish();
      } else {
        finish(data.error || 'invalid-handshake');
      }
    };
    worker.onerror = e => {
      e.preventDefault();
      finish('worker-error');
    };
    worker.onmessageerror = () => finish('message-error');
    try {
      worker.postMessage({ prepare: true, threads });
    } catch {
      finish('worker-error');
    }
  });
}

export async function openEngine(host = globalThis, limits = { startupMs: 120000, poolMs: 5000 }, signal) {
  let [threads, fallbackReason] = plan(host);
  let worker;
  try {
    worker = await prepare(host, threads, limits, signal);
  } catch (error) {
    signal?.throwIfAborted();
    if (threads === 1) throw error;
    threads = 1;
    fallbackReason = error.message;
    worker = await prepare(host, threads, limits, signal);
  }
  return {
    worker,
    stats: { threads, helpers: threads - 1, shared: threads > 1, completedTasks: 0, renderTasks: 0, fallbackReason }
  };
}

export async function loadClient(threads, onPoolStart) {
  const client = threads > 1 ? await import('./threaded.js') : await import('./client.js');
  const api = await client.default();
  const shared = typeof SharedArrayBuffer === 'function' && api.memory.buffer instanceof SharedArrayBuffer;
  if (shared !== (threads > 1)) throw Error('Unexpected Wasm memory type');
  if (shared) {
    onPoolStart();
    await client.initThreadPool(threads - 1);
  }
  const helpers = client.helpers();
  if (helpers !== threads - 1) throw Error('Incomplete simulation pool');
  return { client, api, helpers, shared };
}

// ImageData requires private storage. Keep one staging image for shared
// memory, and wrap the Wasm view directly on the unshared fast path.
export function presenter(context, width, height, shared) {
  let image = shared ? context.createImageData(width, height) : null;
  let pixels;
  return (buffer, address) => {
    if (pixels?.buffer !== buffer || pixels.byteOffset !== address) {
      pixels = new Uint8ClampedArray(buffer, address, width * height * 4);
      if (!shared) image = new ImageData(pixels, width, height);
    }
    if (shared) image.data.set(pixels);
    context.putImageData(image, 0, 0);
  };
}

// Check liveness on the page, outside the worker tree. Sampling avoids a
// timeout allocation per frame and excludes time spent in a background tab.
export function watchProgress(page, waiting, fail) {
  let pendingSince;
  const progress = () => { pendingSince = undefined; };
  const timer = setInterval(() => {
    if (page.hidden || !waiting()) return progress();
    const now = performance.now();
    pendingSince ??= now;
    if (now - pendingSince >= 120000) fail();
  }, 10000);
  page.addEventListener('visibilitychange', progress);
  return {
    progress,
    dispose() {
      clearInterval(timer);
      page.removeEventListener('visibilitychange', progress);
    }
  };
}

// Request one presentation at a time. If the display is ready first,
// keep a single credit until the worker returns the current frame.
export function presentationLoop(request, visible, draw) {
  let scheduled = false, due = false, busy = false;
  function schedule() {
    if (scheduled) return;
    scheduled = true;
    request(() => {
      scheduled = false;
      resume();
    });
  }
  function resume() {
    if (!visible()) return;
    if (busy) {
      due = true;
      return;
    }
    due = false;
    busy = true;
    schedule();
    draw();
  }
  return {
    boot() {
      busy = true; // The boot handshake includes the first frame.
      schedule();
    },
    resume,
    waiting: () => busy,
    complete() {
      busy = false;
      if (due) resume();
    }
  };
}

// One wake at a time on the engine worker. A port yields to other tasks
// without inheriting the nested-timer delay when simulation is behind.
export function simulationWake(host, advance, fail) {
  const { port1, port2 } = new host.MessageChannel();
  let enabled = false, posted = false, timer;
  function wake() {
    if (!enabled) return;
    try {
      const delay = advance();
      if (delay < 0) enabled = false;
      else if (delay === 0) post();
      else timer = host.setTimeout(() => {
        timer = undefined;
        wake();
      }, Math.ceil(delay));
    } catch (error) {
      enabled = false;
      fail(error);
    }
  }
  function post() {
    if (posted) return;
    posted = true;
    port2.postMessage(null);
  }
  port1.onmessage = () => {
    posted = false;
    wake();
  };
  return {
    start() {
      if (enabled) return;
      enabled = true;
      post();
    },
    stop() {
      enabled = false;
      if (timer !== undefined) host.clearTimeout(timer);
      timer = undefined;
    }
  };
}
