// Only the deployment supplies default mirrors. Custom URLs are never sent to
// a proxy or written to the game library.
const maxBytes = 2 ** 30;
const fail = code => { throw Object.assign(new Error(code), { code }); };

export function httpsURL(value) {
  let url;
  try { url = new URL(value); } catch { fail('url'); }
  if (url.protocol !== 'https:' || url.username || url.password) fail('url');
  url.hash = '';
  return url.href;
}

export function packageSpec(value, preset) {
  const url = httpsURL(value);
  if (url !== preset?.url) return { url };
  if (!Number.isSafeInteger(preset.bytes) || preset.bytes < 1 || preset.bytes > maxBytes ||
      !/^[0-9a-f]{64}$/.test(preset.sha256)) fail('catalog');
  return { url, bytes: preset.bytes, sha256: preset.sha256 };
}

export function checkRange(response, from, size) {
  if (!response.ok || !response.body) fail('network');
  const length = Number(response.headers.get('content-length'));
  if (response.status === 206) {
    if (!from || !size || response.headers.get('content-range') !==
          'bytes ' + from + '-' + (size - 1) + '/' + size) fail('range');
  } else if (response.status === 200) {
    from = 0; // The mirror ignored the Range header.
  } else fail('network');
  if (length && size && length + from !== size) fail('range');
  if (length > maxBytes) fail('limit');
  return from;
}

async function partial(spec) {
  if (!spec.sha256 || !navigator.storage?.getDirectory) return;
  try {
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle('downloads', { create: true });
    const key = spec.sha256 + '.part';
    const handle = await dir.getFileHandle(key, { create: true });
    if (handle.createWritable) return { handle, remove: () => dir.removeEntry(key) };
  } catch { /* Streaming to a Blob also works in a private browser session. */ }
}

function verify(file, spec, signal, progress) {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL('./download.mjs', import.meta.url), { type:'module' });
    const stop = (error) => {
      signal.removeEventListener('abort', cancel);
      worker.terminate();
      if (error) reject(error);
      else resolve();
    };
    const cancel = () => stop(signal.reason);
    signal.addEventListener('abort', cancel, { once:true });
    worker.onerror = () => stop(new Error('Verification worker failed'));
    worker.onmessage = ({data}) => {
      if (data.loaded) progress('verify', data.loaded, spec.bytes);
      else if (data.error) stop(Object.assign(new Error('Verification failed'), {code:'verifyFailed'}));
      else if (data.digest !== spec.sha256) stop(Object.assign(new Error('Checksum mismatch'), {code:'checksum'}));
      else stop();
    };
    worker.postMessage(file);
  });
}

async function transfer(spec, profile, signal, progress, consume) {
  const part = await partial(spec);
  let loaded = part ? (await part.handle.getFile()).size : 0;
  if (loaded > spec.bytes) loaded = 0;
  let blob;
  if (!loaded || loaded !== spec.bytes) {
    const headers = loaded ? {Range:'bytes=' + loaded + '-'} : {};
    progress('download', loaded, spec.bytes);
    const response = await fetch(spec.url, {signal, headers, credentials:'omit', referrerPolicy:'no-referrer'});
    if (new URL(response.url).protocol !== 'https:') fail('url');
    loaded = checkRange(response, loaded, spec.bytes);
    const total = spec.bytes || Number(response.headers.get('content-length')) || 0;
    const stream = response.body.pipeThrough(new TransformStream({
      transform(chunk, controller) {
        loaded += chunk.byteLength;
        if (loaded > (spec.bytes || maxBytes)) fail('limit');
        progress('download', loaded, total);
        controller.enqueue(chunk);
      }
    }));
    if (part) {
      const out = await part.handle.createWritable({keepExistingData:loaded > 0});
      try {
        if (loaded) await out.seek(loaded);
        await stream.pipeTo(out, {signal, preventAbort:true, preventClose:true});
      } finally {
        // Close even on interruption so a later request can resume this exact digest.
        await out.close();
      }
    } else {
      blob = await new Response(stream).blob();
    }
  }
  signal.throwIfAborted();
  blob ??= await part.handle.getFile();
  if (!blob.size || (spec.bytes && blob.size !== spec.bytes)) fail('network');
  const file = new File([blob], profile + '.zip', {type:'application/zip'});
  try {
    if (spec.sha256) {
      progress('verify',0,file.size);
      await verify(file, spec, signal, progress);
    }
    signal.throwIfAborted();
    const result = await consume(file);
    await part?.remove().catch(() => {});
    return result;
  } catch (e) {
    if (e.code === 'checksum') await part?.remove().catch(() => {});
    throw e;
  }
}

const directoryLock = 'rera21-downloads';

export async function clearDownloads() {
  const clear = async () => {
    const root = await navigator.storage.getDirectory();
    try { await root.removeEntry('downloads', {recursive:true}); }
    catch (e) { if (e.name !== 'NotFoundError') throw e; }
  };
  if (!navigator.locks) return clear();
  return navigator.locks.request(directoryLock, {ifAvailable:true}, lock => {
    if (!lock) fail('inUse');
    return clear();
  });
}

export function download(spec, profile, signal, progress, consume) {
  const run = () => transfer(spec,profile,signal,progress,consume);
  if (!spec.sha256 || !navigator.locks) return run();
  return navigator.locks.request(directoryLock, {mode:'shared',signal}, () =>
    navigator.locks.request('rera21-' + spec.sha256, {signal}, run));
}

// Keep hashing off the main thread and reuse the game's existing SHA-256 dependency.
if (typeof DedicatedWorkerGlobalScope !== 'undefined' && self instanceof DedicatedWorkerGlobalScope) {
  self.onmessage = async ({data:file}) => {
    try {
      const {default:init, ArchiveDigest} = await import('./client.js');
      await init();
      const hash = new ArchiveDigest();
      for (let offset = 0; offset < file.size;) {
        const buf = new Uint8Array(await file.slice(offset, offset + 2 ** 20).arrayBuffer());
        if (!buf.length) throw Error('Incomplete read');
        hash.update(buf);
        offset += buf.length;
        postMessage({loaded:offset});
      }
      postMessage({digest:hash.finish()});
    } catch { postMessage({error:true}); }
  };
}
