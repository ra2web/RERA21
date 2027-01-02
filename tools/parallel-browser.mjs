import { checkMovies } from './movie-browser.mjs';
import { createBattleClient } from '/pkg/rera21-match.mjs';

async function digest(state) {
  const bytes = new TextEncoder().encode(JSON.stringify(state));
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return Array.from(hash, x => x.toString(16).padStart(2, '0')).join('');
}

async function expectRejection(action, message) {
  try {
    await action();
  } catch (error) {
    if (message.test(error.message)) return;
    throw error;
  }
  throw Error('Expected failure: ' + message);
}

// The compact input fits in the v2 slab. Expanding the type metadata
// makes its reply larger than the slab, including on the next state query.
async function largeRoster(client, rules) {
  const width = 256;
  const units = Array.from({ length: 49000 }, (_, i) => ({
    id: i + 1, side: i % 2, kind: 1, x: i % width, y: Math.floor(i / width), hp: 240,
  }));
  const types = Object.fromEntries(units.map(u => [u.id, 'MTNK']));
  const start = { op: 'start', blocked: [], profileId: 'ra2', simulationSeed: 91,
    width, height: width, units, types, rules };
  const first = await client.battle(start, { stamp: true });
  if (first.state.units?.length !== units.length || JSON.stringify(first.state).length <= 4 * 1024 * 1024) {
    throw Error('Expected a full snapshot larger than the v2 slab');
  }
  const hash = await digest(first.state);
  const rejected = await client.battle({ op: 'state', extra: '測'.repeat(1500000) });
  if (rejected.state.error !== 'input_too_large') throw Error('Expected oversized request rejection');
  const again = await client.battle({ op: 'state' }, { stamp: true });
  if (again.stamp !== first.stamp || await digest(again.state) !== hash) {
    throw Error('Large snapshot changed on readback');
  }
  return hash;
}

async function checkEngine(threads) {
  const { openEngine } = await import('/play/runtime.mjs');
  const host = {
    location, Worker, crossOriginIsolated, Atomics, SharedArrayBuffer: globalThis.SharedArrayBuffer,
    navigator: { hardwareConcurrency: threads }
  };
  const { worker, stats } = await openEngine(host);
  try {
    const expected = crossOriginIsolated ? threads : 1;
    if (stats.threads !== expected || stats.helpers !== expected - 1 ||
        stats.shared !== (expected > 1) || (!crossOriginIsolated && !stats.fallbackReason)) {
      throw Error('Interactive client pool handshake failed: ' + JSON.stringify(stats));
    }
  } finally {
    worker.terminate();
  }
}

async function replayClient(threads, scenarios) {
  const worker = new Worker('./tools/parallel-play.mjs', { type: 'module' });
  try {
    const results = await new Promise((resolve, reject) => {
      worker.onerror = e => reject(Error(e.message || 'Interactive worker failed'));
      worker.onmessageerror = () => reject(Error('Interactive worker response failed'));
      worker.onmessage = ({ data }) => data.error ? reject(Error(data.error + '\n' + data.stack)) : resolve(data.runs);
      // Cross-seat tapes use a diagnostics-only API which is never shipped.
      worker.postMessage({ threads, scenarios: scenarios.filter(s => !s.host && !s.diagnostic) });
    });
    return results.map(r => ({ ...r, interactive: true }));
  } finally {
    worker.terminate();
  }
}

async function replay() {
  const { scenarios, lanes, interactive } = await (await fetch('/inputs')).json();
  if (interactive) {
    await checkEngine(lanes.at(-1));
    if (crossOriginIsolated) await checkEngine(3);
  }
  if (location.pathname === '/plain') {
    if (crossOriginIsolated) throw Error('Expected a non-isolated page');
    await expectRejection(() => createBattleClient('/pkg/', { threads: 4, requireThreads: true }), /isolation/);
    const client = await createBattleClient('/pkg/', { threads: 4 });
    try {
      if (client.threads !== 1 || !client.fallbackReason) throw Error('Isolation check failed');
      const { state } = await client.battle(scenarios[0].requests[0]);
      return { plain: await digest(state) };
    } finally {
      client.close();
    }
  }
  await checkMovies();
  const runs = [];
  let largeDigest;
  for (const threads of lanes) {
    const client = await createBattleClient('/pkg/', { threads, requireThreads: threads > 1 });
    try {
      if (threads === 1 || threads === lanes.at(-1)) {
        const hash = await largeRoster(client, scenarios[0].requests[0].rules);
        largeDigest ??= hash;
        if (hash !== largeDigest) throw Error('Large roster differs across backends');
      }
      for (const { name, requests } of scenarios) {
        const results = [];
        for (const request of requests) {
          const { state, stamp, tasks, millis } = await client.battle(request, { stamp: true, diagnostics: true });
          results.push([stamp.toString(16).padStart(16, '0'), await digest(state), tasks, millis]);
        }
        runs.push({ name, threads: client.threads, results });
      }
    } finally {
      client.close();
    }
  }
  // Missing package and stalled nested helpers must both fail before play.
  for (const root of ['/serial/', '/stalled/']) {
    const fallback = await createBattleClient(root, { threads: 2, poolTimeoutMs: 100 });
    try {
      if (fallback.threads !== 1 || !fallback.fallbackReason) throw Error('Missing serial fallback');
      if (root === '/stalled/' && !fallback.fallbackReason.includes('timed out')) {
        throw Error('Expected helper pool timeout');
      }
      for (const sequence of [-1, 0x100000000, 5n, 1.5]) {
        await expectRejection(() => fallback.acknowledgeCues(sequence), /cue sequence/);
      }
      const { state } = await fallback.battle(scenarios[0].requests[0]);
      if (await digest(state) !== runs[0].results[0][1]) throw Error('Fallback state mismatch');
      await fallback.acknowledgeCues(0);
    } finally {
      fallback.close();
    }
    await expectRejection(() => fallback.battle(scenarios[0].requests[0]), /closed/);
  }
  if (interactive) {
    for (const threads of lanes) runs.push(...await replayClient(threads, scenarios));
  }
  return { runs };
}

try {
  const result = await replay();
  await fetch('/result', { method: 'POST', body: JSON.stringify(result) });
  if (result.runs) location.replace('/plain');
} catch (error) {
  await fetch('/result', { method: 'POST', body: JSON.stringify({ error: String(error), stack: error.stack }) });
}
