//! Spatial candidate search for auto-aggro and retaliation. Bound vehicles
//! measure weapon reach from their physical positions after the grid query.
//! Builds one reusable [`SpatialIndex`] before the auto-target phase; falls back
//! to a full scan on overflow, an off-map observer or dirty index data.
//!
//! Both scan and spatial paths gate candidates with
//! [`Battle::auto_target_visible`] (cloak / disguise) so auto-acquire matches
//! combat visibility from [`super::detection`]. Limbo / OpenTopped passive
//! acquire uses [`Battle::nearest_hostile_from_cell`] with the same cloak gate.

/// Only distributed weapons keep a history. Membership survives until
/// the next scan rejects that contact, or every eligible target was served.
#[derive(Clone, Default, Debug)]
pub(super) struct FireCycle {
    served: Vec<(u32, bool)>,
}

impl FireCycle {
    fn record(&mut self, id: u32) {
        if let Err(index) = self.served.binary_search_by_key(&id, |row| row.0) {
            self.served.insert(index, (id, false));
        }
    }

    fn visited(&mut self, id: u32) -> bool {
        if let Ok(index) = self.served.binary_search_by_key(&id, |row| row.0) {
            self.served[index].1 = true;
            true
        } else {
            false
        }
    }

    fn finish_scan(&mut self, wrap: bool) {
        if wrap {
            self.served.clear();
        } else {
            self.served
                .retain_mut(|(_, present)| core::mem::take(present));
        }
    }
}

impl super::Battle {
    pub(super) fn finish_distributed_shot(&mut self, ui: usize, target: u32) {
        let building = self.units[ui].kind == super::KIND_BASE;
        let agent = &mut self.agents[ui];
        // An explicit Attack mission keeps its target. Passive shots
        // release only the weapon contact, leaving travel and reload intact.
        if matches!(agent.order, super::Order::Attack { .. }) && !building {
            return;
        }
        if let Some(cycle) = agent.distribution.as_mut() {
            cycle.record(target);
            if matches!(
                agent.order,
                super::Order::Guard { .. } | super::Order::Attack { .. }
            ) {
                agent.order = super::Order::Idle;
            }
            agent.scan.clear_opportunity();
        }
    }
}

mod approach;
mod area;
mod candidates;
mod defense;
pub(super) use defense::DefenseBlock;
mod estimate;
mod passive;
mod reach;
pub use candidates::SearchTraits;
pub(super) use candidates::Sighting;
pub use estimate::VhpScan;
pub(super) use passive::{GroundGuard, PassiveScan};
pub use reach::ElevationModel;

use alloc::vec::Vec;

use crate::spatial::{Point, SpatialIndex};

use super::{Battle, Unit, chebyshev, kind_stats};

/// Stable traversal across index buckets: air first, then expanding ground
/// rings. Each row pair is interleaved north/south, then west/east columns.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct CellKey {
    ground: bool,
    ring: i32,
    column: bool,
    offset: i32,
    far_edge: bool,
}

#[derive(Clone, Copy)]
struct Contact {
    cell: CellKey,
    below_deck: bool,
    entered: u32,
    index: usize,
}

#[derive(Clone, Copy)]
enum ContactFilter {
    Skirmish(u8),
    Side(u8),
    House,
    AttackFriendlies,
    Berserk,
    Repair,
}

impl ContactFilter {
    #[inline]
    fn accepts(self, battle: &Battle, attacker: usize, candidate: usize) -> bool {
        let unit = &battle.units[candidate];
        // Friendly formations often fill a whole bucket. Only an ordinary
        // skirmish weapon can rule out its own side without a house lookup.
        match self {
            Self::Skirmish(owner) if owner == unit.side => false,
            _ if unit.in_parasite_limbo() => false,
            Self::Repair => battle.repair_weapon(attacker, candidate).is_some(),
            _ if attacker == candidate || unit.hp <= 0 => false,
            Self::Skirmish(owner) => battle.hostile(owner, unit.side),
            Self::Side(side) => unit.side == side,
            Self::House => battle.hostile_contact(attacker, candidate),
            Self::AttackFriendlies => true,
            Self::Berserk => battle
                .abilities
                .rows
                .get(candidate)
                .is_some_and(|r| !r.berserk_friendly),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Scan {
    rings: i32,
    mends: bool,
    patrol_guard: bool,
}

enum ContactSource<'a> {
    Spatial,
    Defense(&'a mut defense::FriendlyBuckets),
    Roster,
    /// The team interpreter runs outside the shared spatial-index pass.
    Patrol(&'a mut Vec<u32>),
}

/// Reusable spatial targeting buffers owned by [`Battle`].
pub(super) struct TargetingState {
    grid: SpatialIndex,
    points: Vec<Point>,
    /// Roster positions outside the grid still participate at their real coordinates.
    outside: Vec<usize>,
    contacts: Vec<Contact>,
    /// Team orders run after movement, outside the normal automatic pass.
    /// The index is built only on the first actual acquisition in that phase.
    team_phase: bool,
    ready: bool,
    /// Maximum reservation change since the current point table was built.
    walk_margin: u16,
    /// Largest offset from a building's indexed anchor to its far side.
    structure_span: u16,
}

impl TargetingState {
    pub(super) fn try_new(width: i32, height: i32) -> Option<Self> {
        let w = u16::try_from(width).ok()?;
        let h = u16::try_from(height).ok()?;
        let grid = SpatialIndex::new(w, h).ok()?;
        Some(Self {
            grid,
            points: Vec::new(),
            outside: Vec::new(),
            contacts: Vec::new(),
            ready: false,
            team_phase: false,
            walk_margin: 0,
            structure_span: 0,
        })
    }

    pub(super) fn invalidate(&mut self) {
        self.ready = false;
    }
}

impl Battle {
    // Airborne passengers remain in the cell list. Check the same list
    // for explicit orders, including queued orders, and weapon release.
    pub(super) fn contact_layer_allowed(&self, attacker: usize, target: usize) -> bool {
        self.agents[target].motion.descent != Some(super::motion::Descent::Cell)
            || self.searches_ground_contacts(attacker)
    }

    // An AG-disabled projectile can still hit a surface object when the
    // land or naval targeting rules permit it.
    pub(super) fn searches_ground_contacts(&self, attacker: usize) -> bool {
        let agent = &self.agents[attacker];
        agent.spec.as_ref().is_none_or(|spec| {
            let mask = spec.targets | spec.secondary.as_ref().map_or(0, |w| w.targets);
            mask & super::TARGETS_AIR == 0
                || mask & super::TARGETS_GROUND != 0
                || (mask & super::TARGETS_SURFACE_OBJECT != 0
                    && (agent.naval.land != 1 || agent.naval.sea != 6))
        })
    }

    /// Share the broad phase across computer houses in the economy pass.
    /// Orders and teams still observe live diplomacy, weapons, wounds and
    /// other decisions in seat order. Never carry points into movement.
    pub fn with_team_searches(&mut self, orders: impl FnOnce(&mut Self)) {
        if let Some(state) = &mut self.targeting {
            state.ready = false;
            state.team_phase = true;
        }
        orders(self);
        if let Some(state) = &mut self.targeting {
            state.team_phase = false;
            state.ready = false;
        }
    }

    pub(super) fn prepare_team_search(&mut self) {
        if self
            .targeting
            .as_ref()
            .is_some_and(|s| s.team_phase && !s.ready)
        {
            self.prepare_targeting_index();
        }
    }

    /// Rebuild living-unit points once before enemy aggro / player retaliation.
    /// Cloak / disguise gates use [`Battle::auto_target_visible`] from `detection`.
    pub(super) fn prepare_targeting_index(&mut self) {
        let Some(mut state) = self.targeting.take() else {
            return;
        };
        state.ready = false;
        state.walk_margin = 0;
        state.outside.clear();
        state.structure_span = self
            .structures
            .iter()
            .map(|f| f.w.max(f.h).clamp(0, i32::from(u16::MAX)) as u16)
            .max()
            .unwrap_or(0);
        let cells = self.units.iter().enumerate().map(|(i, u)| {
            if u.hp <= 0 || u.in_parasite_limbo() {
                return None;
            }
            // Team orders used to enumerate the entire air roster. It has
            // no ground ring limit, even for an unlimited-range secondary.
            // A moving reservation may also be far from its physical cell.
            let exceptional = state.team_phase && {
                let a = &self.agents[i];
                a.mobility == super::MOBILITY_FLY
                    || a.motion.descent.is_some()
                    || a.naval.rocket_key != 0
                    || (a.move_cooldown != 0 && {
                        let (x, y) = self.guard_cell(i);
                        chebyshev(u.x, u.y, x, y) > 1
                    })
            };
            if exceptional || !self.in_bounds(u.x, u.y) {
                state.outside.push(i);
                return None;
            }
            Some((u.x as u16, u.y as u16))
        });
        state.ready = state
            .grid
            .rebuild_projected(&mut state.points, cells)
            .is_ok();
        self.targeting = Some(state);
    }

    pub(super) fn invalidate_targeting_index(&mut self) {
        if let Some(state) = self.targeting.as_mut() {
            state.invalidate();
        }
    }

    /// A walker reserves at most one adjacent cell in its turn. Keep the
    /// existing buckets conservative for subsequent searches instead of
    /// rebuilding or rescanning the entire roster after each reservation.
    pub(super) fn note_walker_reservation(&mut self, ui: usize, before: Unit) {
        let after = self.units[ui];
        if (before.x, before.y) == (after.x, after.y) {
            return;
        }
        if let Some(state) = self.targeting.as_mut() {
            if before.id == after.id && chebyshev(before.x, before.y, after.x, after.y) == 1 {
                state.walk_margin = 1;
            } else {
                state.invalidate();
            }
        }
    }

    /// `CanPassiveAquire=no`: refuse picking a new auto-acquire target.
    /// Berserk overrides the passive gate (baseline AttackTrait).
    fn refuses_passive_acquire(&self, attacker: usize) -> bool {
        let unit = &self.units[attacker];
        unit.in_parasite_limbo() || (self.agents[attacker].no_passive && !self.is_berserk(unit.id))
    }

    /// Bind the observer's relationship rules once for this query. A
    /// campaign display side can represent several hostile houses.
    fn contact_filter(&self, attacker: usize, side: u8, mends: bool) -> ContactFilter {
        let origin = self.units[attacker];
        if mends {
            ContactFilter::Repair
        } else if self.is_berserk(origin.id) {
            ContactFilter::Berserk
        } else if self
            .abilities
            .rows
            .get(attacker)
            .is_some_and(|r| r.attack_friendlies)
        {
            ContactFilter::AttackFriendlies
        } else if self.campaign || origin.side == super::SIDE_NEUTRAL {
            ContactFilter::House
        } else if self.skirmish_configured() {
            ContactFilter::Skirmish(origin.side)
        } else {
            ContactFilter::Side(side)
        }
    }

    /// The engine reserves the next cell while the body is still crossing.
    /// Use the body's location for the walk and keep the index conservative.
    fn guard_cell(&self, i: usize) -> (i32, i32) {
        let u = self.units[i];
        if u.kind == super::KIND_BASE {
            let [x, y, _] = self.object_center_256(i);
            return ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
        }
        // A vehicle in a bunker stands in the middle of the foundation, away
        // from the cell through which it enters and leaves.
        if self.agents[i].move_cooldown == 0 && !self.agents[i].motion.berthed {
            return (u.x, u.y);
        }
        let ([x, y, _], _) = self.surface_position_at(i);
        ((x + 128).div_euclid(256), (y + 128).div_euclid(256))
    }

    /// A cell offers one contact. The vehicle in a bunker takes the place of
    /// the structure in its own cell, but not in the rest of the foundation.
    fn uncovered_foundation_cell(
        &self,
        structure: usize,
        area: super::structures::StructureFootprint,
        near: (i32, i32),
        (ax, ay): (i32, i32),
    ) -> (i32, i32) {
        let u = self.units[structure];
        match self.berth_peer(structure).map(|i| self.guard_cell(i)) {
            Some(taken) if taken == near => (u.y..u.y + area.h)
                .flat_map(|y| (u.x..u.x + area.w).map(move |x| (x, y)))
                .filter(|&cell| cell != taken)
                .min_by_key(|&(x, y)| chebyshev(ax, ay, x, y))
                .unwrap_or(near),
            _ => near,
        }
    }

    fn area_contact_position(&self, attacker: usize, i: usize) -> Option<[i32; 3]> {
        if self.agents[i].move_cooldown == 0 || !self.is_ground_drive(i) {
            return None;
        }
        self.earlier_contact_position(attacker, i)
    }

    fn scan_guard_contacts(
        &self,
        attacker: usize,
        side: u8,
        contacts: &mut Vec<Contact>,
        source: ContactSource<'_>,
        area: Option<area::Search>,
    ) -> Option<Option<u32>> {
        contacts.clear();
        let scan = self.collect_guard_contacts(attacker, side, contacts, source, area)?;
        Some(self.choose_guard_contact(attacker, contacts, scan, area, None))
    }

    /// Append one observation to the caller's arena. No order or estimate
    /// is consulted until the caller consumes this slice in roster order.
    fn collect_guard_contacts(
        &self,
        attacker: usize,
        side: u8,
        contacts: &mut Vec<Contact>,
        source: ContactSource<'_>,
        area: Option<area::Search>,
    ) -> Option<Scan> {
        // A scripted team scan is an explicit acquisition. Its representative
        // must be present, but need not be allowed to seek contacts on its own.
        let patrol = matches!(source, ContactSource::Patrol(_));
        let unavailable = if patrol {
            self.units[attacker].in_parasite_limbo()
        } else {
            self.refuses_passive_acquire(attacker)
        };
        if unavailable {
            return Some(Scan::default());
        }
        let start = contacts.len();
        let mends = self.mends(attacker);
        let origin = self.units[attacker];
        // Building-owned garrison guns scan rings from the foundation
        // anchor. The physical reach check still uses the building centre.
        let (ax, ay) = if let Some(search) = area {
            search.post
        } else if self.agents[attacker]
            .quarters
            .as_deref()
            .is_some_and(|q| q.building_reports && q.firing_count != 0)
        {
            (origin.x, origin.y)
        } else {
            self.guard_cell(attacker)
        };
        let mut air_origin = None;
        let radius = match area {
            Some(search) => Some(search.rings()),
            None => self.attack_range_query_radius(attacker),
        };
        let guard = self.agents[attacker].guard_range_256;
        // An explicit guard radius lets a patrol designate a contact for
        // the team even when its leader still needs to close to fire.
        let patrol_guard = patrol && guard > 0 && !mends;
        let rings = if let Some(search) = area {
            i32::from(search.rings())
        } else if guard == 0 {
            i32::from(radius.unwrap_or(u16::MAX)) + 1
        } else {
            guard / 256
        };
        let is_ground = |i: usize| {
            self.agents[i].motion.descent == Some(super::motion::Descent::Cell)
                || !self.air_target(i)
        };
        let filter = self.contact_filter(attacker, side, mends);
        let search_ground = self.searches_ground_contacts(attacker);
        let mut collect = |i: usize| {
            if !filter.accepts(self, attacker, i) {
                return;
            }
            let u = self.units[i];
            // Acquisition order follows cell or aircraft membership, whereas
            // weapon selection below always tests the live height.
            let ground = is_ground(i);
            if ground && !search_ground {
                return;
            }
            // A foundation is present in every occupied cell. Its near
            // edge can enter the search before the anchor cell does.
            let (x, y) = if ground
                && u.kind == super::KIND_BASE
                && let Some(fp) = self.footprint(u.id)
            {
                let near = (
                    ax.clamp(u.x, u.x + fp.w.max(1) - 1),
                    ay.clamp(u.y, u.y + fp.h.max(1) - 1),
                );
                self.uncovered_foundation_cell(i, fp, near, (ax, ay))
            } else if area.is_some()
                && let Some([x, y, _]) = self.area_contact_position(attacker, i)
            {
                ((x + 128).div_euclid(256), (y + 128).div_euclid(256))
            } else {
                self.guard_cell(i)
            };
            let (dx, dy) = (x - ax, y - ay);
            let ring = dx.abs().max(dy.abs());
            // Ground search walks whole cell rings below the configured
            // limit. The airborne pass has no cell-ring cutoff.
            if ground && ring >= rings {
                return;
            }
            let column = dy.abs() != ring;
            contacts.push(Contact {
                cell: CellKey {
                    ground,
                    ring: if ground { ring } else { 0 },
                    column: ground && column,
                    offset: if !ground {
                        let origin = *air_origin.get_or_insert_with(|| self.air_sector((ax, ay)));
                        super::air_traffic::sector_order(origin, self.air_sector((x, y)))
                    } else if column {
                        dy
                    } else {
                        dx
                    },
                    far_edge: ground && if column { dx > 0 } else { dy > 0 },
                },
                below_deck: self.agents[i].motion.flags & super::FLAG_ON_BRIDGE == 0,
                entered: if ground {
                    self.abilities.rows[i].entered_cell_at
                } else {
                    self.agents[i].air_membership.entered
                },
                index: i,
            });
        };
        if let ContactSource::Patrol(cell) = source {
            // Occupancy includes foundations, sub-cells and air traffic. Allow
            // for the reserved cell of a vehicle crossing a cell boundary.
            let r = if patrol_guard {
                rings
            } else {
                i32::from(radius?)
            } + 1;
            for y in ay.saturating_sub(r).max(0)..=ay.saturating_add(r).min(self.height - 1) {
                for x in ax.saturating_sub(r).max(0)..=ax.saturating_add(r).min(self.width - 1) {
                    self.collect_layers_at_cell(x, y, cell);
                    if let Some(deck) = self
                        .cell_index(x, y)
                        .and_then(|c| self.deck_traffic.get(&c))
                    {
                        cell.push(deck.id);
                        cell.push(deck.covered);
                        cell.extend_from_slice(deck.slots.slots());
                    }
                    for &id in cell.iter() {
                        if id != 0
                            && let Some(i) = self.index_of(id)
                        {
                            collect(i);
                        }
                    }
                }
            }
        } else if matches!(source, ContactSource::Spatial | ContactSource::Defense(_)) {
            let state = self.targeting.as_ref().filter(|s| s.ready)?;
            // Area sentries can consult an earlier vehicle pose. Team buckets
            // cover current poses only, so let the roster handle that query.
            if state.team_phase && area.is_some() {
                return None;
            }
            if origin.x < 0 || origin.y < 0 || origin.x >= self.width || origin.y >= self.height {
                return None;
            }
            // Occupancy indexes the anchor, while any weapon may reach
            // a foundation through its near edge or a moving body's old cell.
            // An explicit guard can search beyond the nominal weapon radius.
            // Downhill reach is evaluated only after candidate enumeration.
            let outer_ring = u16::try_from((rings - 1).max(0)).ok()?;
            let bound = radius?
                .max(outer_ring)
                .saturating_add(state.walk_margin)
                .saturating_add(1)
                .saturating_add(state.structure_span);
            if !self.in_bounds(ax, ay) {
                return None;
            }
            // An en-route sentry searches ground rings around its post.
            // Aircraft have no ring cutoff and their distance is measured
            // from the sentry itself. Partition by layer even if buckets
            // overlap, so each contact participates in scoring exactly once.
            let split = area.is_some() && (ax, ay) != (origin.x, origin.y);
            let validate = |p: &Point| {
                let (i, x, y) = (p.id as usize, i32::from(p.x), i32::from(p.y));
                let u = self.units.get(i)?;
                if (u.x != x || u.y != y)
                    && (!self.agents[i].walk_visited
                        || state.walk_margin == 0
                        || chebyshev(u.x, u.y, x, y) > 1)
                {
                    return None;
                }
                Some(i)
            };
            if split {
                for (x, y, ground) in [(ax, ay, true), (origin.x, origin.y, false)] {
                    for p in state.grid.candidates(x as u16, y as u16, bound) {
                        let i = validate(p)?;
                        if is_ground(i) == ground {
                            collect(i);
                        }
                    }
                }
            } else if let ContactSource::Defense(cache) = source
                && let ContactFilter::Skirmish(owner) = filter
                && !state.team_phase
                && let Some(buckets) = state.grid.local_buckets(ax as u16, ay as u16, bound)
            {
                // A whole friendly bucket cannot offer a target to this
                // observer. A mixed bucket is never cached, even when no
                // hostiles in it were in reach of a previous observer.
                for (slot, points) in buckets {
                    let key = Some((slot, owner));
                    let entry = slot % cache.len();
                    if points.is_empty() || cache[entry] == key {
                        continue;
                    }
                    let mut own = true;
                    for p in points {
                        let i = validate(p)?;
                        if self.units[i].side != owner {
                            own = false;
                            collect(i);
                        }
                    }
                    if own {
                        cache[entry] = key;
                    }
                }
            } else {
                for p in state.grid.candidates(ax as u16, ay as u16, bound) {
                    let i = validate(p)?;
                    // Only team searches put every possible air contact and
                    // long reservation in the separate list below. Reject
                    // excess ground points in the boundary buckets after
                    // validation so a stale point still requests a rescan.
                    if !state.team_phase
                        || (p.x.abs_diff(ax as u16) <= bound && p.y.abs_diff(ay as u16) <= bound)
                    {
                        collect(i);
                    }
                }
            }
            // Each live unit belongs to exactly one source at rebuild. The
            // common contact sort below decides ties across the two sources.
            for &i in &state.outside {
                collect(i);
            }
        } else {
            for i in 0..self.units.len() {
                collect(i);
            }
        }
        // Ground stacks are newest first. Each airborne sector is oldest first.
        contacts[start..].sort_unstable_by_key(|c| {
            let order = if c.cell.ground {
                (!c.entered, !c.index)
            } else {
                (c.entered, c.index)
            };
            (c.cell, c.cell.ground && c.below_deck, order)
        });
        Some(Scan {
            rings,
            mends,
            patrol_guard,
        })
    }

    fn resolve_guard_scan(
        &mut self,
        attacker: usize,
        contacts: &[Contact],
        scan: Scan,
        area: Option<area::Search>,
    ) -> Option<u32> {
        let mut cycle = self.agents[attacker].distribution.take();
        let result =
            self.choose_guard_contact(attacker, contacts, scan, area, cycle.as_deref_mut());
        self.agents[attacker].distribution = cycle;
        result
    }

    fn choose_guard_contact(
        &self,
        attacker: usize,
        contacts: &[Contact],
        Scan {
            rings,
            mends,
            patrol_guard,
        }: Scan,
        area: Option<area::Search>,
        mut cycle: Option<&mut FireCycle>,
    ) -> Option<u32> {
        // Unavailable actors (including carried parasites) have no world
        // position. An empty scan also retires every previous contact.
        if contacts.is_empty() {
            if let Some(cycle) = cycle {
                cycle.finish_scan(true);
            }
            return None;
        }
        let mut repeat = None;
        let guard = self.agents[attacker].guard_range_256;
        let origin = self.units[attacker];
        let center = self.object_center_256(attacker);
        let mut best = None;
        let mut previous = None;
        let mut boundary = rings / 4;
        for contact in contacts.iter() {
            let cell = contact.cell;
            if cell.ring > boundary {
                if best.is_some() || repeat.is_some() {
                    break;
                }
                boundary = if cell.ring <= rings / 2 {
                    rings / 2
                } else {
                    i32::MAX
                };
            }
            // Each ground cell offers its most recent non-allied occupant.
            // Airborne objects are searched individually even when stacked.
            if cell.ground && previous.replace(cell) == Some(cell) {
                continue;
            }
            let i = contact.index;
            let u = self.units[i];
            let island = area.and_then(|search| search.island);
            if cell.ground && island.is_some() && self.selected_island(i) != island {
                continue;
            }
            let d = chebyshev(origin.x, origin.y, u.x, u.y);
            if (!mends
                && (!self.acquisition_candidate(attacker, i)
                    || !self.can_engage_target(attacker, i)
                    || !self.worth_firing_at(attacker, i)))
                || !self.auto_target_visible(attacker, i)
            {
                continue;
            }
            let distance = if let Some(search) = area {
                let position = self
                    .area_contact_position(attacker, i)
                    .unwrap_or_else(|| self.object_center_256(i));
                let distance = Self::threat_separation(center, position);
                if distance > i128::from(search.radius)
                    || search
                        .explored
                        .is_some_and(|seen| !seen(origin.side, u.x, u.y))
                {
                    continue;
                }
                distance
            } else {
                let reached = if mends {
                    self.mends_from_here(attacker, i)
                } else {
                    patrol_guard
                        || self.in_attack_range(attacker, i, d)
                        || self.can_leave_underpass(attacker, i)
                };
                if !reached {
                    continue;
                }
                let distance = self.threat_distance(center, i);
                if guard > 0
                    && if cell.ground {
                        distance > i128::from(guard)
                    } else {
                        !self
                            .vehicle_reach(attacker, i)
                            .within_horizontal(guard as u64)
                    }
                {
                    continue;
                }
                distance
            };
            let score = self.threat_score(attacker, i, distance / 256);
            let Some(score) = self.scan_score(attacker, i, score) else {
                continue;
            };
            let choice = if cycle
                .as_mut()
                .is_some_and(|c| c.visited(self.attack_subject(attacker, u.id)))
            {
                &mut repeat
            } else {
                &mut best
            };
            if choice.is_none_or(|(s, _)| score > s) {
                *choice = Some((score, u.id));
            }
        }
        if let Some(cycle) = cycle {
            cycle.finish_scan(best.is_none());
        }
        best.or(repeat)
            .map(|(_, id)| self.attack_subject(attacker, id))
    }

    fn script_leader(
        &self,
        side: u8,
        members: impl Iterator<Item = u32>,
        ratings: &[i32],
    ) -> Option<usize> {
        let mut leader = None;
        let mut best = -1;
        for id in members {
            let Some(i) = self.index_of(id) else { continue };
            let u = self.units[i];
            if u.hp <= 0 || u.side != side || u.in_parasite_limbo() {
                continue;
            }
            let rating = self.agents[i]
                .catalog_index
                .and_then(|k| ratings.get(usize::from(k)))
                .copied()
                .unwrap_or(5);
            if rating > best {
                leader = Some(i);
                best = rating;
            }
        }
        leader
    }

    /// Preserve roster order for equal leadership ratings.
    pub fn script_commander(
        &self,
        side: u8,
        members: &[u32],
        ratings: &[i32],
    ) -> Option<&super::Unit> {
        let i = self.script_leader(side, members.iter().copied(), ratings)?;
        Some(&self.units[i])
    }

    /// Select the ground searcher's cached movement plane once per search.
    /// Aircraft search freely. A ground contact uses the cell at its center.
    pub(super) fn search_region(&mut self, i: usize) -> Option<u16> {
        let u = self.units[i];
        if self.agents[i].motion.jet != 0 || self.agents[i].mobility == super::MOBILITY_FLY {
            return None;
        }
        self.island_id(u.x, u.y, self.unit_on_bridge(u.id), u.id)
    }

    pub(super) fn in_search_region(&self, i: usize, region: Option<u16>) -> bool {
        region.is_none()
            || (self.agents[i].mobility == super::MOBILITY_FLY
                && self.agents[i].motion.jet == 0
                && self.agents[i].motion.descent.is_none())
            || self.selected_island(i) == region
    }

    /// A team searches the whole map only when acquiring a quarry. The
    /// representative scores contacts with the same rules as a hunting unit.
    pub fn script_quarry_target(
        &mut self,
        side: u8,
        members: &[u32],
        ratings: &[i32],
        accepts: impl Fn(&Self, &Unit, Option<u16>) -> bool,
    ) -> Option<u32> {
        if !self.campaign || self.winner.is_some() || !self.script_team_ready(members) {
            return None;
        }
        let leader = self.script_leader(side, members.iter().copied(), ratings)?;
        let region = self.search_region(leader);
        let origin = self.object_center_256(leader);
        let mut best = None;
        for (ti, u) in self.units.iter().enumerate() {
            if !u.has_combat_position()
                // Jumpjets leave the ground roster on ascent without
                // joining the aircraft roster. A fresh team search skips
                // them, but existing orders and local AA keep tracking.
                || (self.agents[ti].motion.jet != 0 && self.air_target(ti))
                || !accepts(self, u, self.agents[ti].catalog_index)
                || !self.hostile_contact(leader, ti)
                || !self.in_search_region(ti, region)
                || !self.acquisition_candidate(leader, ti)
                || !self.auto_target_visible(leader, ti)
            {
                continue;
            }
            let score = self.threat_score(leader, ti, self.threat_distance(origin, ti));
            // The live roster is in stable id order. A mixed force can reach
            // a target even if its representative lacks the right weapon.
            if best.is_none_or(|(s, _)| score > s) && self.script_can_attack(side, members, u.id) {
                best = Some((score, u.id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// A patrol scans from the most recent eligible arrival on rating ties.
    /// The attachment order is independent of the command batch's ID order.
    pub fn script_patrol_target(
        &mut self,
        side: u8,
        members: &[u32],
        ratings: &[i32],
        cell: &mut Vec<u32>,
    ) -> Option<u32> {
        if !self.campaign || self.winner.is_some() {
            return None;
        }
        let leader = self.script_leader(side, members.iter().rev().copied(), ratings)?;
        self.ensure_occupancy();
        let mut contacts = self
            .targeting
            .as_mut()
            .map(|s| core::mem::take(&mut s.contacts))
            .unwrap_or_default();
        let target = self
            .scan_guard_contacts(
                leader,
                side,
                &mut contacts,
                ContactSource::Patrol(cell),
                None,
            )
            .flatten();
        if let Some(state) = self.targeting.as_mut() {
            state.contacts = contacts;
        }
        target
    }

    #[cfg(test)]
    fn nearest_living_in_weapon_range_scan(&self, attacker: usize, side: u8) -> Option<u32> {
        self.scan_guard_contacts(attacker, side, &mut Vec::new(), ContactSource::Roster, None)
            .flatten()
    }

    #[cfg(test)]
    fn try_nearest_living_in_weapon_range_spatial(
        &self,
        attacker: usize,
        side: u8,
    ) -> Option<Option<u32>> {
        self.scan_guard_contacts(
            attacker,
            side,
            &mut Vec::new(),
            ContactSource::Spatial,
            None,
        )
    }

    /// Keep the best eligible contact, including its chosen weapon. Indexed
    /// and linear searches break distance ties by stable unit id.
    pub(super) fn nearest_hostile_from_cell<T>(
        &self,
        observer: usize,
        radius: i32,
        select: impl Fn(usize) -> Option<T>,
    ) -> Option<(usize, T)> {
        let origin = self.units[observer];
        let mut best = None;
        let mut key = (u32::MAX, u32::MAX);
        let mut visit = |ui: usize| {
            let u = self.units[ui];
            // Carried parasites have no map position to measure.
            if ui == observer || !u.has_combat_position() {
                return;
            }
            // Every rider repeats this walk over the same index. Rank first,
            // so a contact that cannot win skips the ownership and detection
            // lookups. They only read, and `select` sees the same contacts.
            let distance = origin.x.abs_diff(u.x).max(origin.y.abs_diff(u.y));
            let score = (distance, u.id);
            if score < key
                && self.hostile_contact(observer, ui)
                && self.acquisition_candidate(observer, ui)
                && self.auto_target_visible(observer, ui)
                && let Some(payload) = select(ui)
            {
                best = Some((ui, payload));
                key = score;
            }
        };
        if let Some(state) = self.targeting.as_ref().filter(|s| s.ready)
            && self.in_bounds(origin.x, origin.y)
            && let Ok(r) = u16::try_from(radius)
        {
            let r = r
                .saturating_add(1)
                .saturating_add(state.structure_span.max(1))
                .saturating_add(state.walk_margin);
            for p in state.grid.candidates(origin.x as u16, origin.y as u16, r) {
                visit(p.id as usize);
            }
            for &i in &state.outside {
                visit(i);
            }
        } else {
            for i in 0..self.units.len() {
                visit(i);
            }
        }
        best
    }

    /// Guard considers nearby foundations in the ordinary spatial index.
    /// Hunt can acquire beyond scanner range and visits registered structures
    /// only. Both paths rank from the walker's actual position, not its next
    /// reserved cell, and use the stable building id to break ties.
    fn engineer_contact(&self, ui: usize, hunt: bool) -> Option<usize> {
        let mut best = None;
        let mut consider = |ti: usize, limit: Option<i32>| {
            if !self.engineer_can_claim(ui, ti) || !self.auto_target_visible(ui, ti) {
                return;
            }
            let reach = self.vehicle_reach(ui, ti);
            if limit.is_some_and(|range| !reach.allows(range, 0, false)) {
                return;
            }
            let candidate = (reach.planar_squared(), self.units[ti].id, ti);
            if best.is_none_or(|current| candidate < current) {
                best = Some(candidate);
            }
        };
        if hunt {
            for building in &self.structures {
                if let Some(ti) = self.index_of(building.id) {
                    consider(ti, None);
                }
            }
        } else {
            let spec = self.agents[ui].spec?;
            let range = spec
                .range_256
                .max(spec.secondary.map_or(0, |s| s.range_256));
            if range <= 0 {
                return None;
            }
            // Local engineer guard requires a complete on-map index. A
            // partial view never granted a new capture. Hunt above has its
            // own source and is independent of the targeting phase.
            let state = self
                .targeting
                .as_ref()
                .filter(|s| s.ready && s.outside.is_empty())?;
            let radius = u16::try_from(range / 256)
                .unwrap_or(u16::MAX)
                .saturating_add(state.structure_span)
                .saturating_add(1);
            let from = self.units[ui];
            for point in state.grid.candidates(from.x as u16, from.y as u16, radius) {
                consider(point.id as usize, Some(range));
            }
        }
        best.map(|(_, _, ti)| ti)
    }

    /// Inclusive Chebyshev query radius in cells for the spatial candidate square.
    /// Covers the larger finite weapon range, capped by an explicit guard range.
    /// `None` → caller must fall back (overflow / unusable range encoding).
    fn attack_range_query_radius(&self, ui: usize) -> Option<u16> {
        let guard = self.agents[ui].guard_range_256;
        let weapon = match self.agents[ui].spec {
            Some(spec) => {
                // Range=-2 can reach an assigned target anywhere. For discovery
                // that slot contributes only the configured guard range (or zero).
                let scan = |range| if range == i32::MAX { guard } else { range };
                let max_range =
                    scan(spec.range_256).max(spec.secondary.map_or(0, |sec| scan(sec.range_256)));
                if max_range <= 0 {
                    Some(0)
                } else {
                    // Height affects reach against a known target. The
                    // sentry still scans the normal weapon and air rings.
                    let air = self.agents[ui].target_range(max_range, true);
                    u16::try_from(max_range.max(air).saturating_add(self.bunker_range(ui)) / 256)
                        .ok()
                }
            }
            None => u16::try_from(kind_stats(self.units[ui].kind).range).ok(),
        }?;
        if guard == 0 {
            Some(weapon)
        } else {
            Some(i32::from(weapon).min(guard / 256) as u16)
        }
    }
}

/// Reuse the allocation across attackers, including on a stale index retry.
pub(super) fn acquire_in_range(battle: &mut Battle, attacker: usize, side: u8) -> Option<u32> {
    acquire(battle, attacker, side, None)
}

fn acquire(
    battle: &mut Battle,
    attacker: usize,
    side: u8,
    area: Option<area::Search>,
) -> Option<u32> {
    let mut contacts = battle
        .targeting
        .as_mut()
        .map(|s| core::mem::take(&mut s.contacts))
        .unwrap_or_default();
    contacts.clear();
    let scan = battle
        .collect_guard_contacts(attacker, side, &mut contacts, ContactSource::Spatial, area)
        .or_else(|| {
            contacts.clear();
            battle.collect_guard_contacts(
                attacker,
                side,
                &mut contacts,
                ContactSource::Roster,
                area,
            )
        });
    let found = scan.map(|s| battle.resolve_guard_scan(attacker, &contacts, s, area));
    if let Some(state) = battle.targeting.as_mut() {
        state.contacts = contacts;
    }
    found.flatten()
}

#[cfg(test)]
pub(super) fn nearest_living_in_weapon_range(
    battle: &Battle,
    attacker: usize,
    side: u8,
) -> Option<u32> {
    if let Some(answer) = battle.try_nearest_living_in_weapon_range_spatial(attacker, side) {
        return answer;
    }
    battle.nearest_living_in_weapon_range_scan(attacker, side)
}

#[cfg(test)]
impl Battle {
    fn test_set_unit_xy(&mut self, id: u32, x: i32, y: i32) {
        if let Some(i) = self.index_of(id) {
            self.units[i].x = x;
            self.units[i].y = y;
        }
    }

    fn test_set_unit_hp(&mut self, id: u32, hp: i32) {
        if let Some(i) = self.index_of(id) {
            self.units[i].hp = hp;
        }
    }

    fn test_insert_unit(&mut self, unit: Unit) {
        let pos = self.units.partition_point(|u| u.id < unit.id);
        self.agents.insert(pos, super::idle_agent());
        self.abilities.rows.insert(pos, Default::default());
        self.units.insert(pos, unit);
    }

    fn test_order_is_attack(&self, id: u32, target: u32) -> bool {
        match self.index_of(id) {
            Some(i) => {
                matches!(self.agents[i].order, super::Order::Attack { target: t } if t == target)
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod nearest_order_tests;
