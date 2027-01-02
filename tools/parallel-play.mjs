// Exercise the exact release clients. Drive their existing battle ABI with
// deterministic inputs instead of advancing the UI with a wall clock.
import { loadClient } from '/play/runtime.mjs';

const encode = new TextEncoder();
const decode = new TextDecoder('utf-8', { fatal: true });
async function run({ threads, scenarios }) {
  const { api, client } = await loadClient(threads, () => {});
  const capacity = api.rera21_battle_capacity_v2() >>> 0;
  const buffer = api.rera21_battle_buffer_v2() >>> 0;
  const runs = [];
  for (const { name, requests } of scenarios) {
    const results = [];
    for (const request of requests) {
      const input = encode.encode(JSON.stringify(request));
      if (input.length > capacity) throw Error('Interactive test request too large');
      new Uint8Array(api.memory.buffer, buffer, input.length).set(input);
      const start = performance.now();
      let len = api.rera21_battle_v2(input.length) >>> 0;
      const elapsed = performance.now() - start;
      let address = buffer;
      if (!len) {
        const overflow = BigInt.asUintN(64, api.rera21_battle_overflow_v1());
        len = Number(overflow >> 32n);
        address = Number(overflow & 0xffffffffn);
      }
      const stamp = BigInt.asUintN(64, api.rera21_battle_sync_v1());
      const bytes = new Uint8Array(api.memory.buffer, address, len).slice();
      const state = JSON.parse(decode.decode(bytes));
      const hash = await crypto.subtle.digest('SHA-256', encode.encode(JSON.stringify(state)));
      const digest = Array.from(new Uint8Array(hash), x => x.toString(16).padStart(2, '0')).join('');
      results.push([stamp.toString(16).padStart(16, '0'), digest, client.completed_tasks(), elapsed]);
      if (client.render_tasks() !== 0) throw Error('Simulation counted as presentation');
    }
    runs.push({ name, threads, results });
  }
  return runs;
}

self.onmessage = async ({ data }) => {
  try { self.postMessage({ runs: await run(data) }); }
  catch (error) { self.postMessage({ error: String(error), stack: error.stack }); }
};
