import assert from 'node:assert/strict';
import test from 'node:test';
import { attachInput, readControls, saveControls } from './input.mjs';

const preference = 'rera21.pointerLock';
const escape = { key: 'Escape', code: 'Escape' };

function dispatch(target, type, props = {}) {
  const event = Object.assign(new Event(type, { cancelable: true }), props);
  target.dispatchEvent(event);
  return event;
}

// Exercise the real attachInput and createLock listeners. As in a browser, a
// request, the document's lock change and the worker's next frame are separate.
function setup(t, { supported = true, off = false, mouse = false, focused = true } = {}) {
  const packets = [], captures = [], requests = [];
  const state = { focused, exits: 0 };
  const rect = { left: 20, top: 10, width: 640, height: 320 };
  const classes = new Set();
  state.full = 0;
  const values = new Map(off ? [[preference, 'off']] : []);
  const localStorage = {
    getItem: name => values.get(name) ?? null,
    setItem: (name, value) => values.set(name, value)
  };
  const window = new EventTarget();
  const document = Object.assign(new EventTarget(), {
    hidden: false,
    pointerLockElement: null,
    hasFocus: () => state.focused,
    exitPointerLock() { state.exits++; }
  });
  const canvas = Object.assign(new EventTarget(), {
    ownerDocument: document, width: 1280, height: 960,
    getBoundingClientRect: () => rect,
    setPointerCapture: id => captures.push(id),
    focus() { document.activeElement = canvas; },
    classList: {
      remove: name => classes.delete(name),
      toggle: (name, on) => on ? classes.add(name) : classes.delete(name)
    }
  });
  if (supported) {
    canvas.requestPointerLock = () => new Promise((resolve, reject) => {
      requests.push({ resolve, reject, firstPacket: packets.at(-1) });
    });
  }
  const previous = new Map();
  for (const [name, value] of Object.entries({ window, document, localStorage })) {
    previous.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { configurable: true, value });
  }
  let input;
  t.after(() => {
    input?.dispose();
    for (const [name, descriptor] of previous) {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else delete globalThis[name];
    }
  });
  canvas.focus();
  input = attachInput(canvas, packet => packets.push(packet), { mouse, toggleFull: () => state.full++ });
  const fire = (type, props) => dispatch(canvas, type, {
    pointerId: 7, pointerType: 'mouse', isPrimary: true, button: 0,
    clientX: 120, clientY: 60, movementX: 0, movementY: 0,
    shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, ...props
  });
  const frame = (eligible = true, painted = true) => input.sync({ eligible, painted });
  const change = element => {
    document.pointerLockElement = element;
    dispatch(document, 'pointerlockchange');
  };
  const grant = async () => {
    change(canvas);
    requests.at(-1).resolve();
    await Promise.resolve();
  };
  return {
    input, fire, frame, grant, packets, captures, requests, state, rect, classes,
    values, window, document, canvas, unlocked: () => change(null),
    paint: () => { input.beforeFrame(); frame(); input.beforeFrame(); },
    async lock() {
      frame();
      fire('pointerdown');
      await grant();
      fire('pointerup');
      packets.length = 0;
    }
  };
}

test('absolute motion follows the canvas offset, independent CSS scales and live resize', t => {
  const b = setup(t);
  b.frame(false);
  b.fire('pointermove', { clientX: 96.25, clientY: 29.5, shiftKey: true });
  b.fire('mousemove'); // compatibility event must not duplicate absolute motion
  assert.ok(b.fire('pointerdown', { button: 2, altKey: true }).defaultPrevented);
  b.fire('pointerleave'); // a captured drag can cross the canvas edge
  b.fire('pointerup', { button: 2, ctrlKey: true });
  Object.assign(b.rect, { left: 80, top: 0, width: 800, height: 600 });
  b.fire('pointermove');
  b.fire('pointerleave');
  assert.deepEqual(b.packets, [
    { pointer: ['move', 152.5, 58.5, false, 1] },
    { pointer: ['rightdown', 200, 150, false, 4] },
    { pointer: ['rightup', 200, 150, false, 2] },
    { pointer: ['move', 64, 96, false, 0] },
    { leave: true }
  ]);
  assert.equal(b.requests.length, 0);
  assert.deepEqual(b.captures, [7]);
  assert.ok(!b.classes.has('playing'));
});

test('the activating click lands before lock, then only mousemove supplies scaled deltas', async t => {
  const b = setup(t);
  b.frame(true, false); // first click before a virtual cursor has been painted
  assert.equal(b.requests.length, 0);
  b.fire('pointerdown', { shiftKey: true, ctrlKey: true, altKey: true });
  const down = { pointer: ['down', 200, 150, false, 7] };
  assert.deepEqual(b.requests[0].firstPacket, down);
  assert.equal(b.document.activeElement, b.canvas);
  await b.grant();
  b.fire('pointerleave');
  const motion = { clientX: 600, clientY: 310, movementX: -1.25, movementY: 0.5 };
  b.fire('pointermove', motion);
  b.fire('mousemove', motion);
  b.fire('pointerup', motion);
  b.fire('pointerdown', { ...motion, button: 2 });
  b.fire('pointerup', { ...motion, button: 2 });
  assert.deepEqual(b.packets, [
    down, { capture: true },
    { pointer: ['move', -2.5, 1.5, true, 0] },
    { pointer: ['up', 0, 0, true, 0] },
    { pointer: ['rightdown', 0, 0, true, 0] },
    { pointer: ['rightup', 0, 0, true, 0] }
  ]);
  assert.deepEqual(b.captures, [7]);
  assert.equal(b.requests.length, 1);
});

test('keyboard chords, printable text, wheel units and browser shortcuts stay distinct', t => {
  const b = setup(t);
  const chord = { code: 'KeyQ', key: 'Q', ctrlKey: true, shiftKey: true, altKey: true };
  assert.ok(b.fire('keydown', chord).defaultPrevented);
  b.fire('keydown', { ...chord, repeat: true });
  b.fire('keyup', chord);
  b.fire('keydown', { code: 'KeyA', key: 'A', shiftKey: true });
  assert.ok(!b.fire('keydown', { code: 'KeyR', key: 'r', metaKey: true }).defaultPrevented);
  assert.ok(b.fire('contextmenu').defaultPrevented);
  assert.ok(b.fire('wheel', { deltaY: -150, deltaMode: 0 }).defaultPrevented);
  b.fire('wheel', { deltaY: 3, deltaMode: 1, ctrlKey: true });
  assert.deepEqual(b.packets, [
    { key: ['Ctrl+Shift+Alt+KeyQ', true] }, { key: ['Ctrl+Shift+Alt+KeyQ', false] },
    { key: ['Shift+KeyA', true] }, { text: 'A' },
    { wheel: [2, false] }, { wheel: [-3, true] }
  ]);
});

for (const first of ['keydown', 'pointerlockchange']) {
  test('Escape opens the panel once when ' + first + ' arrives first', async t => {
    const b = setup(t);
    await b.lock();
    if (first === 'pointerlockchange') b.unlocked();
    b.fire('keydown', escape);
    b.unlocked();
    b.fire('keyup', escape);
    b.frame(true); // stale battlefield reply
    b.fire('pointermove');
    b.fire('pointerdown');
    b.fire('wheel', { deltaY: 2, deltaMode: 1 });
    assert.equal(b.state.exits, first === 'keydown' ? 1 : 0);
    b.frame(false);
    b.fire('pointerup'); // the ignored down must not leave a held menu button
    assert.deepEqual(b.packets.filter(m => !m.leave), [{ unlock: true }]);
    b.fire('keydown', escape); // a new press in the menu must work normally
    assert.deepEqual(b.packets.at(-1), { key: ['Escape', true] });
  });
}

test('a visible window that lost focus during loading waits for focus before taking input', t => {
  const b = setup(t, { focused: false });
  b.frame();
  b.fire('pointerdown');
  assert.equal(b.requests.length, 0);
  assert.deepEqual(b.packets, []);
  b.state.focused = true;
  dispatch(b.window, 'focus');
  assert.deepEqual(b.packets, [{ focus: true }]);
  b.frame();
  b.fire('pointerdown');
  assert.ok(b.packets.some(packet => packet.pointer));
});

test('blur cancels a drag and returning to a visible battle requests capture once', async t => {
  const b = setup(t);
  await b.lock();
  b.fire('pointerdown');
  b.packets.length = 0;
  b.state.focused = false;
  dispatch(b.window, 'blur');
  b.document.hidden = true;
  dispatch(b.document, 'visibilitychange');
  b.unlocked();
  b.fire('pointerup');
  b.fire('pointermove');
  b.fire('keydown', escape);
  b.frame();
  assert.ok(!b.classes.has('playing'));
  b.state.focused = true;
  dispatch(b.window, 'focus');
  b.document.hidden = false;
  dispatch(b.document, 'visibilitychange');
  b.frame();
  assert.deepEqual(b.packets.filter(m => !m.leave), [{ focus: false }, { focus: true }]);
  assert.equal(b.state.exits, 1);
  assert.equal(b.requests.length, 2);
  b.fire('pointerdown');
  assert.equal(b.requests.length, 2);
});

test('an unfocused battlefield ignores scroll and zoom input', t => {
  const b = setup(t);
  dispatch(b.window, 'blur');
  b.fire('wheel', { deltaY: -75, deltaMode: 0 });
  b.fire('wheel', { deltaY: 1, deltaMode: 1, ctrlKey: true });
  assert.deepEqual(b.packets, [{ focus: false }]);
});

test('all touch IDs reach the gesture recognizer and pen stays absolute', t => {
  const b = setup(t);
  b.frame();
  const touch = { pointerType: 'touch', pointerId: 23 };
  const second = { ...touch, pointerId: 24, isPrimary: false };
  b.fire('pointerdown', touch);
  b.fire('pointerdown', second);
  b.fire('pointermove', second);
  b.fire('pointercancel', second);
  b.fire('pointerleave', second);
  b.fire('pointerup', touch);
  b.fire('pointerdown', { pointerType: 'pen', pointerId: 31 });
  b.fire('pointercancel', { pointerType: 'pen', pointerId: 31 });
  b.fire('pointerup', { pointerType: 'pen', pointerId: 31 });
  assert.equal(b.requests.length, 0);
  assert.deepEqual(b.captures, [23, 24, 31]);
  assert.deepEqual(b.packets, [
    { contact: [23, 'start', 200, 150] }, { contact: [24, 'start', 200, 150] },
    { contact: [24, 'move', 200, 150] }, { contact: [24, 'cancel', 200, 150] },
    { contact: [23, 'end', 200, 150] },
    { pointer: ['down', 200, 150, false, 0] }, { leave: true }
  ]);
});

test('a captured touch outside the canvas or with lost capture cannot click', t => {
  const b = setup(t);
  b.frame();
  const touch = { pointerType: 'touch' };
  b.fire('pointerdown', touch);
  b.fire('pointermove', { ...touch, clientX: 660 });
  b.fire('pointerup', touch);
  b.fire('pointerleave', touch);
  b.fire('pointerdown', touch);
  b.fire('lostpointercapture', touch);
  b.fire('pointerup', touch);
  assert.deepEqual(b.packets, [
    { contact: [7, 'start', 200, 150] }, { contact: [7, 'cancel', 1280, 150] },
    { contact: [7, 'start', 200, 150] }, { contact: [7, 'cancel', 200, 150] }
  ]);
});

test('touch withdraws a pending mouse lock without sending Escape', async t => {
  const b = setup(t);
  b.frame();
  b.fire('pointerdown');
  b.fire('pointerup');
  b.packets.length = 0;
  b.fire('pointerdown', { pointerType: 'touch' });
  await b.grant();
  assert.equal(b.state.exits, 1);
  b.unlocked();
  b.fire('pointerup', { pointerType: 'touch' });
  assert.deepEqual(b.packets, [
    { contact: [7, 'start', 200, 150] }, { contact: [7, 'end', 200, 150] }
  ]);
});

test('touch settings survive reloads independently of pointer lock and tolerate denied storage', t => {
  const b = setup(t, { off: true });
  assert.equal(readControls(), undefined);
  const saved = JSON.stringify({ stick: true, dock: 1 });
  saveControls(saved);
  saveControls({ dock: 2 });
  saveControls('x'.repeat(4097));
  assert.equal(readControls(), saved);
  assert.equal(b.values.get(preference), 'off');
  b.values.set('rera21.touch.v1', 'x'.repeat(4097));
  assert.equal(readControls(), undefined);
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true, get() { throw new Error('storage access denied'); }
  });
  assert.doesNotThrow(() => saveControls(saved));
  assert.equal(readControls(), undefined);
});

test('blur drops contact IDs and only a physical mouse can switch back and lock', t => {
  const b = setup(t);
  b.frame();
  const touch = { pointerType: 'touch' };
  assert.ok(b.fire('pointerdown', touch).defaultPrevented);
  dispatch(b.window, 'blur');
  dispatch(b.window, 'focus');
  b.frame();
  b.fire('pointerup', touch);
  b.fire('pointermove', { sourceCapabilities: { firesTouchEvents: true } });
  b.fire('pointerdown', { sourceCapabilities: { firesTouchEvents: true } });
  b.fire('pointerup', { sourceCapabilities: { firesTouchEvents: true } });
  assert.deepEqual(b.packets, [
    { contact: [7, 'start', 200, 150] }, { focus: false }, { focus: true }
  ]);
  assert.equal(b.requests.length, 0);
  b.fire('pointerdown');
  assert.deepEqual(b.packets.slice(-2), [
    { mouse: true }, { pointer: ['down', 200, 150, false, 0] }
  ]);
  assert.equal(b.requests.length, 1);
});

test('entry and resume capture automatically even with a legacy opt-out', async t => {
  const b = setup(t, { off: true, mouse: true });
  b.frame(false);
  assert.equal(b.requests.length, 0);
  b.frame(true, false);
  b.frame(true, false);
  assert.equal(b.requests.length, 1);
  await b.grant();
  assert.deepEqual(b.packets, [{ capture: true }]);
  b.frame(false);
  assert.equal(b.state.exits, 1);
  b.unlocked();
  b.paint();
  b.frame();
  assert.equal(b.requests.length, 2);
  assert.deepEqual(b.packets.at(-1), { leave: true });
});

test('unlock before tab blur does not synthesize Escape', async t => {
  const b = setup(t);
  await b.lock();
  b.unlocked();
  b.input.beforeFrame(); // a paint can be queued before the browser announces focus loss
  assert.ok(!b.packets.some(m => m.unlock));
  dispatch(b.window, 'blur');
  dispatch(b.window, 'focus');
  b.paint();
  assert.ok(!b.packets.some(m => m.unlock));
});

test('the last visible CSS pixel reaches the game edge', t => {
  const b = setup(t);
  b.fire('pointermove', { clientX: 659, clientY: 329 });
  Object.assign(b.rect, { left: 20.5, top: 10.5 });
  b.fire('pointermove', { clientX: 21, clientY: 11 });
  assert.deepEqual(b.packets, [
    { pointer: ['move', 1279, 959, false, 0] },
    { pointer: ['move', 0, 0, false, 0] }
  ]);
});

test('fullscreen uses the current menu hit area on press and release', t => {
  const b = setup(t);
  const menu = () => b.input.sync({ eligible: false, fullscreenRect: [190, 140, 20, 20] });
  menu();
  for (const pointerType of ['mouse', 'touch']) {
    b.fire('pointerdown', { pointerType });
    b.fire('pointerup', { pointerType });
    b.fire('pointerdown', { pointerType });
    b.fire('pointerup', { pointerType, clientX: 125 });
    b.fire('pointerdown', { pointerType });
    b.fire('pointercancel', { pointerType });
    b.fire('pointerup', { pointerType });
    b.fire('pointerdown', { pointerType });
    b.frame(false);
    menu();
    b.fire('pointerup', { pointerType });
  }
  assert.equal(b.state.full, 2);
  b.fire('keydown', { code: 'Enter', key: 'Enter', altKey: true });
  b.fire('keydown', { code: 'F11', key: 'F11' });
  assert.equal(b.state.full, 4);
});

test('rejection leaves the first drag intact and the next click can lock', async t => {
  const b = setup(t);
  b.frame();
  b.fire('pointerdown');
  b.requests[0].reject(new Error('denied'));
  await Promise.resolve();
  b.fire('pointermove', { clientX: 32 });
  b.fire('pointerup', { clientX: 32 });
  assert.deepEqual(b.packets, [
    { pointer: ['down', 200, 150, false, 0] }, { pointer: ['move', 24, 150, false, 0] },
    { pointer: ['up', 24, 150, false, 0] }
  ]);
  b.fire('pointerdown');
  assert.equal(b.requests.length, 2);
  await b.grant();
  b.fire('pointerup');
  assert.deepEqual(b.packets.at(-1), { pointer: ['up', 0, 0, true, 0] });
});

test('without Pointer Lock, clicks remain usable and disposing removes all input handlers', t => {
  const b = setup(t, { supported: false });
  b.frame();
  b.fire('pointerdown');
  b.fire('pointerup');
  b.input.dispose();
  b.fire('pointerdown');
  b.fire('keydown', escape);
  dispatch(b.window, 'blur');
  assert.ok(!b.classes.has('playing'));
  assert.deepEqual(b.packets, [
    { pointer: ['down', 200, 150, false, 0] }, { pointer: ['up', 200, 150, false, 0] }
  ]);
});

test('release the initiating button even while another mouse button is held', async t => {
  const b = setup(t);
  await b.lock();
  for (const [button, buttons, release] of [[0, 2, 'up'], [2, 1, 'rightup']]) {
    b.fire('pointerdown', { button });
    b.fire('pointermove', { button, buttons });
    assert.deepEqual(b.packets.at(-1), { pointer: [release, 0, 0, true, 0] });
    const count = b.packets.length;
    b.fire('pointerup', { button: 2 - button });
    assert.equal(b.packets.length, count);
  }
});

test('a different primary device cannot end a mouse drag', t => {
  const b = setup(t);
  b.fire('pointerdown');
  const pen = { pointerId: 60, pointerType: 'pen' };
  for (const type of ['pointermove', 'pointerup', 'pointercancel']) b.fire(type, pen);
  b.fire('pointerup');
  assert.deepEqual(b.packets.map(m => m.pointer?.[0]), ['down', 'up']);
});

test('losing canvas focus clears held input without waiting for window blur', async t => {
  const b = setup(t);
  await b.lock();
  b.fire('keydown', { code: 'ArrowDown', key: 'ArrowDown' });
  b.fire('blur');
  assert.deepEqual(b.packets.at(-1), { reset: true });
  assert.equal(b.state.exits, 1);
  b.unlocked();
  assert.equal(b.packets.some(m => m.unlock), false);
});

test('key releases survive Cmd and modifier changes reach a stationary cursor', t => {
  const b = setup(t);
  b.fire('keyup', { code: 'ArrowDown', key: 'ArrowDown', metaKey: true });
  b.fire('keydown', { code: 'ControlLeft', key: 'Control', ctrlKey: true });
  b.fire('keyup', { code: 'ControlLeft', key: 'Control' });
  assert.deepEqual(b.packets[0], { key: ['ArrowDown', false] });
  assert.deepEqual(b.packets.filter(m => 'modifiers' in m), [{ modifiers: 2 }, { modifiers: 0 }]);
});

test('cancelling a special cursor accepts the next gesture only after worker acknowledgement', async t => {
  const b = setup(t);
  await b.lock();
  b.unlocked();
  b.paint();
  b.frame(true);
  b.fire('pointerdown');
  assert.equal(b.requests.length, 1);
  b.input.sync({ eligible: true, painted: false, unlockHandled: true });
  b.fire('pointerdown');
  assert.equal(b.requests.length, 2);
});

test('input between browser unlock and the focus check cannot issue commands', async t => {
  const b = setup(t);
  await b.lock();
  b.unlocked();
  b.fire('pointerdown');
  b.fire('pointerup');
  b.fire('pointerdown', { pointerType: 'touch' });
  b.fire('wheel', { deltaY: -75 });
  b.paint();
  assert.equal(b.requests.length, 1);
  assert.deepEqual(b.packets, [{ leave: true }, { unlock: true }]);
});

test('only a painted battlefield hides the system cursor and menus keep hover input', t => {
  const b = setup(t);
  b.frame(false, true);
  b.fire('pointermove');
  assert.deepEqual(b.packets, [{ pointer: ['move', 200, 150, false, 0] }]);
  assert.ok(!b.classes.has('playing'));
  b.frame(true, false);
  assert.ok(!b.classes.has('playing'));
  b.frame(true, true);
  assert.ok(b.classes.has('playing'));
  b.frame(false, false);
  assert.ok(!b.classes.has('playing'));
});
