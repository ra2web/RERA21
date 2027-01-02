// Keep simulation and rendering off the DOM thread. At most one frame is in flight.
import init, { Client } from './client.js';
import { mountFiles } from './resources.mjs';

let unlockHandled = false;
const touchPhase = { start: 0, move: 1, end: 2, cancel: 3 };
let module, game, context, active = true, sound = false, failed = false;
globalThis.visitWebsite = () => postMessage({ visitWebsite: true });
globalThis.logFault = text => { throw Error(text); };
globalThis.audioSamples = (samples, rate) => {
  if (!sound || !active || !samples.length) return;
  const pcm = samples.slice();
  postMessage({ pcm, rate }, [pcm.buffer]);
};

async function boot({ files, font, surface, profile, direct, locale, controls, fullscreen }) {
  // Workers cannot access localStorage. Keep the session copy even if the
  // host rejects the write, including when switching back from a mouse.
  globalThis.touchSettings = () => controls;
  globalThis.storeTouchSettings = json => {
    controls = json;
    postMessage({ controls });
  };
  await mountFiles(files, font);
  module = await init();
  game = new Client(profile, direct, locale);
  game.set_fullscreen(...fullscreen);
  const width = game.width(), height = game.height();
  if (surface) {
    surface.width = width;
    surface.height = height;
    context = surface.getContext('2d', { alpha: false });
  }
  postMessage({ ready: true, label: game.label(), width, height });
  // Complete the boot handshake even when the page initially lacks focus.
  // Subsequent frames are paced by the visible page.
  frame();
}

function frame() {
  const address = game.paint();
  const info = {
    frame: true, unlockHandled, painted: game.painted(), eligible: game.eligible(), quit: game.quit()
  };
  unlockHandled = false;
  const width = game.width(), height = game.height();
  const pixels = new Uint8ClampedArray(module.memory.buffer, address, width * height * 4);
  if (context) {
    context.putImageData(new ImageData(pixels, width, height), 0, 0);
    info.fullscreenRect = game.fullscreen_rect();
    postMessage(info);
  } else {
    const copy = pixels.slice();
    postMessage({ ...info, fullscreenRect: game.fullscreen_rect(), pixels: copy }, [copy.buffer]);
  }
}

self.onmessage = async ({ data: m }) => {
  if (failed) return;
  try {
    if (m.boot) await boot(m);
    else if (m.sound !== undefined) sound = m.sound;
    else if (!game) return;
    else if (m.frame) frame();
    else if (m.fullscreen) game.set_fullscreen(...m.fullscreen);
    else if (m.capture) game.capture();
    else if (m.contact) {
      const [id, phase, x, y] = m.contact;
      game.contact(id, touchPhase[phase], x, y);
    } else if (m.mouse) game.use_mouse();
    else if (m.pointer) game.pointer(...m.pointer);
    else if (m.wheel) game.wheel(...m.wheel);
    else if (m.key) game.key(...m.key);
    else if (m.text) game.text(m.text);
    else if (m.leave) game.leave();
    else if (m.unlock) {
      game.unlock();
      unlockHandled = true;
    } else if (m.reset) game.reset_input();
    else if (m.modifiers !== undefined) game.modifiers(m.modifiers);
    else if (m.focus !== undefined) {
      active = m.focus;
      game.focus(active);
    }
  } catch (e) {
    failed = true;
    postMessage({ error: String(e) });
  }
};
