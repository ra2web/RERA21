import assert from 'node:assert/strict';
import test from 'node:test';
import { createLock } from './lock.mjs';

const press = { type: 'mousedown' };
const flush = () => new Promise(resolve => setImmediate(resolve));

// mode: 'promise' (current browsers), 'legacy' (events only), 'throw', 'none'.
function setup(mode = 'promise') {
  const page = new EventTarget();
  const canvas = { ownerDocument: page };
  const requests = [];
  const log = [];
  const state = { exits: 0, listeners: 0, focused: true };

  page.pointerLockElement = null;
  page.hasFocus = () => state.focused;
  page.exitPointerLock = () => { state.exits += 1; };
  page.addEventListener = (...args) => {
    state.listeners += 1;
    EventTarget.prototype.addEventListener.apply(page, args);
  };
  page.removeEventListener = (...args) => {
    state.listeners -= 1;
    EventTarget.prototype.removeEventListener.apply(page, args);
  };

  if (mode !== 'none') {
    canvas.requestPointerLock = () => {
      if (mode === 'throw') {
        requests.push({});
        throw new Error('denied');
      }
      if (mode === 'legacy') {
        requests.push({});
        return undefined;
      }
      return new Promise((resolve, reject) => requests.push({ resolve, reject }));
    };
  }

  const lock = createLock(canvas, {
    onUnlock: () => log.push('unlock'),
    onChange: value => log.push(value)
  });
  const emit = type => page.dispatchEvent(new Event(type));

  return {
    page, canvas, requests, log, state, lock, emit,
    async grant() {
      page.pointerLockElement = canvas;
      emit('pointerlockchange');
      requests.at(-1).resolve?.();
      await flush();
    },
    // The browser clears the element for both Escape and exitPointerLock().
    unlocked() {
      page.pointerLockElement = null;
      emit('pointerlockchange');
    },
    async lockNow() {
      lock.sync(true);
      lock.gesture(press);
      await this.grant();
      assert.equal(lock.locked, true);
      log.length = 0;
    }
  };
}

test('is enabled by default and locks on an eligible press', async () => {
  const t = setup();
  t.lock.sync(true);
  assert.equal(t.requests.length, 0);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 1);
  assert.equal(t.lock.locked, false);
  await t.grant();
  assert.equal(t.lock.locked, true);
  assert.deepEqual(t.log, [true]);
});

test('ignores ineligible and non-mouse gestures', () => {
  const t = setup();
  t.lock.gesture(press);
  t.lock.sync(true);
  for (const event of [
    undefined,
    { type: 'keydown' },
    { type: 'mousemove' },
    { type: 'touchstart' },
    { type: 'pointerdown', pointerType: 'touch' },
    { type: 'pointerdown', pointerType: 'pen' }
  ]) t.lock.gesture(event);
  assert.equal(t.requests.length, 0);
  t.lock.gesture({ type: 'pointerdown', pointerType: 'mouse' });
  assert.equal(t.requests.length, 1);
});

test('collapses repeated gestures and change events', async () => {
  const t = setup();
  t.lock.sync(true);
  t.lock.gesture({ type: 'pointerdown', pointerType: 'mouse' });
  t.lock.gesture(press);
  await t.grant();
  t.emit('pointerlockchange');
  t.lock.sync(true);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 1);
  assert.deepEqual(t.log, [true]);
});

test('reports Escape exactly once and can lock again', async () => {
  const t = setup();
  await t.lockNow();
  t.unlocked();
  t.unlocked();
  assert.deepEqual(t.log, [false, 'unlock']);
  assert.equal(t.lock.locked, false);
  assert.equal(t.state.exits, 0);
  t.lock.gesture(press);
  await t.grant();
  assert.deepEqual(t.log, [false, 'unlock', true]);
});

for (const [name, exit] of [
  ['sync(false)', lock => lock.sync(false)],
  ['blur()', lock => lock.blur()]
]) {
  test(`${name} exits once without onUnlock`, async () => {
    const t = setup();
    await t.lockNow();
    exit(t.lock);
    exit(t.lock);
    assert.equal(t.state.exits, 1);
    // The browser still holds the cursor until it confirms the exit.
    assert.equal(t.lock.locked, true);
    t.unlocked();
    assert.equal(t.lock.locked, false);
    assert.deepEqual(t.log, [false]);
  });

  test(`${name} undoes a grant that arrives late`, async () => {
    const t = setup();
    t.lock.sync(true);
    t.lock.gesture(press);
    exit(t.lock);
    await t.grant();
    assert.equal(t.state.exits, 1);
    assert.equal(t.lock.locked, false);
    t.unlocked();
    assert.deepEqual(t.log, []);
  });
}

test('a new press revives a withdrawn pending request', async () => {
  const t = setup();
  t.lock.sync(true);
  t.lock.gesture(press);
  t.lock.blur();
  t.lock.gesture(press);
  assert.equal(t.requests.length, 1);
  await t.grant();
  assert.equal(t.state.exits, 0);
  assert.deepEqual(t.log, [true]);
});

test('eligibility returning alone does not revive a withdrawn request', async () => {
  const t = setup();
  t.lock.sync(true);
  t.lock.gesture(press);
  t.lock.sync(false);
  t.lock.sync(true);
  await t.grant();
  assert.equal(t.state.exits, 1);
  assert.deepEqual(t.log, []);
});

test('does not request again until an exit is confirmed', async () => {
  const t = setup();
  await t.lockNow();
  t.lock.sync(false);
  t.lock.sync(true);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 1);
  t.unlocked();
  t.lock.gesture(press);
  assert.equal(t.requests.length, 2);
  assert.deepEqual(t.log, [false]);
});

test('an exit requested before a queued unlock event counts as ours', async () => {
  const t = setup();
  await t.lockNow();
  t.page.pointerLockElement = null;
  t.lock.blur();
  assert.equal(t.state.exits, 0);
  t.emit('pointerlockchange');
  assert.deepEqual(t.log, [false]);
});

test('focus loss reported before blur() is not Escape', async () => {
  const t = setup();
  await t.lockNow();
  t.state.focused = false;
  t.unlocked();
  t.lock.blur();
  assert.deepEqual(t.log, [false]);
});

test('another element taking the lock is not Escape', async () => {
  const t = setup();
  await t.lockNow();
  t.page.pointerLockElement = {};
  t.emit('pointerlockchange');
  assert.deepEqual(t.log, [false]);
  assert.equal(t.state.exits, 0);
});

test('an asynchronous rejection is silent and allows a retry', async () => {
  const t = setup();
  t.lock.sync(true);
  t.lock.gesture(press);
  t.requests[0].reject(new Error('denied'));
  await flush();
  assert.deepEqual(t.log, []);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 2);
  // The first request's error event must not fail the second request.
  t.emit('pointerlockerror');
  await t.grant();
  assert.deepEqual(t.log, [true]);
});

test('a grant lost before its event does not block later presses', async () => {
  const t = setup();
  t.lock.sync(true);
  t.lock.gesture(press);
  t.requests[0].resolve();
  await flush();
  assert.deepEqual(t.log, []);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 2);
});

test('supports browsers that only fire events', async () => {
  const t = setup('legacy');
  t.lock.sync(true);
  t.lock.gesture(press);
  t.emit('pointerlockerror');
  assert.deepEqual(t.log, []);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 2);
  await t.grant();
  t.unlocked();
  assert.deepEqual(t.log, [true, false, 'unlock']);
});

test('a synchronous throw is silent and allows a retry', () => {
  const t = setup('throw');
  t.lock.sync(true);
  t.lock.gesture(press);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 2);
  assert.deepEqual(t.log, []);
});

test('is inert without Pointer Lock support', () => {
  const t = setup('none');
  t.lock.sync(true);
  t.lock.gesture(press);
  t.lock.blur();
  t.lock.dispose();
  assert.equal(t.lock.locked, false);
  assert.deepEqual(t.log, []);
  assert.equal(t.state.listeners, 0);
});

test('dispose while locked reports once, exits and detaches', async () => {
  const t = setup();
  await t.lockNow();
  t.lock.dispose();
  t.lock.dispose();
  assert.equal(t.state.exits, 1);
  assert.equal(t.lock.locked, false);
  assert.deepEqual(t.log, [false]);
  t.unlocked();
  assert.deepEqual(t.log, [false]);
  assert.equal(t.state.listeners, 0);
  t.lock.sync(true);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 1);
});

test('dispose while pending undoes a late grant before detaching', async () => {
  const t = setup();
  t.lock.sync(true);
  t.lock.gesture(press);
  t.lock.dispose();
  assert.equal(t.state.listeners, 2);
  await t.grant();
  assert.equal(t.state.exits, 1);
  t.unlocked();
  assert.equal(t.state.listeners, 0);
  assert.deepEqual(t.log, []);
});

test('dispose while pending detaches after a rejection', async () => {
  const t = setup();
  t.lock.sync(true);
  t.lock.gesture(press);
  t.lock.dispose();
  t.requests[0].reject(new Error('denied'));
  await flush();
  assert.equal(t.state.listeners, 0);
  assert.deepEqual(t.log, []);
});

test('callbacks may re-enter the controller', async () => {
  const page = new EventTarget();
  page.pointerLockElement = null;
  page.exitPointerLock = () => {};
  const canvas = { ownerDocument: page, requestPointerLock: () => undefined };
  const log = [];
  const lock = createLock(canvas, {
    onUnlock: () => log.push('unlock'),
    onChange(value) {
      log.push(value);
      if (!value) lock.dispose();
    }
  });
  lock.sync(true);
  lock.gesture(press);
  page.pointerLockElement = canvas;
  page.dispatchEvent(new Event('pointerlockchange'));
  page.pointerLockElement = null;
  page.dispatchEvent(new Event('pointerlockchange'));
  // Disposing from onChange suppresses the callback that would follow.
  assert.deepEqual(log, [true, false]);
});

test('a launch gesture releases its grant until gameplay starts', async () => {
  const t = setup();
  t.lock.prime();
  await t.grant();
  assert.equal(t.state.exits, 1);
  t.unlocked();
  assert.deepEqual(t.log, []);
  t.lock.sync(true);
  t.lock.enter();
  await t.grant();
  assert.deepEqual(t.log, [true]);
});

test('a denied launch request is not repeated while navigating menus', async () => {
  const t = setup();
  t.lock.prime();
  t.requests[0].reject(new Error('denied'));
  await flush();
  t.lock.prime();
  assert.equal(t.requests.length, 1);
  t.lock.sync(true);
  t.lock.gesture(press);
  assert.equal(t.requests.length, 2);
});
