// Pointer Lock ownership for one canvas. Rust decides eligibility and consumes
// relative motion; the page owns input, focus and the Escape key. While this
// controller is alive, nothing else should lock or unlock the same canvas.

// Touch and pen presses must never capture the cursor.
function isMousePress(event) {
  return event?.type === 'mousedown'
    || (event?.type === 'pointerdown' && event.pointerType === 'mouse');
}

export function createLock(canvas, { onUnlock, onChange } = {}) {
  const page = canvas.ownerDocument;
  // idle -> pending -> locked -> idle, or through leaving after our own exit.
  // The browser confirms every transition asynchronously.
  let phase = 'idle';
  // Only battlefield requests should retain a grant.
  let wanted = false;
  let attempted = false;
  // The outstanding request settles through a promise, not document events.
  let promised = false;
  let eligible = false;
  let disposed = false;
  let reported = false;

  function report(value) {
    if (reported === value) return;
    reported = value;
    onChange?.(value);
  }

  function detach() {
    page.removeEventListener('pointerlockchange', change);
    page.removeEventListener('pointerlockerror', error);
  }

  function leave() {
    phase = 'leaving';
    // The browser may already have unlocked with its event still queued.
    if (page.pointerLockElement === canvas) page.exitPointerLock();
  }

  // A pending request cannot be cancelled, so change() undoes a late grant.
  function release() {
    wanted = false;
    if (phase === 'locked') leave();
  }

  function fail() {
    if (phase !== 'pending') return;
    phase = 'idle';
    wanted = false;
    if (disposed) detach();
  }

  function change() {
    if (page.pointerLockElement === canvas) {
      if (phase === 'locked' || phase === 'leaving') return;
      if (!wanted) return leave();
      phase = 'locked';
      return report(true);
    }
    if (phase === 'pending') {
      // With a promise this is unrelated. Without one, a grant may have been
      // lost before its event arrived, so let the next gesture try again.
      if (!promised) fail();
      return;
    }
    // Focus loss and another element taking the lock are not Escape.
    const byUser = phase === 'locked'
      && !page.pointerLockElement
      && page.hasFocus?.() !== false;
    // Settle state first: callbacks may re-enter the controller.
    phase = 'idle';
    wanted = false;
    if (disposed) detach();
    report(false);
    if (byUser && !disposed) onUnlock?.();
  }

  function error() {
    if (!promised) fail();
  }

  page.addEventListener('pointerlockchange', change);
  page.addEventListener('pointerlockerror', error);

  function request(retain) {
    if (disposed || (page.pointerLockElement && page.pointerLockElement !== canvas)) return;
    if (typeof canvas.requestPointerLock !== 'function' || page.hasFocus?.() === false || page.hidden) return;
    if (phase === 'pending') {
      // Reuse the outstanding request, even if it had been withdrawn.
      if (retain) wanted = true;
      return;
    }
    if (phase !== 'idle') return;
    attempted = true;
    phase = 'pending';
    wanted = retain;
    promised = false;
    let result;
    try {
      result = canvas.requestPointerLock();
    } catch {
      return fail();
    }
    // Older browsers return undefined and only fire document events.
    if (typeof result?.then !== 'function') return;
    promised = true;
    result.then(() => {
      change();
      // Still pending means the lock was granted and lost already.
      fail();
    }, fail);
  }

  return {
    sync(value) {
      eligible = Boolean(value);
      if (!eligible) release();
    },
    listen(handlers) {
      ({ onChange, onUnlock } = handlers);
    },
    // Resource loading can outlast transient activation. During a launch
    // gesture obtain and voluntarily release a grant, never holding a menu.
    prime() {
      if (!eligible && !attempted) request(false);
    },
    enter() {
      if (eligible) request(true);
    },
    gesture(event) {
      if (eligible && isMousePress(event)) request(true);
    },
    blur() {
      release();
    },
    // Reports a final onChange(false) if locked, then stays silent. Listeners
    // remain only until the browser confirms an outstanding request or exit.
    dispose() {
      if (disposed) return;
      disposed = true;
      release();
      report(false);
      if (phase === 'idle') detach();
    },
    get locked() {
      return reported;
    }
  };
}
