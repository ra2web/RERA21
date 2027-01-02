// Run the Rust CLI and real browser Workers against the same request tapes.
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { lanScenario, marchScenario, parallelScenario } from './parallel-scenario.mjs';

const target = resolve(process.env.CARGO_TARGET_DIR || 'target');
const lanes = [1, 2, 4];
const interactive = process.argv.includes('--interactive');
const scenarios = [];
for (const profile of ['ra2', 'yuri']) {
  const ticks = Number(process.env.RERA21_REPLAY_STEPS || 32);
  for (const size of ['quick', 'stress', 'wide', 'timed', 'opening']) {
    const opts = { profile, size, ticks: size === 'timed' ? 64 : size === 'wide' ? Math.min(64, ticks) : ticks };
    scenarios.push({ name: profile + '-' + size, ...parallelScenario(opts) });
  }
  scenarios.push(marchScenario(profile, 'move'), marchScenario(profile, 'attackMove'));
  for (let localRow = 0; localRow < 12; localRow++) {
    const host = profile + '-lan-0';
    scenarios.push({ name: profile + '-lan-' + localRow, host, ...lanScenario({ profile, ticks, localRow }) });
  }
}

function native({ requests, verify, name }, threads) {
  const env = { ...process.env, RERA21_SIM_THREADS: String(threads) };
  delete env.RERA21_SERIAL_SIM;
  if (threads === 1) env.RERA21_SERIAL_SIM = '1';
  const proc = spawnSync(join(target, 'release/examples', process.platform === 'win32' ? 'parallel-replay.exe' : 'parallel-replay'), [], {
    env, input: requests.map(x => JSON.stringify(x)).join('\n') + '\n',
    encoding: 'utf8', maxBuffer: 128 * 1024 * 1024, timeout: 90000,
  });
  if (proc.error) throw proc.error;
  assert.equal(proc.status, 0, proc.stderr);
  const results = proc.stdout.trimEnd().split('\n').map((line, i) => {
    const [stamp, tasks, nanos, json] = line.split('\t');
    const state = JSON.parse(json);
    verify(i, state, stamp);
    const hash = createHash('sha256').update(JSON.stringify(state)).digest('hex');
    return [stamp, hash, Number(tasks), Number(nanos) / 1e6];
  });
  return { name, threads, results };
}

const expected = new Map();
function inspect(platform, { name, threads, results }) {
  const label = `${platform} ${threads} ${name}`;
  const scenario = scenarios.find(x => x.name === name);
  assert.equal(results.length, scenario.requests.length, label);
  const reference = expected.get(name);
  if (reference) {
    for (const [i, [stamp, hash]] of results.entries()) {
      assert.equal(stamp, reference[i][0], `${label} sync stamp at request ${i}`);
      assert.equal(hash, reference[i][1], `${label} snapshot at request ${i}`);
    }
  } else {
    // Compare full snapshots only for the same perspective. Cross-seat
    // synchronization must agree even while wallets, unit sides and fog differ.
    if (scenario.host && name !== scenario.host) {
      const host = expected.get(scenario.host);
      assert.notEqual(host[1][1], results[1][1], label + ' identical local projections');
      for (const [i, [stamp]] of results.entries()) {
        assert.equal(stamp, host[i][0], `${label} cross-seat sync stamp at request ${i}`);
      }
    }
    expected.set(name, results);
  }
  for (const result of results) {
    assert.ok(Number.isSafeInteger(result[2]) && result[2] >= 0, label + ' missing task count');
  }
  const tasks = results.at(-1)[2] - results[0][2];
  if (threads === 1) assert.equal(tasks, 0, label);
  if (threads > 1 && name.endsWith('march')) {
    const firstTurn = scenario.requests.findIndex(r => r.op === 'step');
    assert.ok(results[firstTurn - 1][2] > results[0][2], label + ' missing parallel terrain work');
    assert.ok(results.at(-1)[2] > results[firstTurn - 1][2], label + ' missing paired route work');
  } else if (threads > 1 && !name.endsWith('quick')) {
    const large = name.endsWith('wide') || name.endsWith('timed');
    const helpers = large ? threads - 1 : 1;
    const steps = scenario.requests.filter(x => x.op === 'step').length;
    // Both the facility projection and the guard observation pass must run.
    assert.ok(tasks >= 2 * helpers * steps, label + ' insufficient helper work: ' + tasks);
  }
  const times = results.filter((_, i) => scenario.requests[i].op === 'step').map(x => x[3]).sort((a, b) => a - b);
  const ms = q => times[Math.ceil(q * times.length) - 1].toFixed(3);
  console.log(`${label} checked=${results.length} tasks=${tasks} p50=${ms(0.50)}ms p95=${ms(0.95)}ms final=${results.at(-1)[0]}`);
}
for (const scenario of scenarios) {
  for (const threads of lanes) inspect('native', native(scenario, threads));
}

async function browser() {
  const dir = mkdtempSync(join(tmpdir(), 'rera21-replay-'));
  const chrome = process.env.CHROME_BIN || (process.platform === 'darwin'
    ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' : 'google-chrome');
  let finish, fail;
  const report = new Promise((resolve, reject) => { finish = resolve; fail = reject; });
  let isolated;
  const server = createServer(async (req, res) => {
    if (req.url !== '/plain') {
      res.setHeader('Cross-Origin-Opener-Policy', 'same-origin');
      res.setHeader('Cross-Origin-Embedder-Policy', 'require-corp');
    }
    if (req.url === '/' || req.url === '/plain') {
      res.setHeader('Content-Type', 'text/html');
      res.end('<script type="module" src="/tools/parallel-browser.mjs"></script>');
    } else if (req.url === '/stalled/threaded.js') {
      res.setHeader('Content-Type', 'text/javascript');
      res.end(`
        export default () => ({ memory: { buffer: new SharedArrayBuffer(16) } });
        export const initThreadPool = () => new Promise(() => {});
      `);
    } else if (req.url === '/inputs') {
      res.end(JSON.stringify({ scenarios, lanes, interactive }));
    } else if (req.method === 'POST' && req.url === '/result') {
      let text = '';
      req.setEncoding('utf8');
      for await (const data of req) text += data;
      res.end();
      try {
        const result = JSON.parse(text);
        if (result.error) fail(new Error(result.error + '\n' + result.stack));
        else if (result.runs) isolated = result.runs;
        else {
          assert.equal(result.plain, isolated[0].results[0][1], 'non-isolated serial fallback');
          finish(isolated);
        }
      } catch (e) { fail(e); }
    } else {
      let file;
      if (interactive && (req.url === '/tools/parallel-play.mjs' ||
        /^\/play\/(?:engine\.mjs|runtime\.mjs|resources\.mjs|pool\.mjs|(?:threaded|client)(?:\.js|_bg\.wasm))$/.test(req.url))) {
        res.setHeader('Content-Security-Policy', "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self'");
        file = req.url.startsWith('/tools/') ? req.url.slice(1) : join(target, req.url.slice(1));
      } else if (['/tools/parallel-browser.mjs', '/tools/movie-browser.mjs'].includes(req.url)) {
        file = req.url.slice(1);
      } else if (req.url === '/serial/serial.wasm' || req.url === '/stalled/serial.wasm' ||
        /^\/pkg\/(?:media\.wasm|rera21-(?:movie|match)\.mjs|battle-worker\.mjs|threaded\.js|threaded_bg\.wasm|serial\.wasm|snippets\/[\w-]+\/(?:src\/)?[\w.-]+\.js)$/.test(req.url)) {
        file = join(target, 'web', req.url.slice(req.url.indexOf('/', 1) + 1));
      }
      if (!file) return res.writeHead(404).end();
      res.setHeader('Content-Type', file.endsWith('.wasm') ? 'application/wasm' : 'text/javascript');
      try { res.end(readFileSync(file)); } catch (e) { res.writeHead(404).end(); fail(e); }
    }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const child = spawn(chrome, ['--headless', '--mute-audio', '--no-first-run', '--no-default-browser-check',
    '--disable-background-networking', '--user-data-dir=' + dir, 'http://127.0.0.1:' + server.address().port],
    { stdio: ['ignore', 'ignore', 'inherit'] });
  const done = new Promise(resolve => child.once('close', resolve));
  child.on('error', fail);
  child.on('exit', code => fail(Error('Browser exited early ' + code)));
  const timer = setTimeout(() => fail(Error('Browser replay timed out')), 180000);
  try {
    return await report;
  } finally {
    clearTimeout(timer);
    child.kill();
    await done;
    server.close();
    server.closeAllConnections();
    rmSync(dir, { force: true, recursive: true });
  }
}
const all = await browser();
const runs = all.filter(r => !r.interactive);
const clients = all.filter(r => r.interactive);
if (interactive) {
  const playable = scenarios.filter(s => !s.host && !s.diagnostic);
  assert.deepEqual(clients.map(r => [r.name, r.threads]), lanes.flatMap(t => playable.map(s => [s.name, t])));
  for (const client of clients) inspect('play', client);
}
assert.deepEqual(runs.map(r => [r.name, r.threads]), lanes.flatMap(t => scenarios.map(s => [s.name, t])));
for (const run of runs) inspect('wasm', run);
console.log('PASS: Native and browser serial / parallel battle replays, helper work and serial fallback');
