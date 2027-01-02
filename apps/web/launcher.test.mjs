import test from 'node:test';
import assert from 'node:assert/strict';
import {language, translate} from './launcher.mjs';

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
