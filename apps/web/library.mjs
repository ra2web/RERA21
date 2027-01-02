// The browser mount consumes flat, case-insensitive names. Keep the minimum
// sets in sync with classic.rs and the limits in sync with resources.mjs.
const base = ['ra2.mix', 'language.mix', 'multi.mix'];
const expansion = ['langmd.mix', 'ra2md.mix', 'multimd.mix'];
const maxFiles = 10_000;
const maxBytes = 4 * 1024 ** 3;
const encoder = new TextEncoder();
const fileIds = new WeakMap();

function fail(code, detail = '') {
  throw Object.assign(Error(code + (detail ? ': ' + detail : '')), { code });
}
function checkProfile(profile) {
  if (profile !== 'ra2' && profile !== 'yuri') throw TypeError('Invalid game profile');
}
function required(profile, names) {
  checkProfile(profile);
  const needed = profile === 'ra2' ? base : [...base, ...expansion];
  const missing = needed.filter(name => !names.has(name));
  if (missing.length) {
    throw Object.assign(Error('Missing: ' + missing.join(', ')), { code: 'missing', files: missing });
  }
}
function add(entries, item) {
  const { name, size } = item;
  if (!size || !/(?:\.(mix|bik)|^subtitle(md)?\.txt)$/i.test(name) || name.startsWith('.')) return;
  if (/[\\/:\p{Cc}]/u.test(name) || encoder.encode(name).length > 2048) fail('zipInvalid');
  if (entries.size >= maxFiles || size > (/\.txt$/i.test(name) ? 4 << 20 : 1 << 30)) fail('limit', name);
  const key = name.toLowerCase();
  if (entries.has(key)) fail('duplicate', name);
  entries.set(key, item);
}

async function read(file, start, size) {
  if (start < 0 || size < 0 || start + size > file.size) fail('zipInvalid');
  const bytes = await file.slice(start, start + size).arrayBuffer();
  if (bytes.byteLength !== size) fail('zipInvalid');
  return new DataView(bytes);
}

// Read only the end record and bounded central directory before expanding
// anything. Never use archive paths as storage keys or extract nested ZIPs.
async function directory(zip, entries, remaining, signal) {
  if (zip.size > maxBytes) fail('limit');
  const tail = await read(zip, Math.max(0, zip.size - 65557), Math.min(65557, zip.size));
  let end = tail.byteLength - 22;
  while (end >= 0 && (tail.getUint32(end, true) !== 0x06054b50 ||
    end + 22 + tail.getUint16(end + 20, true) !== tail.byteLength)) end--;
  if (end < 0) fail('zipInvalid');
  const count = tail.getUint16(end + 10, true);
  const length = tail.getUint32(end + 12, true);
  const offset = tail.getUint32(end + 16, true);
  if (tail.getUint32(end + 4, true) || count !== tail.getUint16(end + 8, true) ||
      count === 0xffff || offset === 0xffffffff || length === 0xffffffff) fail('zipUnsupported');
  if (count > remaining || length > 8 << 20) fail('limit');
  if (offset + length !== zip.size - tail.byteLength + end) fail('zipInvalid');
  signal?.throwIfAborted();
  const dir = await read(zip, offset, length);
  const decoder = new TextDecoder('utf-8', { fatal: true });
  const ranges = [];
  let pos = 0;
  for (let i = 0; i < count; i++) {
    if (pos + 46 > length || dir.getUint32(pos, true) !== 0x02014b50) fail('zipInvalid');
    const u16 = at => dir.getUint16(pos + at, true);
    const u32 = at => dir.getUint32(pos + at, true);
    const nameLength = u16(28);
    const next = pos + 46 + nameLength + u16(30) + u16(32);
    if (!nameLength || nameLength > 2048 || next > length) fail('zipInvalid');
    const rawName = new Uint8Array(dir.buffer, pos + 46, nameLength);
    let path;
    try { path = decoder.decode(rawName).replaceAll('\\', '/'); }
    catch { fail('zipUnsupported'); }
    const parts = path.split('/');
    const name = parts.pop();
    if (/[:\p{Cc}]/u.test(path) || parts.some(p => !p || p === '..') || name === '..') fail('zipInvalid');
    const flags = u16(8), method = u16(10), mode = u32(38) >>> 28;
    if (u16(34) || (flags & ~0x080e) || (method !== 0 && method !== 8)
        || (mode && mode !== 8 && mode !== 4)) fail('zipUnsupported');
    const size = u32(24), packed = u32(20), start = u32(42);
    if (!method && size !== packed) fail('zipInvalid');
    const item = { zip, name, size, packed, flags, method, start, rawName, offset, crc: u32(16) };
    ranges.push(item);
    if (!parts.includes('__MACOSX') && name) add(entries, item);
    pos = next;
  }
  if (pos !== length) fail('zipInvalid');
  ranges.sort((a, b) => a.start - b.start);
  for (let i = 0; i < ranges.length; i++) {
    const item = ranges[i];
    item.offset = ranges[i + 1]?.start ?? offset;
    if (item.start + 30 + item.rawName.length + item.packed > item.offset) fail('zipInvalid');
  }
  return count;
}

const crcTable = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let i = 0; i < 8; i++) n = (n >>> 1) ^ ((n & 1) ? 0xedb88320 : 0);
  return n;
});

async function unpack(item, signal, progress) {
  const { zip, start, rawName, flags, method, packed, size, name, offset, crc } = item;
  const header = await read(zip, start, 30 + rawName.length);
  const data = start + 30 + rawName.length + header.getUint16(28, true);
  if (header.getUint32(0, true) !== 0x04034b50 || header.getUint16(6, true) !== flags ||
      header.getUint16(8, true) !== method || header.getUint16(26, true) !== rawName.length ||
      data + packed > offset || !rawName.every((b, i) => b === header.getUint8(30 + i))) fail('zipInvalid');
  if (!(flags & 8) && (header.getUint32(14, true) !== crc || header.getUint32(18, true) !== packed ||
      header.getUint32(22, true) !== size)) fail('zipInvalid');

  const source = zip.slice(data, data + packed);
  let stream = source.stream();
  if (method === 8) {
    let decoder;
    try { decoder = new DecompressionStream('deflate-raw'); }
    catch { fail('zipUnsupported'); }
    stream = stream.pipeThrough(decoder, { signal });
  }
  let written = 0, checksum = -1;
  // Keep only the current chunk on the JS heap. Let the browser back large
  // response Blobs with its file store. Even stored entries must outlive
  // deletion of a temporary download in the origin-private file system.
  const checked = stream.pipeThrough(new TransformStream({
    transform(chunk, controller) {
      signal?.throwIfAborted();
      written += chunk.length;
      if (written > size) fail('zipInvalid');
      for (let i = 0; i < chunk.length; i++) {
        checksum = (checksum >>> 8) ^ crcTable[(checksum ^ chunk[i]) & 255];
      }
      progress(written);
      controller.enqueue(chunk);
    },
    flush() {
      if (written !== size || (~checksum >>> 0) !== crc) fail('zipInvalid', name);
    }
  }), { signal });
  try {
    const blob = await new Response(checked).blob();
    return new File([blob], name);
  } catch (error) {
    signal?.throwIfAborted();
    if (error.name === 'QuotaExceededError') throw error;
    fail('zipInvalid', name);
  }
}

export async function importFiles(files, profile, { save = true, signal, onProgress, validate } = {}) {
  checkProfile(profile);
  signal?.throwIfAborted();
  const entries = new Map();
  // Directory pickers also return nested backups, unrelated ZIPs and other
  // installations. Only mount the selected root. Explicit ZIP picks are separate.
  if (files[0]?.webkitRelativePath) {
    files = Array.from(files).filter(file =>
      /^[^/]+\/[^/]+$/.test(file.webkitRelativePath) && !/\.zip$/i.test(file.name));
  }
  if (files.length > maxFiles) fail('limit');
  let remaining = maxFiles;
  for (const file of files) {
    signal?.throwIfAborted();
    if (!(file instanceof File)) throw TypeError('Expected File');
    if (/\.zip$/i.test(file.name)) remaining -= await directory(file, entries, remaining, signal);
    else {
      if (--remaining < 0) fail('limit');
      add(entries, file);
    }
  }
  // A standalone expansion may share a previously mounted base installation.
  // Never substitute a missing expansion from a previous import.
  if (profile === 'yuri' && base.some(key => !entries.has(key)) && globalThis.indexedDB) {
    for (const file of await cachedFiles('ra2')) {
      const name = file.name.toLowerCase();
      if (base.includes(name) && !entries.has(name)) add(entries, file);
    }
  }
  required(profile, entries);
  const total = [...entries.values()].reduce((n, item) => n + item.size, 0);
  if (total > maxBytes) fail('limit');
  const result = [];
  let done = 0;
  for (const entry of entries.values()) {
    signal?.throwIfAborted();
    let next = 0;
    const progress = n => {
      if (n < next && n !== entry.size) return;
      next = n + (1 << 20);
      onProgress?.({ name: entry.name, loaded: done + n, total });
    };
    if (entry instanceof File) {
      result.push(entry);
      progress(entry.size);
    } else {
      result.push(await unpack(entry, signal, progress));
    }
    done += entry.size;
  }
  signal?.throwIfAborted();
  await validate?.(result);
  signal?.throwIfAborted();
  if (save) await saveProfile(result, profile, { signal });
  return result;
}

// Store immutable content once across profiles. Hash fixed-size chunks, then
// hash the sequence of digests. A change anywhere must produce a new key.
async function contentId(file, signal) {
  if (fileIds.has(file)) return fileIds.get(file);
  const chunk = 4 << 20;
  const parts = new Uint8Array(Math.ceil(file.size / chunk) * 32);
  for (let start = 0; start < file.size; start += chunk) {
    signal?.throwIfAborted();
    const buffer = await file.slice(start, start + chunk).arrayBuffer();
    const digest = await crypto.subtle.digest('SHA-256', buffer);
    parts.set(new Uint8Array(digest), (start / chunk) * 32);
  }
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', parts));
  const id = Array.from(digest, b => b.toString(16).padStart(2, '0')).join('');
  fileIds.set(file, id);
  return id;
}

async function transaction(mode, signal, execute) {
  signal?.throwIfAborted();
  if (!globalThis.indexedDB) fail('storage');
  const db = await new Promise((resolve, reject) => {
    const open = indexedDB.open('rera21-game-library', 1);
    open.onupgradeneeded = () => {
      open.result.createObjectStore('profiles', { keyPath: 'profile' });
      open.result.createObjectStore('content');
    };
    open.onerror = () => reject(open.error);
    open.onsuccess = () => resolve(open.result);
  });
  try {
    signal?.throwIfAborted();
    return await new Promise((resolve, reject) => {
      const tx = db.transaction(['profiles', 'content'], mode);
      const profiles = tx.objectStore('profiles'), content = tx.objectStore('content');
      const abort = () => { try { tx.abort(); } catch { /* Already committed. */ } };
      signal?.addEventListener('abort', abort, { once: true });
      let value, error;
      tx.onabort = tx.oncomplete = e => {
        signal?.removeEventListener('abort', abort);
        if (e.type === 'complete') resolve(value);
        else reject(signal?.reason ?? error ?? tx.error ?? Error('Storage error'));
      };
      const records = profiles.getAll();
      records.onsuccess = () => {
        try { value = execute(records.result, profiles, content); }
        catch (cause) { error = cause; abort(); }
      };
    });
  } finally { db.close(); }
}

export async function listLibrary() {
  return transaction('readonly', null, records => records.map(({ profile, entries, updatedAt }) => ({
    profile, count: entries.length, bytes: entries.reduce((n, file) => n + file.size, 0), updatedAt
  })));
}

export async function cachedFiles(profile) {
  checkProfile(profile);
  const rows = await transaction('readonly', null, (records, _, content) => {
    const record = records.find(row => row.profile === profile);
    return record?.entries.map(entry => ({ entry, request: content.get(entry.id) })) ?? [];
  });
  return rows.map(({ entry, request }) => {
    if (!(request.result instanceof Blob) || request.result.size !== entry.size) fail('storage');
    const file = new File([request.result], entry.name);
    fileIds.set(file, entry.id);
    return file;
  });
}

// All content references and both profile indexes change in one transaction.
// Quota errors, cancellation and competing tabs cannot leave a half-install.
async function replace(profile, entries, sources, signal) {
  await transaction('readwrite', signal, (records, profiles, content) => {
    const other = records.find(row => row.profile !== profile);
    const previous = new Set(records.flatMap(row => row.entries.map(e => e.id)));
    const keep = new Set(other?.entries.map(e => e.id));
    if (entries) {
      const updatedAt = Date.now();
      // A combined installation can immediately start either game, but never
      // silently replace a separately selected version.
      const ra2 = entries.filter(e => !/md\d*\.mix$|^subtitlemd\.txt$/i.test(e.name));
      const combined = !other && expansion.every(key => entries.some(e => e.name.toLowerCase() === key));
      if (profile === 'ra2' || combined) profiles.put({ profile: 'ra2', entries: ra2, updatedAt });
      if (profile === 'yuri' || combined) profiles.put({ profile: 'yuri', entries, updatedAt });
      const stored = profile === 'yuri' || combined ? entries : ra2;
      for (const { id } of stored) {
        if (!previous.has(id) && !keep.has(id)) content.add(sources.get(id), id);
        keep.add(id);
      }
    } else {
      profiles.delete(profile);
    }
    for (const id of previous) if (!keep.has(id)) content.delete(id);
  });
}

export async function saveProfile(files, profile, { signal } = {}) {
  signal?.throwIfAborted();
  const selected = new Map();
  for (const file of files) {
    if (!(file instanceof File)) throw TypeError('Expected File');
    add(selected, file);
  }
  required(profile, selected);
  const entries = [], sources = new Map();
  let total = 0;
  for (const file of selected.values()) {
    total += file.size;
    if (total > maxBytes) fail('limit');
    const id = await contentId(file, signal);
    entries.push({ name: file.name, size: file.size, id });
    sources.set(id, file.slice());
  }
  await replace(profile, entries, sources, signal);
}

export async function clearProfile(profile) {
  checkProfile(profile);
  await replace(profile, null);
}
