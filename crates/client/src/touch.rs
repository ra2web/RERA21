//! Contact ownership and gesture recognition in logical canvas coordinates.
//! The host supplies monotonic milliseconds, hit testing and an action sink.
//! No gesture changes game state or reads the simulation clock.

mod camera;
#[cfg(test)]
mod tests;

use camera::Pair;

pub type Point = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Start,
    Move,
    End,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Field,
    Aim,
    Radar,
    /// Radar location with a possible command. A drag still pans.
    RadarAction,
    /// A control that scrolls in whole rows.
    Scroll,
    /// The production grid scrolls with one finger and resizes with two.
    Production,
    /// A menu with vertical scrolling and horizontal drag controls.
    Ui,
    /// Center and motion radius, in the same space as the contact.
    Stick(Point, i32),
    /// Grip that repositions the camera stick. It captures on contact.
    StickHandle,
    Button(u8),
    Modifier(u8),
    Ignore,
}

impl Zone {
    fn world(self) -> bool {
        matches!(self, Self::Field | Self::Aim)
    }

    fn scrollable(self) -> bool {
        matches!(self, Self::Scroll | Self::Production)
    }

    fn radar(self) -> bool {
        matches!(self, Self::Radar | Self::RadarAction)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Tap(Point, Option<u8>),
    Right(Point),
    DragStart(Point),
    Drag(Point),
    DragEnd(Point),
    /// Discard pending pointer capture without issuing a user command.
    Abort,
    Preview(Point),
    AimEnd(Point),
    Pan(Point, Point),
    Zoom(Point, f64),
    /// One step per pinch. Spreading enlarges the cards, pinching shrinks them.
    ResizeCards {
        enlarge: bool,
    },
    /// Production strip offset in logical pixels. Swiping up advances the strip.
    ScrollCards(i32),
    Scroll(f32),
    Radar(Point),
    /// Shortcut ID and whether the player held it for a long press.
    Button(u8, bool),
    /// Absolute contact position, unclipped, for each phase of a handle drag.
    StickDrag(Point, Phase),
}

// Logical pixels on the 960-high canvas, independent of the device scale.
const SLOP: u32 = 14;
const SCROLL_ROW: i32 = 56;
const HOLD_MS: u64 = 500;
const FORCE: u8 = 1;
/// This modifier also provides the secondary action on production cards.
pub const CANCEL: u8 = 2;

#[derive(Default)]
pub struct Touch {
    stick: Option<Stick>,
    key: Option<Key>,
    gesture: Gesture,
}

#[derive(Default)]
enum Gesture {
    #[default]
    Idle,
    Single(Single),
    Pair(Pair),
    /// Contact moving the stick. Other contacts stay inert until it ends.
    Handle(u64),
}

struct Stick {
    id: u64,
    center: Point,
    radius: f32,
    axis: (f32, f32),
}

impl Stick {
    fn update(&mut self, p: Point) {
        let x = (p.0 - self.center.0) as f32;
        let y = (p.1 - self.center.1) as f32;
        let distance = x.hypot(y);
        let deadzone = self.radius * 0.12;
        self.axis = if distance <= deadzone {
            (0., 0.)
        } else {
            let gain = ((distance - deadzone) / (self.radius - deadzone)).min(1.) / distance;
            (x * gain, y * gain)
        };
    }
}

struct Key {
    id: u64,
    hit: Zone,
    code: u8,
    since: u64,
    inside: bool,
    chord: bool,
}

impl Touch {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Ignore passive pointer motion until the current direct touch finishes.
    pub fn active(&self) -> bool {
        self.key.is_some() || self.stick.is_some() || !matches!(self.gesture, Gesture::Idle)
    }

    /// A keyboard command can replace a target while a finger is down.
    /// A two-finger camera gesture is independent of the target.
    pub fn cancel_field_press(&mut self) {
        match &mut self.gesture {
            Gesture::Single(s)
                if s.zone.world()
                    || s.zone == Zone::RadarAction && matches!(s.mode, Mode::Pending) =>
            {
                self.gesture = Gesture::Idle;
            }
            Gesture::Pair(p) => p.can_tap = false,
            _ => {}
        }
    }

    /// A change of sidebar content invalidates its hit targets, but a
    /// simultaneous field gesture or camera stick remains independent.
    pub fn cancel_sidebar(&mut self) {
        if matches!(&self.gesture, Gesture::Single(s) if s.zone.radar() || s.zone.scrollable())
            || matches!(&self.gesture, Gesture::Pair(p) if p.production())
        {
            self.gesture = Gesture::Idle;
        }
    }

    /// A new dock or rotation can move the stick under a different finger.
    /// Drop the old stick contact without interrupting independent gestures.
    pub fn retain_stick(&mut self, region: Option<(Point, i32)>) {
        if let Some(s) = &self.stick
            && region != Some((s.center, s.radius as i32))
        {
            self.stick = None;
        }
    }

    pub fn held(&self, button: u8) -> bool {
        self.key
            .as_ref()
            .is_some_and(|k| k.inside && k.code == button)
    }

    /// Radial dead zone removed and magnitude constrained to the unit circle.
    pub fn stick(&self) -> (f32, f32) {
        self.stick.as_ref().map_or((0., 0.), |s| s.axis)
    }

    /// Coalesce both fingers' updates before changing the camera. A platform
    /// may deliver the two halves of a parallel swipe as separate move events.
    pub fn tick(&mut self, now_ms: u64, mut emit: impl FnMut(Action)) {
        match &mut self.gesture {
            Gesture::Pair(pair) => pair.flush(&mut emit),
            Gesture::Single(single) => single.hold(now_ms, &mut emit),
            Gesture::Idle | Gesture::Handle(_) => {}
        }
    }

    pub fn handle(
        &mut self,
        id: u64,
        phase: Phase,
        pos: Point,
        zone: Zone,
        now_ms: u64,
        mut emit: impl FnMut(Action),
    ) {
        if phase == Phase::Start {
            if !self.owns(id) {
                self.start(id, pos, zone, now_ms, &mut emit);
            }
            return;
        }
        if phase == Phase::Cancel {
            self.cancel(id, pos, &mut emit);
            return;
        }
        if let Some(s) = &mut self.stick
            && s.id == id
        {
            if phase == Phase::End {
                self.stick = None;
            } else {
                s.update(pos);
            }
            return;
        }
        if let Some(key) = &mut self.key
            && key.id == id
        {
            key.inside = zone == key.hit;
            if phase == Phase::End {
                if key.inside && !key.chord {
                    emit(Action::Button(
                        key.code,
                        now_ms.saturating_sub(key.since) >= HOLD_MS,
                    ));
                }
                self.key = None;
            }
            return;
        }
        match &mut self.gesture {
            Gesture::Single(s) if s.id == id => {
                s.update(pos, zone, &mut emit);
                if phase == Phase::End {
                    s.end(zone, now_ms, &mut emit);
                    self.gesture = Gesture::Idle;
                }
            }
            Gesture::Pair(pair) => {
                if pair.handle(id, phase, pos, zone, now_ms, &mut emit) {
                    self.gesture = Gesture::Idle;
                }
            }
            Gesture::Handle(owner) if *owner == id => {
                if phase == Phase::End {
                    self.gesture = Gesture::Idle;
                }
                emit(Action::StickDrag(pos, phase));
            }
            _ => {}
        }
    }

    /// Hosts also cancel a single contact that slides off the canvas, so the
    /// others keep their roles. A system interruption cancels every contact
    /// in turn, in any order, or calls `reset`.
    fn cancel(&mut self, id: u64, pos: Point, emit: &mut impl FnMut(Action)) {
        if matches!(self.gesture, Gesture::Handle(owner) if owner == id) {
            self.gesture = Gesture::Idle;
            emit(Action::StickDrag(pos, Phase::Cancel));
            return;
        }
        if self.stick.as_ref().is_some_and(|s| s.id == id) {
            // The stick captures no pointer, so there is nothing to abort.
            self.stick = None;
            return;
        }
        if self.key.as_ref().is_some_and(|k| k.id == id) {
            self.key = None;
            // Withdraw the order this modifier latched. A pair only moves
            // the camera and no longer depends on the modifier.
            if matches!(self.gesture, Gesture::Single(_)) {
                self.gesture = Gesture::Idle;
            }
        } else {
            match &mut self.gesture {
                Gesture::Single(s) if s.id == id => self.gesture = Gesture::Idle,
                Gesture::Pair(pair) if pair.owns(id) => {
                    if pair.cancel(id) {
                        self.gesture = Gesture::Idle;
                    }
                }
                _ => return,
            }
        }
        emit(Action::Abort);
    }

    fn owns(&self, id: u64) -> bool {
        self.stick.as_ref().is_some_and(|s| s.id == id)
            || self.key.as_ref().is_some_and(|k| k.id == id)
            || match &self.gesture {
                Gesture::Single(s) => s.id == id,
                Gesture::Pair(p) => p.owns(id),
                Gesture::Handle(owner) => *owner == id,
                Gesture::Idle => false,
            }
    }

    fn start(&mut self, id: u64, pos: Point, zone: Zone, now: u64, emit: &mut impl FnMut(Action)) {
        match zone {
            Zone::StickHandle => {
                if matches!(self.gesture, Gesture::Handle(_)) {
                    return;
                }
                // Withdraw every other contact, so none of them can move the
                // camera or issue an order before this one lifts.
                self.stick = None;
                self.key = None;
                if !matches!(self.gesture, Gesture::Idle) {
                    emit(Action::Abort);
                }
                self.gesture = Gesture::Handle(id);
                emit(Action::StickDrag(pos, Phase::Start));
            }
            Zone::Stick(center, radius) => {
                if self.stick.is_none() && radius > 0 && !matches!(self.gesture, Gesture::Handle(_))
                {
                    let mut stick = Stick {
                        id,
                        center,
                        radius: radius as f32,
                        axis: (0., 0.),
                    };
                    stick.update(pos);
                    self.stick = Some(stick);
                }
            }
            Zone::Button(code) | Zone::Modifier(code) => {
                // A second finger can withdraw a pending placement. Release of
                // the original finger must not place it, even if Cancel lifts first.
                if zone == Zone::Modifier(CANCEL)
                    && self.key.is_none()
                    && matches!(&self.gesture, Gesture::Single(s)
                        if matches!(s.mode, Mode::Aim) ||
                           (s.zone.scrollable() && matches!(s.mode, Mode::Pending)))
                {
                    self.gesture = Gesture::Idle;
                    emit(Action::Abort);
                }
                if self.key.is_none() && matches!(self.gesture, Gesture::Idle) {
                    self.key = Some(Key {
                        id,
                        hit: zone,
                        code,
                        since: now,
                        inside: true,
                        chord: false,
                    });
                }
            }
            Zone::Ignore => {}
            _ => match &mut self.gesture {
                Gesture::Idle => {
                    // Latch a chord on contact, so releasing the modifier
                    // before the target finger cannot change the order.
                    let modifier = if let Some(key) = &mut self.key {
                        let accepts = zone.world() || (key.code == CANCEL && zone.scrollable());
                        if !matches!(key.hit, Zone::Modifier(_)) || !key.inside || !accepts {
                            return;
                        }
                        key.chord = true;
                        Some(key.code)
                    } else {
                        None
                    };
                    self.gesture = Gesture::Single(Single::new(id, pos, now, zone, modifier, emit));
                }
                Gesture::Single(s)
                    if s.zone == Zone::Production
                        && zone == Zone::Production
                        && s.modifier.is_none()
                        && !matches!(s.mode, Mode::Consumed) =>
                {
                    self.gesture = Gesture::Pair(Pair::new(s, id, pos, false));
                }
                Gesture::Single(s) if s.zone.world() && zone.world() => {
                    let pending = matches!(s.mode, Mode::Pending | Mode::Aim)
                        && s.start.0.abs_diff(s.pos.0).max(s.start.1.abs_diff(s.pos.1)) <= SLOP;
                    if matches!(s.mode, Mode::Drag | Mode::Aim) {
                        emit(Action::Abort);
                    }
                    self.gesture = Gesture::Pair(Pair::new(s, id, pos, pending));
                }
                Gesture::Pair(pair) if zone.world() => pair.can_tap = false,
                _ => {}
            },
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Pending,
    Drag,
    Scroll(i32),
    Radar,
    Aim,
    Consumed,
}

struct Single {
    id: u64,
    start: Point,
    pos: Point,
    since: u64,
    zone: Zone,
    mode: Mode,
    modifier: Option<u8>,
}

impl Single {
    fn new(
        id: u64,
        pos: Point,
        since: u64,
        zone: Zone,
        modifier: Option<u8>,
        emit: &mut impl FnMut(Action),
    ) -> Self {
        let mode = match zone {
            // An explicit modifier takes priority over an existing aim.
            Zone::Aim if modifier.is_none() => {
                emit(Action::Preview(pos));
                Mode::Aim
            }
            Zone::Radar => {
                emit(Action::Radar(pos));
                Mode::Radar
            }
            _ => Mode::Pending,
        };
        Self {
            id,
            start: pos,
            pos,
            since,
            zone,
            mode,
            modifier,
        }
    }

    fn hold(&mut self, now: u64, emit: &mut impl FnMut(Action)) {
        if !matches!(self.mode, Mode::Pending) || now.saturating_sub(self.since) < HOLD_MS {
            return;
        }
        match self.zone {
            Zone::RadarAction => {
                self.mode = Mode::Radar;
                emit(Action::Radar(self.pos));
            }
            Zone::Scroll | Zone::Production if self.modifier == Some(CANCEL) => {}
            Zone::Scroll | Zone::Production | Zone::Ui => {
                self.mode = Mode::Consumed;
                emit(Action::Right(self.start));
            }
            _ => {}
        }
    }

    fn update(&mut self, p: Point, hit: Zone, emit: &mut impl FnMut(Action)) {
        if self.pos == p {
            return;
        }
        self.pos = p;
        if matches!(self.mode, Mode::Pending) {
            let dx = self.start.0.abs_diff(p.0);
            let dy = self.start.1.abs_diff(p.1);
            if dx.max(dy) <= SLOP {
                return;
            }
            self.mode = match self.zone {
                Zone::RadarAction => Mode::Radar,
                Zone::Scroll | Zone::Production | Zone::Ui if dy >= dx => {
                    Mode::Scroll(self.start.1)
                }
                Zone::Field if self.modifier == Some(CANCEL) => Mode::Consumed,
                Zone::Ui | Zone::Field => {
                    emit(Action::DragStart(self.start));
                    Mode::Drag
                }
                _ => Mode::Consumed,
            };
        }
        match &mut self.mode {
            Mode::Drag => emit(Action::Drag(p)),
            Mode::Aim if hit.world() => emit(Action::Preview(p)),
            Mode::Radar if hit.radar() => emit(Action::Radar(p)),
            Mode::Scroll(last) if self.zone == Zone::Production => {
                let delta = last.saturating_sub(p.1);
                if delta != 0 {
                    *last = p.1;
                    emit(Action::ScrollCards(delta));
                }
            }
            Mode::Scroll(last) => {
                let lines = (p.1 - *last) / SCROLL_ROW;
                if lines != 0 {
                    *last += lines * SCROLL_ROW;
                    emit(Action::Scroll(lines as f32));
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, hit: Zone, now: u64, emit: &mut impl FnMut(Action)) {
        match self.mode {
            Mode::Pending if self.zone == hit => {
                if hit.scrollable() && self.modifier == Some(CANCEL) {
                    emit(Action::Right(self.start));
                    return;
                }
                self.hold(now, emit);
                if matches!(self.mode, Mode::Pending) {
                    let force =
                        self.zone == Zone::Field && now.saturating_sub(self.since) >= HOLD_MS;
                    emit(Action::Tap(
                        self.start,
                        self.modifier.or(force.then_some(FORCE)),
                    ));
                }
            }
            // A marquee keeps its capture over the HUD. Targeting or a menu that
            // opened under the finger would read the release as a click.
            Mode::Drag
                if self.zone == hit
                    || self.zone == Zone::Field && !matches!(hit, Zone::Aim | Zone::Ui) =>
            {
                emit(Action::DragEnd(self.pos));
            }
            // The game can withdraw targeting while the finger is down. The
            // release would then be an ordinary click on the battlefield.
            Mode::Aim if self.zone == hit => emit(Action::AimEnd(self.pos)),
            Mode::Drag | Mode::Aim => emit(Action::Abort),
            _ => {}
        }
    }
}
