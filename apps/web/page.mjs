import { attachInput, readControls, saveControls } from './input.mjs';
import { launcher } from './launcher.mjs';
import { openEngine, watchProgress } from './runtime.mjs';

const $ = selector => document.querySelector(selector);
const main = $('#stage');
const status = $('output');
const website = $('#website');
const fullscreen = main.requestFullscreen || main.webkitRequestFullscreen;
const exitFull = document.exitFullscreen || document.webkitExitFullscreen;
const isFull = () => document.fullscreenElement || document.webkitFullscreenElement;
$('#website button').onclick = () => website.close();

// Read-only diagnostics. The count is sampled on the coordinator and sent
// only when it changes, on an existing frame message.
let runtime = null;
Object.defineProperty(window, 'rera21Workers', {
  value: () => runtime && Object.freeze({ ...runtime })
});

async function start({files,font,profile,direct,locale,t,lock,mouse,audio,signal,prepared,stop:done,ready}) {
  const canvas = $('canvas');
  const { worker, stats } = await openEngine(window, undefined, signal);
  prepared();
  runtime = stats;
  canvas.hidden=false;
  website.onclose=()=>canvas.focus();
  let nextSample = 0;
  function play(pcm, rate) {
    if (audio?.state !== 'running' || document.hidden || stopped) return;
    const count = pcm.length / 2;
    const buffer = audio.createBuffer(2, count, rate);
    const l = buffer.getChannelData(0), r = buffer.getChannelData(1);
    for (let i = 0; i < count; i++) {
      l[i] = pcm[i * 2];
      r[i] = pcm[i * 2 + 1];
    }
    const source = audio.createBufferSource();
    source.buffer = buffer;
    source.connect(audio.destination);
    if (nextSample < audio.currentTime || nextSample > audio.currentTime + 0.4) {
      nextSample = audio.currentTime + 0.065;
    }
    source.start(nextSample);
    nextSample += buffer.duration;
  }

  const supported = Boolean(fullscreen && exitFull &&
    (document.fullscreenEnabled ?? document.webkitFullscreenEnabled ?? true));
  const fullState = () => [isFull() === main, supported];
  const updateFull = () => send({ fullscreen: fullState() });
  let noticeTimer;
  function fullError() {
    if (stopped) return;
    const notice = $('#notice');
    notice.textContent = t('fullError');
    notice.hidden = false;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => { notice.hidden = true; }, 3000);
  }
  async function toggleFull() {
    try {
      if (isFull() === main) await exitFull.call(document);
      else await fullscreen.call(main);
    } catch {
      fullError();
    }
    if (!stopped && active) canvas.focus({ preventScroll: true });
  }
  document.addEventListener('fullscreenerror', fullError);
  document.addEventListener('webkitfullscreenerror', fullError);
  document.addEventListener('fullscreenchange', updateFull);
  document.addEventListener('webkitfullscreenchange', updateFull);
  let context, surface, recycled;
  let live = false, active = !document.hidden, busy = false, stopped = false;
  function send(m) {
    if (m.focus !== undefined) active = m.focus;
    worker.postMessage(m);
    if (m.focus) paint();
  }
  const input = attachInput(canvas, send, { lock, mouse, toggleFull: supported ? toggleFull : null });
  // A coordinator waiting for a failed helper cannot process its own timer.
  const watch = watchProgress(document, () => !live || busy, () => stop(t('stalled')));
  function stop(message) {
    if (stopped) return;
    stopped = true;
    live = false;
    watch.dispose();
    worker.onerror = worker.onmessageerror = worker.onmessage = null;
    input.dispose();
    worker.terminate();
    runtime = null;
    clearTimeout(noticeTimer);
    $('#notice').hidden = true;
    document.removeEventListener('fullscreenchange',updateFull);
    document.removeEventListener('webkitfullscreenchange',updateFull);
    document.removeEventListener('fullscreenerror', fullError);
    document.removeEventListener('webkitfullscreenerror', fullError);
    if (isFull() === main) toggleFull();
    const fresh = canvas.cloneNode(false);
    fresh.hidden = true;
    canvas.replaceWith(fresh);
    // A new session gets its own worker, canvas and input listeners.
    website.onclose = null;
    done(message);
  }
  function paint() {
    if (!live || !active || busy) return;
    busy = true;
    input.beforeFrame();
    // Without OffscreenCanvas, return the last blitted frame's private
    // backing store instead of allocating another full image on every tick.
    if (recycled) {
      worker.postMessage({ frame: true, recycled }, [recycled.buffer]);
      recycled = null;
    } else send({ frame: true });
  }
  if (audio) {
    const syncAudio = () => {
      if (stopped) return;
      nextSample = 0;
      send({ sound: audio.state === 'running' });
    };
    audio.onstatechange = syncAudio;
    syncAudio();
  }
  worker.onmessageerror = () => stop(t('stalled'));
  worker.onerror = e => stop(e.message || t('worker'));
  worker.onmessage = ({ data: m }) => {
    if (m.error) {
      const detail = String(m.error).replace(/^missing required pack: /, t('missing')+' · ');
      return stop(t('failed')+' · '+detail.slice(0,300));
    }
    if (m.visitWebsite && live && active && !stopped) {
      const tab = window.open('about:blank', '_blank');
      if (tab) {
        tab.opener = null;
        tab.location.replace('https://rera21.org/');
      } else {
        // Worker events may arrive after the browser's user activation expires.
        website.showModal();
      }
      return;
    }
    if (m.controls !== undefined) saveControls(m.controls);
    if (m.ready) {
      watch.progress();
      document.title = [m.label, t(profile), 'Web'].join(' · ');

      if (!surface) {
        canvas.width = m.width;
        canvas.height = m.height;
      }
      live = true;
      busy = true; // The worker always sends its first frame after ready.
      if (!active) send({ focus: false });
    }
    if (m.pcm) play(m.pcm, m.rate);
    if (m.frame) {
      watch.progress();
      if (m.completedTasks !== undefined) stats.completedTasks = m.completedTasks;
      if (m.renderTasks !== undefined) stats.renderTasks = m.renderTasks;
      if (m.pixels) {
        try {
          context.putImageData(new ImageData(m.pixels, canvas.width, canvas.height), 0, 0);
        } catch {
          return stop(t('displayError'));
        }
        recycled = m.pixels;
      }
      if (m.quit) return stop('');
      if (!status.hidden) {
        status.hidden = true;
        ready();
        if (active) canvas.focus({ preventScroll: true });
      }
      input.sync(m);
      busy = false;
      requestAnimationFrame(paint);
    }
  };
  try {
    surface = canvas.transferControlToOffscreen?.();
    context = surface ? null : canvas.getContext('2d', { alpha: false });
    if (!surface && !context) return stop(t('displayError'));
    worker.postMessage({
      boot: true, files, font, surface, profile, direct, locale, fullscreen: fullState(), controls: readControls()
    }, surface ? [surface] : []);
  } catch {
    stop(t('worker'));
  }
}

launcher(start);
