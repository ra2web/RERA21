import { createLock } from './lock.mjs';

const modifierFlags = event => Number(event.shiftKey) | (event.ctrlKey << 1) | (event.altKey << 2);
const controlsKey = 'rera21.touch.v1';
// The client validates the schema and bindings. Bound the opaque payload
// before sending it to the worker, even if site storage was modified.
const bounded = value => typeof value === 'string' && value.length > 0 && value.length <= 4096;

export function readControls() {
  try {
    const json = localStorage.getItem(controlsKey);
    if (bounded(json)) return json;
  } catch {}
}

export function saveControls(json) {
  if (!bounded(json)) return;
  try { localStorage.setItem(controlsKey, json); } catch {}
}

// Pointer Lock supplies movement deltas, but button events still carry the
// stationary OS position. Never feed that position to the game under lock.
export function mousePacket(canvas, action, event, relative) {
  const rect = canvas.getBoundingClientRect();
  const moving = action === 'move';
  const x = relative ? (moving ? event.movementX : 0) : event.clientX - rect.left;
  const y = relative ? (moving ? event.movementY : 0) : event.clientY - rect.top;
  const flags = modifierFlags(event);
  // Make both end pixels reachable on a downscaled canvas. Deltas must
  // keep their sign and fractional magnitude even next to an edge.
  function scale(value, size, pixels) {
    if (!relative && size < pixels && value >= 0 && value < size) {
      if (value < 1) return 0;
      if (value >= size - 1) return pixels - 1;
    }
    return value * pixels / size;
  }
  return [action, scale(x, rect.width, canvas.width), scale(y, rect.height, canvas.height), relative, flags];
}

export function attachInput(canvas, send, { mouse = false, lock = createLock(canvas), toggleFull } = {}) {
  let battle = false, pendingEscape = null, fullRect, fullPress = null;
  function hitFull(x, y) {
    if (!fullRect || lock.locked || !toggleFull) return false;
    const [left, top, width, height] = fullRect;
    return x >= left && y >= top && x < left + width && y < top + height;
  }
  function fullButton(e, start, x, y) {
    if (start) {
      fullPress = e.isPrimary && e.button === 0 && hitFull(x, y) ? e.pointerId : null;
    } else if (fullPress === e.pointerId) {
      fullPress = null;
      if (hitFull(x, y)) toggleFull();
    }
  }
  let held = null, active = !document.hidden && document.hasFocus(), unlocking = false, usingTouch = false;
  const fingers = new Set();
  const stop = new AbortController();
  const options = { signal: stop.signal };
  const leave = () => {
    fullPress = null;
    held = null;
    canvas.classList.remove('playing');
    send({ leave: true });
  };
  const unlock = () => {
    if (!active || unlocking) return;
    pendingEscape = null;
    unlocking = true;
    lock.sync(false);
    send({ unlock: true });
  };
  lock.listen({
    onUnlock() {
      // A tab switch can report loss of lock before blur, even across
      // a queued paint. Do not turn that event alone into an Escape key.
      pendingEscape = { submitted: false };
      lock.sync(false);
    },
    onChange(locked) {
      if (locked) send({ capture: true });
      else leave();
    }
  });

  const pointer = (action, e) => {
    if (!active || pendingEscape || unlocking || e.sourceCapabilities?.firesTouchEvents) return;
    if (usingTouch && e.pointerType === 'mouse') {
      usingTouch = false;
      send({ mouse: true });
    }
    const packet = mousePacket(canvas, action, e, lock.locked);
    send({ pointer: packet });
    if (action === 'down' || action === 'up') fullButton(e, action === 'down', packet[1], packet[2]);
  };
  // Touch contacts carry their own identity and never activate Pointer Lock.
  // Suppress compatibility mouse events by cancelling the touch pointerdown.
  function contact(e, phase) {
    e.preventDefault();
    if (phase === 'start') {
      if (lock.locked || pendingEscape || unlocking || held !== null) return;
      if (!active && !document.hidden && document.hasFocus()) focus(true);
      if (!active) return;
      // Withdraw an outstanding mouse request before a late lock grant.
      lock.blur();
      canvas.focus({ preventScroll: true });
      canvas.setPointerCapture(e.pointerId);
      mouse = false;
      usingTouch = true;
      fingers.add(e.pointerId);
    } else if (!fingers.has(e.pointerId)) {
      return;
    }
    const rect = canvas.getBoundingClientRect();
    const x = (e.clientX - rect.left) * canvas.width / rect.width;
    const y = (e.clientY - rect.top) * canvas.height / rect.height;
    if (!(x >= 0 && x < canvas.width && y >= 0 && y < canvas.height)) phase = 'cancel';
    if (phase === 'cancel' || phase === 'end') fingers.delete(e.pointerId);
    send({ contact: [e.pointerId, phase, x, y] });
    if (phase === 'cancel') fullPress = null;
    if (phase === 'start' || phase === 'end') fullButton(e, phase === 'start', x, y);
  }
  canvas.addEventListener('pointerdown', e => {
    if (e.pointerType === 'touch') return contact(e, 'start');
    if (fingers.size || e.sourceCapabilities?.firesTouchEvents) return;
    if (pendingEscape || unlocking || held !== null || !e.isPrimary || ![0, 2].includes(e.button)) return;
    if (!active && !document.hidden && document.hasFocus()) focus(true);
    if (!active) return;
    e.preventDefault();
    canvas.focus({ preventScroll: true });
    mouse = e.pointerType === 'mouse';
    held = { id: e.pointerId, button: e.button };
    // Keep this on the input stack. A worker reply would lose activation.
    pointer(held.button === 2 ? 'rightdown' : 'down', e);
    if (!lock.locked) {
      canvas.setPointerCapture(e.pointerId);
      lock.gesture(e);
    }
  }, options);
  function endPress(e) {
    if (e.pointerType === 'touch') return contact(e, 'end');
    if (!e.isPrimary || held?.id !== e.pointerId) return;
    const prepare = mouse && !battle && !pendingEscape && !unlocking && fullPress === null && held.button === 0;
    pointer(held.button === 2 ? 'rightup' : 'up', e);
    held = null;
    if (prepare) lock.prime();
  }
  canvas.addEventListener('pointermove', e => {
    if (e.pointerType === 'touch') return contact(e, 'move');
    if (fingers.size) return;
    if (!e.isPrimary || (held && held.id !== e.pointerId)) return;
    // For a chorded mouse the first button release arrives as pointermove.
    // The game tracks only the button that started the current gesture.
    if (held && e.pointerType === 'mouse' && e.buttons && e.button === held.button
        && !(e.buttons & (held.button === 2 ? 2 : 1))) endPress(e);
    if (!lock.locked) pointer('move', e);
  }, options);
  // Safari and Chromium both deliver the relative stream as mousemove.
  canvas.addEventListener('mousemove', e => {
    if (lock.locked) pointer('move', e);
  }, options);
  canvas.addEventListener('pointerup', endPress, options);
  canvas.addEventListener('pointercancel', e => {
    if (e.pointerType === 'touch') return contact(e, 'cancel');
    if (held?.id === e.pointerId) leave();
  }, options);
  canvas.addEventListener('lostpointercapture', e => {
    if (fingers.has(e.pointerId)) contact(e, 'cancel');
  }, options);
  canvas.addEventListener('pointerleave', e => {
    if (!e.isPrimary || e.pointerType === 'touch' || fingers.size) return;
    if (!lock.locked && document.pointerLockElement !== canvas && held === null) leave();
  }, options);
  canvas.addEventListener('contextmenu', e => e.preventDefault(), options);
  canvas.addEventListener('wheel', e => {
    e.preventDefault();
    if (!active || pendingEscape || unlocking) return;
    send({ wheel: [-e.deltaY / (e.deltaMode === 1 ? 1 : 75), e.ctrlKey || e.metaKey] });
  }, { ...options, passive: false });

  function key(e) {
    if (!active || e.isComposing) return;
    if (pendingEscape && e.code !== 'Escape' && e.type === 'keydown') return;
    const down = e.type === 'keydown';
    if (down && e.metaKey) return;
    if (down && e.ctrlKey && e.code === 'KeyV') return; // Let the paste event supply the text.
    if (!e.metaKey) e.preventDefault();
    if (/^(Control|Shift|Alt)(Left|Right)$/.test(e.code)) {
      send({ modifiers: modifierFlags(e) });
    }
    if (e.repeat) return;
    if (toggleFull && (e.code === 'F11' || (e.code === 'Enter' && e.altKey))) {
      if (down) toggleFull();
      return;
    }
    if (e.code === 'Escape' && (lock.locked || unlocking || pendingEscape)) {
      if (down || pendingEscape) unlock();
      return;
    }
    const modifiers = (e.ctrlKey ? 'Ctrl+' : '') + (e.shiftKey ? 'Shift+' : '') + (e.altKey ? 'Alt+' : '');
    send({ key: [modifiers + e.code, down] });
    if (down && e.key.length === 1 && !e.ctrlKey && !e.altKey) send({ text: e.key });
  }
  canvas.addEventListener('blur', () => {
    if (!active) return;
    lock.blur();
    pendingEscape = null;
    fullPress = null;
    held = null;
    fingers.clear();
    canvas.classList.remove('playing');
    send({ reset: true });
  }, options);
  canvas.addEventListener('paste', e => {
    if (!active) return;
    e.preventDefault();
    const text = e.clipboardData?.getData('text/plain');
    if (text) send({ text });
  }, options);
  canvas.addEventListener('keydown', key, options);
  canvas.addEventListener('keyup', key, options);
  function focus(next) {
    if (active === next) return;
    active = next;
    if (!active) {
      lock.sync(false);
      pendingEscape = null;
      fullPress = null;
      battle = false;
      held = null;
      fingers.clear();
      unlocking = false;
      canvas.classList.remove('playing');
    }
    send({ focus: active });
  }
  window.addEventListener('blur', () => focus(false), options);
  window.addEventListener('focus', () => focus(!document.hidden), options);
  document.addEventListener('visibilitychange', () => focus(!document.hidden && document.hasFocus()), options);
  return {
    // The page has at most one frame in flight. Confirm an implicit Escape
    // only if a battlefield frame begun after release was presented in the
    // same focused session. Explicit Escape key events always win immediately.
    beforeFrame() {
      if (!pendingEscape) return;
      if (pendingEscape.submitted) {
        if (active && battle && document.hasFocus() && !document.hidden) unlock();
        else pendingEscape = null;
      } else {
        pendingEscape.submitted = true;
      }
    },
    sync({ eligible, painted, unlockHandled, fullscreenRect }) {
      fullRect = fullscreenRect;
      if (!fullRect) fullPress = null;
      // Cancelling a placement can leave the battlefield running. Wait for
      // the worker to consume Escape, never for a fixed number of frames.
      if (unlockHandled || !eligible) unlocking = false;
      if (!eligible) pendingEscape = null;
      const entering = active && eligible && !battle;
      battle = active && eligible;
      lock.sync(battle && !unlocking && !pendingEscape);
      if (entering && mouse && document.hasFocus() && document.activeElement === canvas) lock.enter();
      canvas.classList.toggle('playing', battle && painted);
    },
    dispose() {
      stop.abort();
      lock.dispose();
      pendingEscape = null;
      canvas.classList.remove('playing');
    }
  };
}
