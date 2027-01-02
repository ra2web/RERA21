import { attachInput, readControls, saveControls } from './input.mjs';
import { launcher } from './launcher.mjs';

const $ = selector => document.querySelector(selector);
const main = $('#stage');
const status = $('output');
const toolbar = $('#toolbar');
const website = $('#website');
const fullscreen = main.requestFullscreen || main.webkitRequestFullscreen;
const exitFull = document.exitFullscreen || document.webkitExitFullscreen;
const isFull = () => document.fullscreenElement || document.webkitFullscreenElement;
$('#website button').onclick = () => website.close();

function start({files,font,profile,direct,locale,t,lock,mouse,stop:done,ready}) {
  const canvas = $('canvas');
  const worker = new Worker(new URL('./engine.mjs', import.meta.url), { type: 'module' });
  canvas.hidden=false;
  website.onclose=()=>canvas.focus();
  let audio, nextSample = 0, enabled = false;
  function play(pcm, rate) {
    if (!enabled || audio.state !== 'running' || document.hidden) return;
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
  $('#leave').onclick = () => {
    if (confirm(t('leaveConfirm'))) stop('');
    else canvas.focus();
  };
  let context, surface;
  let live = false, active = !document.hidden, busy = false, stopped = false;
  function send(m) {
    if (m.focus !== undefined) active = m.focus;
    worker.postMessage(m);
    if (m.focus) paint();
  }
  const input = attachInput(canvas, send, { lock, mouse, toggleFull: supported ? toggleFull : null });
  function stop(message) {
    if (stopped) return;
    stopped = true;
    live = false;
    input.dispose();
    worker.terminate();
    if (audio) audio.close();
    audio = null;
    enabled = false;
    nextSample = 0;
    $('#audio').disabled = true;
    $('#audio').textContent = t('audio');
    $('#audio').setAttribute('aria-pressed', 'false');
    clearTimeout(noticeTimer);
    $('#notice').hidden = true;
    toolbar.hidden=true;
    document.removeEventListener('fullscreenchange',updateFull);
    document.removeEventListener('webkitfullscreenchange',updateFull);
    document.removeEventListener('fullscreenerror', fullError);
    document.removeEventListener('webkitfullscreenerror', fullError);
    if (isFull() === main) toggleFull();
    const fresh = canvas.cloneNode(false);
    fresh.hidden = true;
    canvas.replaceWith(fresh);
    // A new session gets its own worker, canvas and input listeners.
    $('#audio').onclick = $('#leave').onclick = website.onclose = null;
    done(message);
  }
  function paint() {
    if (!live || !active || busy) return;
    busy = true;
    input.beforeFrame();
    send({ frame: true });
  }
  $('#audio').disabled = false;
  $('#audio').onclick = async () => {
    audio ??= new AudioContext();
    if (enabled) await audio.suspend();
    else await audio.resume();
    enabled = audio.state === 'running';
    send({ sound: enabled });
    $('#audio').textContent = t(enabled ? 'mute' : 'audio');
    $('#audio').setAttribute('aria-pressed', String(enabled));
    canvas.focus();
  };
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
      if (m.pixels) context.putImageData(new ImageData(m.pixels, canvas.width, canvas.height), 0, 0);
      if (m.quit) return stop('');
      if (!status.hidden) {
        status.hidden = true;
        ready();
        if (active) canvas.focus({ preventScroll: true });
      }
      toolbar.hidden = m.eligible || (supported && !m.fullscreenRect);
      input.sync(m);
      busy = false;
      requestAnimationFrame(paint);
    }
  };
  try {
    surface = canvas.transferControlToOffscreen?.();
    context = surface ? null : canvas.getContext('2d', { alpha: false });
    worker.postMessage({
      boot: true, files, font, surface, profile, direct, locale, fullscreen: fullState(), controls: readControls()
    }, surface ? [surface] : []);
  } catch {
    stop(t('worker'));
  }
}

launcher(start);
