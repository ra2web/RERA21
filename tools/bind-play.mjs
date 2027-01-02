// Replace only the generated Rayon bootstrap import. The default no-bundler
// helper spawns blob workers, which are deliberately excluded by the site CSP.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync, copyFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const [source, output] = process.argv.slice(2);
const glue = readFileSync(join(source, 'threaded.js'), 'utf8');
const helper = /^(import \{ startWorkers \} from )'\.\/snippets\/wasm-bindgen-rayon-[\da-f]+\/src\/workerHelpers\.no-bundler\.js';$/m;
const bound = glue.replace(helper, "$1'./pool.mjs';");
if (bound === glue || bound.includes('./snippets/') || !bound.includes('export function initThreadPool(')) {
  throw Error('Unexpected Wasm thread bindings. Check the worker bootstrap before publishing.');
}
writeFileSync(join(output, 'threaded.js'), bound);
copyFileSync(join(source, 'threaded_bg.wasm'), join(output, 'threaded_bg.wasm'));

// The website publishes this exact directory. Refuse any unreviewed asset.
const { ASSETS } = await import('../apps/harmonyos/entry/src/main/ets/pages/Origin.ts');
const expected = [...ASSETS, 'pool.mjs', 'threaded.js', 'threaded_bg.wasm'].sort();
assert.deepEqual(readdirSync(output).sort(), expected);
