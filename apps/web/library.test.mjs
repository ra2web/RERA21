import assert from 'node:assert/strict';
import test from 'node:test';
import { crc32, deflateRawSync } from 'node:zlib';
import { importFiles, cachedFiles, clearProfile, saveProfile } from './library.mjs';

const base = ['ra2.mix', 'language.mix', 'multi.mix'];
const yuri = ['langmd.mix', 'ra2md.mix', 'multimd.mix'];
const loose = (names = base) => names.map(name => new File([name], name));
const temporary = { save: false };

// Produce single-entry fixtures, including streaming ZIPs with data descriptors.
function archive({ name = 'RA2/extra.mix', body = 'sample', flags = 0, method = 8,
  size, checksum, mode = 0, localName = name, trailing = '' } = {}) {
  const data = Buffer.from(body);
  const packed = method === 8 ? deflateRawSync(data) : data;
  const local = Buffer.alloc(30);
  local.writeUInt32LE(0x04034b50);
  local.writeUInt16LE(flags, 6);
  local.writeUInt16LE(method, 8);
  local.writeUInt32LE(checksum ?? crc32(data), 14);
  local.writeUInt32LE(packed.length, 18);
  local.writeUInt32LE(size ?? data.length, 22);
  local.writeUInt16LE(Buffer.byteLength(localName), 26);
  const dir = Buffer.alloc(46);
  dir.writeUInt32LE(0x02014b50);
  local.copy(dir, 6, 4);
  dir.writeUInt16LE(Buffer.byteLength(name), 28);
  dir.writeUInt16LE(mode, 40);
  const descriptor = flags & 8 ? local.slice(14, 26) : Buffer.alloc(0);
  if (flags & 8) local.fill(0, 14, 26);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50);
  end.writeUInt16LE(1, 8);
  end.writeUInt16LE(1, 10);
  end.writeUInt32LE(dir.length + Buffer.byteLength(name), 12);
  end.writeUInt32LE(local.length + Buffer.byteLength(localName) + packed.length + descriptor.length, 16);
  end.writeUInt16LE(Buffer.byteLength(trailing), 20);
  return new File([local, localName, packed, descriptor, dir, name, end, trailing], 'files.ZIP');
}

test('mixed local files and stored/deflated ZIPs expose flat File objects in order', async () => {
  const files = [
    archive({ name: 'RA2/RA2.MIX', method: 0, trailing: 'comment', body: 'stored' }),
    archive({ name: 'RA2/language.mix', flags: 8, body: 'deflated' }),
    ...loose(['multi.mix', ...yuri, 'A00.BIK', 'subtitle.txt', 'SUBTITLEMD.TXT', 'rules.ini']),
    new File([], 'empty.mix'), archive({ name: '__MACOSX/._RA2.MIX' })
  ];
  const events = [];
  const result = await importFiles(files, 'yuri', { ...temporary, onProgress: e => events.push(e) });
  assert.deepEqual(result.map(f => f.name),
    ['RA2.MIX', 'language.mix', 'multi.mix', ...yuri, 'A00.BIK', 'subtitle.txt', 'SUBTITLEMD.TXT']);
  assert.equal(await result[0].text(), 'stored');
  assert.equal(await result[1].text(), 'deflated');
  assert.equal(result[2], files[2]);
  assert.equal(events.at(-1).loaded, events.at(-1).total);
  assert.equal(events.at(-1).total, result.reduce((n, f) => n + f.size, 0));
  assert.ok(events.every((e, i) => !i || e.loaded >= events[i - 1].loaded));
});

test('incomplete profiles, empty placeholders and ambiguous flat names fail before storage', async () => {
  await assert.rejects(importFiles(loose(), 'yuri'), { code: 'missing', files: yuri });
  await assert.rejects(importFiles(loose(yuri), 'yuri'), { code: 'missing', files: base });
  await assert.rejects(importFiles([new File([], 'ra2.mix')], 'ra2'), { code: 'missing' });
  await assert.rejects(importFiles([...loose(), archive({ name: 'folder/RA2.MIX' })], 'ra2'), { code: 'duplicate' });
  await assert.rejects(importFiles(loose(), 'unknown'), TypeError);
  await assert.rejects(saveProfile(loose(yuri), 'yuri'), { code: 'missing' });
  await assert.rejects(cachedFiles('other'), TypeError);
  await assert.rejects(clearProfile('other'), TypeError);
});

test('reject traversal, links, encryption, unsupported codecs and malformed ZIPs', async () => {
  for (const [fixture, code] of [
    [{ name: '../x.mix' }, 'zipInvalid'], [{ name: 'dir\\..\\x.mix' }, 'zipInvalid'],
    [{ name: '/x.mix' }, 'zipInvalid'], [{ name: 'C:/x.mix' }, 'zipInvalid'],
    [{ mode: 0o120777 }, 'zipUnsupported'], [{ flags: 1 }, 'zipUnsupported'],
    [{ method: 99 }, 'zipUnsupported'], [{ checksum: 123 }, 'zipInvalid'],
    [{ method: 0, checksum: 123 }, 'zipInvalid'], [{ localName: 'RA2/other.mix' }, 'zipInvalid'],
    [{ size: 1, body: 'x'.repeat(100000) }, 'zipInvalid'], [{ size: 300 }, 'zipInvalid'],
    [{ size: (1 << 30) + 1 }, 'limit'], [{ name: 'subtitle.txt', size: (4 << 20) + 1 }, 'limit']
  ]) {
    await assert.rejects(importFiles([...loose(), archive(fixture)], 'ra2', temporary), { code });
  }
  await assert.rejects(importFiles([new File(['bad'], 'short.zip')], 'ra2'), { code: 'zipInvalid' });
});

test('cancellation and validation failure stop before writes', async () => {
  const controller = new AbortController();
  await assert.rejects(importFiles([...loose(), archive()], 'ra2', {
    signal: controller.signal, onProgress: ({ name }) => {
      if (name === 'extra.mix') controller.abort();
    }
  }), { name: 'AbortError' });
  await assert.rejects(importFiles(loose(), 'ra2', {
    validate: async files => { assert.equal(files.length, 3); throw Error('Bad MIX'); }
  }), /Bad MIX/);
  await assert.rejects(saveProfile(loose(), 'ra2', { signal: controller.signal }), { name: 'AbortError' });
});

test('temporary import keeps large loose files lazy', async () => {
  const file = new File([], 'large.bik');
  Object.defineProperty(file, 'size', { value: 1 << 30 });
  file.slice = file.arrayBuffer = file.stream = () => assert.fail('movie was eagerly read');
  const result = await importFiles([...loose(), file], 'ra2', temporary);
  assert.equal(result.at(-1), file);
});

test('a selected installation directory ignores backups and nested installations', async () => {
  const root = [...loose(), new File(['broken'], 'backup.zip')];
  const nested = loose();
  for (const file of root) Object.defineProperty(file, 'webkitRelativePath', {value:'game/'+file.name});
  for (const file of nested) Object.defineProperty(file, 'webkitRelativePath', {value:'game/old/'+file.name});
  const files = await importFiles([...nested, ...root], 'ra2', temporary);
  assert.deepEqual(files.map(x=>x.name), base);
});
