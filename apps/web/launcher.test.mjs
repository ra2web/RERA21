import test from 'node:test';
import assert from 'node:assert/strict';
import {language, openAudio, translate} from './launcher.mjs';

test('an explicit locale overrides the saved and browser languages', () => {
  assert.equal(language('en','zh',['zh-CN']), 'en');
  assert.equal(language('zh','en',['en-US']), 'zh');
  assert.equal(language('unknown','en',['zh-TW']), 'en');
  assert.equal(language(null,null,['zh-Hant-HK']), 'zh');
  assert.equal(language(null,null,['fr-FR','zh-CN']), 'en');
  assert.equal(language(null,null), 'en');
});

test('browser labels change without switching the chosen game', () => {
  assert.equal(translate('en')('yuri'), 'Yuri’s Revenge');
  assert.equal(translate('zh')('yuri'), '尤里的复仇');
  assert.equal(translate('en')('play'), 'Play');
  assert.equal(translate('zh')('play'), '开始游戏');
});

test('audio starts with launch, retries after a blocked gesture and ends with the session', async t => {
  const canvas = new EventTarget(), session = new AbortController();
  const calls = [];
  class Context {
    state = 'suspended';
    async resume() {
      calls.push('resume');
      if (calls.length === 1) throw new Error('Activation required');
      this.state = 'running';
    }
    async close() {
      calls.push('close');
      this.state = 'closed';
    }
  }
  const original = globalThis.AudioContext;
  globalThis.AudioContext = Context;
  t.after(() => {
    if (original) globalThis.AudioContext = original;
    else delete globalThis.AudioContext;
  });
  const audio = openAudio(canvas, session.signal);
  assert.deepEqual(calls, ['resume']);
  await Promise.resolve();
  canvas.dispatchEvent(new Event('pointerdown'));
  assert.equal(audio.state, 'running');
  canvas.dispatchEvent(new Event('keydown'));
  assert.equal(calls.length, 2);
  audio.state = 'interrupted';
  canvas.dispatchEvent(new Event('touchend'));
  assert.equal(audio.state, 'running');
  audio.onstatechange = () => {};
  session.abort();
  assert.equal(audio.onstatechange, null);
  assert.equal(audio.state, 'closed');
  audio.state = 'suspended';
  canvas.dispatchEvent(new Event('keydown'));
  assert.deepEqual(calls, ['resume', 'resume', 'resume', 'close']);
});

test('launch still works when no audio output can be opened', t => {
  const original = globalThis.AudioContext;
  t.after(() => {
    if (original) globalThis.AudioContext = original;
    else delete globalThis.AudioContext;
  });
  globalThis.AudioContext = class {
    constructor() { throw new Error('No device'); }
  };
  assert.equal(openAudio(new EventTarget(), new AbortController().signal), undefined);
});
