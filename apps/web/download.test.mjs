import assert from 'node:assert/strict';
import test from 'node:test';
import { checkRange, httpsURL, packageSpec } from './download.mjs';

test('custom sources require HTTPS without credentials and cannot inherit a digest', () => {
  const spec = {url:'https://example.org/ra2.zip', bytes:123, sha256:'a'.repeat(64)};
  for (const x of ['javascript:0', 'http://example.org/', 'https://user@example.org/', '/relative']) {
    assert.throws(() => httpsURL(x), {code:'url'});
  }
  assert.deepEqual(packageSpec(spec.url+'#file', spec), spec);
  assert.deepEqual(packageSpec(spec.url+'?mirror=1', spec), {url:spec.url+'?mirror=1'});
  assert.throws(() => packageSpec(spec.url, {...spec,sha256:''}), {code:'catalog'});
});
test('resume requires a matching range or a complete replacement', () => {
  const r = (status,length,range) => new Response('body', {status,headers:{
    'Content-Length':length, 'Content-Range':range
  }});
  assert.equal(checkRange(r(206,90,'bytes 10-99/100'),10,100),10);
  assert.equal(checkRange(r(200,100,''),10,100),0);
  assert.throws(()=>checkRange(r(206,90,'bytes 9-98/100'),10,100),{code:'range'});
  assert.throws(()=>checkRange(r(200,90,''),10,100),{code:'range'});
  assert.throws(()=>checkRange(r(200,2**31,''),0),{code:'limit'});
});

test('clearing partial downloads respects a concurrent transfer in another tab', async () => {
  const {clearDownloads} = await import('./download.mjs');
  const {locks} = navigator;
  if (!locks) return;
  await locks.request('rera21-downloads', {mode:'shared'}, async () => {
    await assert.rejects(clearDownloads(), {code:'inUse'});
  });
});
