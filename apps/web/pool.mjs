// Module workers stay on the build's own origin, including under a policy
// that permits neither blob scripts nor cross-origin worker bootstrap code.
if (self.location.href === import.meta.url) {
  self.onmessage = async ({ data: { module, memory, receiver } }) => {
    self.onmessage = null;
    try {
      const api = await import('./threaded.js');
      await api.default({ module_or_path: module, memory });
      self.postMessage('ready');
      api.wbg_rayon_start_worker(receiver);
    } catch (error) {
      self.postMessage('failed');
      throw error;
    }
  };
}

// Keep strong references for the lifetime of the engine worker. The page
// controls the startup deadline and terminates the entire tree on timeout.
const workers = [];
export async function startWorkers(module, memory, builder) {
  const count = builder.numThreads();
  if (!count || workers.length) throw Error('Invalid pool initialization');
  const receiver = builder.receiver();
  try {
    await Promise.all(Array.from({ length: count }, (_, i) => new Promise((resolve, reject) => {
      const worker = new Worker(import.meta.url, { type: 'module', name: 'battle-' + (i + 1) });
      workers.push(worker);
      worker.onerror = worker.onmessageerror = () => reject(Error('Worker initialization failed'));
      worker.onmessage = ({ data }) => {
        if (data !== 'ready') return reject(Error('Worker did not start'));
        worker.onerror = worker.onmessage = worker.onmessageerror = null;
        resolve();
      };
      worker.postMessage({ module, memory, receiver });
    })));
    builder.build();
  } catch (error) {
    for (const worker of workers) worker.terminate();
    throw error;
  }
}
