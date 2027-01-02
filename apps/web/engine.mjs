// Keep simulation and rendering off the DOM thread. At most one frame is in flight.
import { loadClient, presenter, simulationWake } from './runtime.mjs';
import { mountFiles } from './resources.mjs';

let unlockHandled = false;
const touchPhase = { start: 0, move: 1, end: 2, cancel: 3 };
let client, memory, game, present, active = true, sound = false, failed = false;
let frameBytes, lastTasks = 0, lastRenderTasks = 0;
function abort(error) {
  failed = true;
  simulation.stop();
  postMessage({ error: String(error) });
}
const simulation = simulationWake(globalThis, () => game.pump(), abort);
globalThis.visitWebsite = () => postMessage({ visitWebsite: true });
globalThis.logFault = text => { throw Error(text); };
globalThis.audioSamples = (samples, rate) => {
  if (!sound || !active || !samples.length) return;
  const pcm = samples.slice();
  postMessage({ pcm, rate }, [pcm.buffer]);
};

async function prepare(threads) {
  const pool = await loadClient(threads, () => postMessage({ poolStarting: true }));
  client = pool.client;
  memory = pool.api.memory;
  postMessage({ prepared: true, shared: pool.shared, helpers: pool.helpers });
}

async function boot({ files, font, surface, profile, direct, locale, controls, fullscreen }) {
  // Workers cannot access localStorage. Keep the session copy even if the
  // host rejects the write, including when switching back from a mouse.
  globalThis.touchSettings = () => controls;
  globalThis.storeTouchSettings = json => {
    controls = json;
    postMessage({ controls });
  };
  await mountFiles(files, font);
  game = new client.Client(profile, direct, locale);
  game.set_fullscreen(...fullscreen);
  const width = game.width(), height = game.height();
  frameBytes = width * height * 4;
  if (surface) {
    surface.width = width;
    surface.height = height;
    present = presenter(surface.getContext('2d', { alpha: false }), width, height, client.helpers() > 0);
  }
  postMessage({ ready: true, label: game.label(), width, height });
  // Complete the boot handshake even when the page initially lacks focus.
  // Subsequent frames are paced by the visible page.
  frame();
}

function frame(recycled) {
  const address = game.paint();
  // Consume the frame before calling back into Wasm, which can grow memory.
  let pixels;
  if (present) present(memory.buffer, address);
  else {
    pixels = recycled ?? new Uint8ClampedArray(frameBytes);
    pixels.set(new Uint8ClampedArray(memory.buffer, address, frameBytes));
  }
  const info = {
    frame: true, unlockHandled, painted: game.painted(), eligible: game.eligible(), quit: game.quit(),
    fullscreenRect: game.fullscreen_rect()
  };
  unlockHandled = false;
  const tasks = client.completed_tasks();
  if (tasks !== lastTasks) info.completedTasks = lastTasks = tasks;
  const renders = client.render_tasks();
  if (renders !== lastRenderTasks) info.renderTasks = lastRenderTasks = renders;
  if (pixels) {
    info.pixels = pixels;
    postMessage(info, [pixels.buffer]);
  } else postMessage(info);
  if (active && !info.quit) simulation.start();
  else simulation.stop();
}

self.onmessage = async ({ data: m }) => {
  if (failed) return;
  try {
    if (m.prepare) await prepare(m.threads);
    else if (m.boot) await boot(m);
    else if (m.sound !== undefined) sound = m.sound;
    else if (!game) return;
    else if (m.frame) frame(m.recycled);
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
      if (!active) simulation.stop();
      game.focus(active);
    }
  } catch (e) {
    abort(e);
  }
};
