//! Map radiation sites, per-cell levels, periodic damage, decay, and
//! area-fire deploy pulses (Deployer + DeployFire + AreaFire + RadLevel).
//!
//! Site intensity and light follow separate local clocks. Damage samples the
//! accumulated cell level on the global application frame, before movement.

use crate::map::terrain::Grid;
use alloc::vec::Vec;

use super::super::{Battle, KIND_BASE, MOBILITY_FLY, VeteranRate};

/// Soft reserve for simultaneous rad sites (grows past this; not a hard cap).
const SITE_RESERVE: usize = 512;
/// Soft reserve for densified level rows (grows past this; not a hard cap).
const LEVEL_RESERVE: usize = 8192;
/// Soft reserve on simultaneous area-fire rad deployers (grows past this; not a hard cap).
const DEPLOYER_RESERVE: usize = 512;
/// Initial prepare delay before the first deploy fire (baseline `15 + other ROF`).
const DEPLOY_PREP_BASE: u16 = 15;

/// Rules knobs for radiation (from `[Radiation]`).
///
/// `level_factor` / `light_factor` / `tint_factor` are milliscale (1000 = 1.0).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadiationRules {
    pub application_delay: u16,
    pub duration_multiple: u16,
    pub level_delay: u16,
    /// Milliscale damage multiplier; classic `RadLevelFactor=0.2` → 200.
    pub level_factor: u16,
    pub level_max: u16,
    pub light_delay: u16,
    pub light_factor: u16,
    pub tint_factor: u16,
}

impl Default for RadiationRules {
    fn default() -> Self {
        Self {
            application_delay: 15,
            duration_multiple: 1,
            level_delay: 15,
            level_factor: 1000,
            level_max: 500,
            light_delay: 15,
            light_factor: 1000,
            tint_factor: 1000,
        }
    }
}

/// Compact bind for an area-fire radiation deployer (no unit type names).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadDeployBind {
    pub level: u16,
    pub radius_256: u16,
    pub fire_once: bool,
    /// Auto-undeploy ticks after deploy (`0` = stay until toggled / leave).
    pub undeploy_delay: u16,
}

/// One authored / warhead-spawned radiation epicenter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadSite {
    pub x: i16,
    pub y: i16,
    pub level: u16,
    pub radius_256: u16,
    pub initial_level: u16,
    pub created_at: u32,
    pub duration: u32,
}

impl RadSite {
    fn remaining(&self, tick: u32) -> u32 {
        self.duration
            .saturating_sub(tick.saturating_sub(self.created_at))
    }

    fn current_level(&self, tick: u32) -> u16 {
        (u64::from(self.initial_level) * u64::from(self.remaining(tick))
            / u64::from(self.duration.max(1))) as u16
    }

    fn stepped(&self, tick: u32, delay: u16, initial: u16) -> u16 {
        let delay = u32::from(delay.max(1));
        let steps = (self.duration / delay).max(1);
        let elapsed = tick.saturating_sub(self.created_at);
        if elapsed >= self.duration {
            return 0;
        }
        let decrement = u32::from(initial) / steps;
        (u32::from(initial) - decrement * (elapsed / delay)) as u16
    }

    /// Source level on the light timer, before applying the light factor.
    pub fn light_level(&self, tick: u32, rules: RadiationRules) -> u16 {
        self.stepped(tick, rules.light_delay, self.initial_level)
    }

    /// Scale the initial intensity before partitioning its fade into steps.
    pub fn light_intensity(&self, tick: u32, rules: RadiationRules) -> u16 {
        let initial = u32::from(self.initial_level) * u32::from(rules.light_factor) / 1000;
        self.stepped(tick, rules.light_delay, initial.min(2000) as u16)
    }

    /// Tint uses the remaining lifetime sampled at the last light update.
    pub fn light_remaining(&self, tick: u32, rules: RadiationRules) -> u32 {
        let delay = u32::from(rules.light_delay.max(1));
        let elapsed = tick.saturating_sub(self.created_at);
        if elapsed >= self.duration {
            0
        } else {
            self.duration - elapsed / delay * delay
        }
    }
}

/// Sparse per-cell accumulated level (sorted by packed cell key).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RadLevel {
    key: u32,
    // Keep fractions until all sites at the cell are summed.
    level: u32,
}

/// Per-unit area-fire rad deploy state (sorted by id).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RadDeployer {
    id: u32,
    level: u16,
    radius_256: u16,
    fire_once: bool,
    undeploy_delay: u16,
    deployed: bool,
    /// Ticks left in PreparingToFire before a cooldown / fire check.
    prep: u16,
    fire_count: u16,
    /// Remaining auto-undeploy ticks while deployed (`None` = not armed).
    auto_left: Option<u16>,
    /// Absolute battle tick of the last successful deploy / undeploy swap.
    switched_at: Option<u32>,
}

/// Radiation subsystem owned by [`super::Field`].
pub(super) struct Radiation {
    pub rules: RadiationRules,
    sites: Vec<RadSite>,
    levels: Vec<RadLevel>,
    revision: u64,
    pub(super) step: u32,
    next_change: u32,
    /// Unit ids immune to radiation (sorted). Match binds from techno flags.
    immune: Vec<u32>,
    /// Area-fire deployers (sorted by id).
    deployers: Vec<RadDeployer>,
    /// Pending densify contributions (sorted + merged on commit).
    pending: Vec<RadLevel>,
    /// Merge output buffer (swapped with `levels`).
    merge_buf: Vec<RadLevel>,
    /// Bound `RadSiteWarhead` verses (millipercent; missing slots stay 1000).
    site_verses: [i32; 11],
    /// Warhead `Radiation=yes` — when set, techno ImmuneToRadiation skips the dose.
    site_radiation: bool,
    /// Warhead `PenetratesBunker=yes`: the dose reaches a vehicle in a bunker.
    site_penetrates_bunker: bool,
}

impl Default for Radiation {
    fn default() -> Self {
        let mut rad = Self {
            rules: RadiationRules::default(),
            sites: Vec::new(),
            levels: Vec::new(),
            revision: 0,
            step: 0,
            next_change: u32::MAX,
            immune: Vec::new(),
            deployers: Vec::new(),
            pending: Vec::new(),
            merge_buf: Vec::new(),
            site_verses: [1000; 11],
            site_radiation: true,
            site_penetrates_bunker: false,
        };
        rad.sites.reserve(SITE_RESERVE);
        rad.levels.reserve(LEVEL_RESERVE);
        rad.pending.reserve(LEVEL_RESERVE);
        rad.merge_buf.reserve(LEVEL_RESERVE);
        rad.deployers.reserve(DEPLOYER_RESERVE);
        rad
    }
}

impl Radiation {
    pub(super) fn set_rules(&mut self, rules: RadiationRules) {
        self.rules = rules;
    }

    /// Bind map `RadSiteWarhead` verses and flags for periodic cell damage.
    pub(super) fn set_site_warhead(
        &mut self,
        verses: [i32; 11],
        radiation: bool,
        penetrates_bunker: bool,
    ) {
        self.site_verses = verses;
        self.site_radiation = radiation;
        self.site_penetrates_bunker = penetrates_bunker;
    }

    pub(super) fn set_immune(&mut self, id: u32, immune: bool) {
        match self.immune.binary_search(&id) {
            Ok(i) => {
                if !immune {
                    self.immune.remove(i);
                }
            }
            Err(i) => {
                if immune {
                    self.immune.insert(i, id);
                }
            }
        }
    }

    pub(super) fn forget_unit(&mut self, id: u32) {
        if let Ok(i) = self.immune.binary_search(&id) {
            self.immune.remove(i);
        }
        if let Ok(i) = self.deployers.binary_search_by_key(&id, |d| d.id) {
            self.deployers.remove(i);
        }
    }

    pub(super) fn is_immune(&self, id: u32) -> bool {
        self.immune.binary_search(&id).is_ok()
    }

    #[cfg(test)]
    pub(super) fn site_count(&self) -> usize {
        self.sites.len()
    }

    pub(super) fn level_at(&self, x: i32, y: i32) -> u16 {
        let key = pack_xy(x, y);
        match self.levels.binary_search_by_key(&key, |r| r.key) {
            Ok(i) => (self.levels[i].level >> 16) as u16,
            Err(_) => 0,
        }
    }

    pub(super) fn site_level_at(&self, x: i32, y: i32) -> u16 {
        self.sites
            .iter()
            .find(|s| i32::from(s.x) == x && i32::from(s.y) == y)
            .map(|s| s.level)
            .unwrap_or(0)
    }

    pub(super) fn deployer_index(&self, id: u32) -> Option<usize> {
        self.deployers.binary_search_by_key(&id, |d| d.id).ok()
    }

    pub(super) fn has_deployer(&self, id: u32) -> bool {
        self.deployer_index(id).is_some()
    }

    pub(super) fn is_deployed(&self, id: u32) -> bool {
        self.deployer_index(id)
            .is_some_and(|i| self.deployers[i].deployed)
    }

    pub(super) fn deployer_switched_at(&self, id: u32) -> Option<u32> {
        self.deployer_index(id)
            .and_then(|i| self.deployers[i].switched_at)
    }

    /// Bind / replace area-fire rad deploy knobs for a living unit.
    pub(super) fn configure_deployer(&mut self, id: u32, bind: RadDeployBind) -> bool {
        if bind.level == 0 || bind.radius_256 == 0 {
            return false;
        }
        match self.deployers.binary_search_by_key(&id, |d| d.id) {
            Ok(i) => {
                let row = &mut self.deployers[i];
                row.level = bind.level;
                row.radius_256 = bind.radius_256;
                row.fire_once = bind.fire_once;
                row.undeploy_delay = bind.undeploy_delay;
                // Keep live deploy state; only refresh weapon knobs.
                true
            }
            Err(i) => {
                self.deployers.insert(
                    i,
                    RadDeployer {
                        id,
                        level: bind.level,
                        radius_256: bind.radius_256,
                        fire_once: bind.fire_once,
                        undeploy_delay: bind.undeploy_delay,
                        deployed: false,
                        prep: 0,
                        fire_count: 0,
                        auto_left: None,
                        switched_at: None,
                    },
                );
                true
            }
        }
    }

    /// Deploy judgment cooldown (ticks) before the next site reinforce.
    ///
    /// Mirrors baseline: `max(0, siteLevel * durationMultiple - levelDelay)`,
    /// with a quarter-duration credit on the second pulse (`fire_count == 1`).
    pub(super) fn deploy_fire_cooldown(
        &self,
        site_level: u16,
        weapon_level: u16,
        fire_count: u16,
    ) -> u32 {
        if site_level == 0 {
            return 0;
        }
        let multiple = u32::from(self.rules.duration_multiple.max(1));
        let level_delay = u32::from(self.rules.level_delay);
        let mut cool = u32::from(site_level)
            .saturating_mul(multiple)
            .saturating_sub(level_delay);
        if fire_count == 1 {
            let credit = multiple.saturating_mul(u32::from(weapon_level)) / 4;
            cool = cool.saturating_sub(credit);
        }
        cool
    }

    /// One source per epicenter. A new hit contributes to the remaining
    /// strength, retaining the original extent and restarting the local clocks.
    fn create_site(
        &mut self,
        x: i32,
        y: i32,
        rad_level: u16,
        radius_256: u16,
        grid: Option<&Grid>,
    ) -> bool {
        let (Ok(x), Ok(y)) = (i16::try_from(x), i16::try_from(y)) else {
            return false;
        };
        if rad_level == 0 || radius_256 == 0 {
            return false;
        }
        let existing = self.sites.iter().position(|s| s.x == x && s.y == y);
        let (level, radius_256) = existing.map_or((rad_level, radius_256), |i| {
            let site = self.sites[i];
            (
                site.current_level(self.step).saturating_add(rad_level),
                site.radius_256,
            )
        });
        let duration = u32::from(level) * u32::from(self.rules.duration_multiple.max(1));
        let site = RadSite {
            x,
            y,
            level,
            radius_256,
            initial_level: level,
            created_at: self.step,
            duration,
        };
        let interval = u32::from(self.rules.level_delay.max(1));
        self.next_change = self
            .next_change
            .min(self.step.saturating_add(duration.min(interval)));
        if let Some(index) = existing {
            self.sites[index] = site;
            self.rebuild_levels(grid);
        } else {
            self.sites.push(site);
            self.emit_disk(site, grid);
            self.commit_pending();
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    fn emit_disk(&mut self, site: RadSite, grid: Option<&Grid>) {
        if site.level == 0 {
            return;
        }
        let cx = i32::from(site.x);
        let cy = i32::from(site.y);
        let z = |x, y| {
            grid.and_then(|g| g.get(x, y))
                .map_or(0, |cell| cell.surface_z(false, 0, 0))
        };
        let cz = z(cx, cy);
        let radius = u64::from(site.radius_256);
        let r = i32::from(site.radius_256) / 256;
        let delay = u32::from(self.rules.level_delay.max(1));
        let steps = (site.duration / delay).max(1);
        let left = steps.saturating_sub(self.step.saturating_sub(site.created_at) / delay);
        for dy in -r..=r {
            for dx in -r..=r {
                let x = cx + dx;
                let y = cy + dy;
                let dz = i64::from(z(x, y) - cz);
                let squared = (((dx * dx + dy * dy) as u64) << 16) + (dz * dz) as u64;
                if squared >= radius * radius {
                    continue;
                }
                let fall =
                    (radius - squared.isqrt()) * (u64::from(site.initial_level) << 16) / radius;
                let level = (fall * u64::from(left) / u64::from(steps)) as u32;
                if level != 0 {
                    self.pending.push(RadLevel {
                        key: pack_xy(x, y),
                        level,
                    });
                }
            }
        }
    }

    /// Sort-merge `pending` into `levels` without mid-vec inserts.
    fn commit_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        self.pending.sort_unstable_by_key(|row| row.key);
        coalesce_pending(&mut self.pending);

        self.merge_buf.clear();
        let mut i = 0usize;
        let mut j = 0usize;
        while i < self.levels.len() && j < self.pending.len() {
            let left = self.levels[i];
            let right = self.pending[j];
            if left.key < right.key {
                self.merge_buf.push(left);
                i += 1;
            } else if left.key > right.key {
                self.merge_buf.push(right);
                j += 1;
            } else {
                let next = left.level.saturating_add(right.level);
                self.merge_buf.push(RadLevel {
                    key: left.key,
                    level: next,
                });
                i += 1;
                j += 1;
            }
        }
        if i < self.levels.len() {
            self.merge_buf.extend_from_slice(&self.levels[i..]);
        }
        if j < self.pending.len() {
            self.merge_buf.extend_from_slice(&self.pending[j..]);
        }
        self.pending.clear();
        core::mem::swap(&mut self.levels, &mut self.merge_buf);
    }

    /// Rebuild densified levels from living sites (after decay).
    fn rebuild_levels(&mut self, grid: Option<&Grid>) {
        self.levels.clear();
        for i in 0..self.sites.len() {
            self.emit_disk(self.sites[i], grid);
        }
        self.commit_pending();
    }

    fn advance(&mut self, step: u32, grid: Option<&Grid>) {
        self.step = step;
        if step < self.next_change || self.sites.is_empty() {
            return;
        }
        let delay = u32::from(self.rules.level_delay.max(1));
        let mut next = u32::MAX;
        self.sites.retain_mut(|site| {
            let remaining = site.remaining(step);
            if remaining == 0 {
                return false;
            }
            let elapsed = step.saturating_sub(site.created_at);
            next = next.min(step.saturating_add(remaining.min(delay - elapsed % delay)));
            let steps = (site.duration / delay).max(1);
            let left = steps.saturating_sub(elapsed / delay);
            site.level =
                (u64::from(site.initial_level) * u64::from(left) / u64::from(steps)) as u16;
            true
        });
        self.next_change = next;
        self.rebuild_levels(grid);
        self.revision = self.revision.wrapping_add(1);
    }

    #[cfg(test)]
    pub(super) fn cell_damage(&self, level: u16) -> i32 {
        let capped = level.min(self.rules.level_max);
        let factor = self.rules.level_factor;
        if capped == 0 || factor == 0 {
            return 0;
        }
        (u32::from(capped) * u32::from(factor) / 1000) as i32
    }
}

/// Cell damage becomes an integer packet before the armor calculation.
fn rad_dose_hp(
    capped_level: u16,
    level_factor: u16,
    verse: i32,
    veteran_armor: VeteranRate,
    crate_armor_1000: u16,
) -> i32 {
    if capped_level == 0 || level_factor == 0 || verse <= 0 {
        return 0;
    }
    let packet = i64::from(capped_level) * i64::from(level_factor) / 1000;
    let raw = packet * i64::from(verse);
    if (veteran_armor.parts() <= 0 || veteran_armor == VeteranRate::ONE) && crate_armor_1000 == 1000
    {
        return (raw / 1000).min(i64::from(i32::MAX)) as i32;
    }
    let veteran = if veteran_armor.parts() > 0 {
        veteran_armor.parts()
    } else {
        VeteranRate::SCALE
    };
    let denom = i128::from(veteran) * i128::from(crate_armor_1000.max(1));
    ((i128::from(raw) * i128::from(VeteranRate::SCALE)) / denom).min(i128::from(i32::MAX)) as i32
}

/// Coalesce sorted pending rows with the same key (sum, clamp).
fn coalesce_pending(pending: &mut Vec<RadLevel>) {
    if pending.len() <= 1 {
        return;
    }
    let mut w = 0usize;
    for r in 1..pending.len() {
        if pending[r].key == pending[w].key {
            pending[w].level = pending[w].level.saturating_add(pending[r].level);
        } else {
            w += 1;
            pending[w] = pending[r];
        }
    }
    pending.truncate(w + 1);
}

impl Battle {
    /// Bind `[Radiation]` knobs used by site damage / decay / deploy cooldown.
    pub fn set_radiation_rules(&mut self, rules: RadiationRules) {
        self.field.radiation.set_rules(rules);
    }

    /// Bind map `RadSiteWarhead` verses (millipercent), `Radiation` and
    /// `PenetratesBunker` for cell doses.
    ///
    /// Each dose scales by armor index, then veteran STRONGER and crate armor,
    /// truncating once. ImmuneToRadiation skips when `radiation` is set.
    pub fn set_rad_site_warhead(
        &mut self,
        verses: [i32; 11],
        radiation: bool,
        penetrates_bunker: bool,
    ) {
        self.field
            .radiation
            .set_site_warhead(verses, radiation, penetrates_bunker);
    }

    /// Mark a living unit as immune / susceptible to radiation.
    pub fn field_set_rad_immune(&mut self, id: u32, immune: bool) -> bool {
        if self.index_of(id).is_none() {
            return false;
        }
        self.field.radiation.set_immune(id, immune);
        true
    }

    /// Bind area-fire radiation deploy knobs (Deployer + DeployFire + AreaFire).
    /// Does not toggle deploy; call after unit configure. Rejects zero level/radius_256.
    ///
    /// The integer helper accepts whole cells. `undeploy_delay` 0 keeps
    /// the unit deployed until toggle / leave / death.
    pub fn configure_rad_deploy(
        &mut self,
        id: u32,
        level: u16,
        radius: u8,
        fire_once: bool,
        undeploy_delay: u16,
    ) -> bool {
        self.configure_rad_deploy_256(
            id,
            level,
            u16::from(radius) * 256,
            fire_once,
            undeploy_delay,
        )
    }

    pub fn configure_rad_deploy_256(
        &mut self,
        id: u32,
        level: u16,
        radius_256: u16,
        fire_once: bool,
        undeploy_delay: u16,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        self.field.radiation.configure_deployer(
            id,
            RadDeployBind {
                level,
                radius_256,
                fire_once,
                undeploy_delay,
            },
        )
    }

    /// True when the unit has a bound area-fire radiation deploy profile.
    pub fn has_rad_deploy(&self, id: u32) -> bool {
        self.field.radiation.has_deployer(id)
    }

    /// Create or reinforce a radiation site (warhead / deployer).
    pub fn create_rad_site(&mut self, x: i32, y: i32, rad_level: u16, radius: u8) -> bool {
        self.create_rad_site_256(x, y, rad_level, u16::from(radius) * 256)
    }

    pub fn create_rad_site_256(&mut self, x: i32, y: i32, rad_level: u16, radius_256: u16) -> bool {
        if !self.in_bounds(x, y) || rad_level == 0 || radius_256 == 0 {
            return false;
        }
        self.field.radiation.create_site(
            x,
            y,
            rad_level,
            radius_256,
            self.ground_path.terrain.as_ref(),
        )
    }

    pub fn rad_sites(&self) -> &[RadSite] {
        &self.field.radiation.sites
    }

    pub fn radiation_rules(&self) -> RadiationRules {
        self.field.radiation.rules
    }

    pub fn radiation_revision(&self) -> u64 {
        self.field.radiation.revision
    }

    pub fn radiation_active(&self) -> bool {
        !self.field.radiation.levels.is_empty()
    }

    /// Current densified level at a cell (`0` if clean).
    pub fn rad_level_at(&self, x: i32, y: i32) -> u16 {
        self.field.radiation.level_at(x, y)
    }

    /// Epicenter level at a cell (`0` if no site).
    pub fn rad_site_level_at(&self, x: i32, y: i32) -> u16 {
        self.field.radiation.site_level_at(x, y)
    }

    /// Sample the global frame before locomotors update. A hit in the combat
    /// phase cannot retroactively harm an object on that same frame.
    pub(in crate::battle) fn tick_radiation(&mut self, step: u32) {
        let rad = &mut self.field.radiation;
        rad.advance(step, self.ground_path.terrain.as_ref());
        if !rad.levels.is_empty()
            && step
                .saturating_sub(1)
                .is_multiple_of(u32::from(rad.rules.application_delay.max(1)))
        {
            self.apply_radiation_damage();
        }
    }

    /// Exact-side owner gate for area-fire rad deploy toggle (allies are not owners).
    pub(in crate::battle) fn can_toggle_rad_deploy_for(&self, side: u8, i: usize) -> bool {
        let u = self.units[i];
        if u.hp <= 0 || u.side != side {
            return false;
        }
        self.field.radiation.has_deployer(u.id)
    }

    /// Toggle area-fire rad deploy for the owning side. Atomic; starts / stops site pulses.
    pub(in crate::battle) fn toggle_rad_deploy_for(&mut self, side: u8, id: u32) -> bool {
        if self.winner.is_some() {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if !self.can_toggle_rad_deploy_for(side, i) {
            return false;
        }
        self.cancel_boarding(&[id]);
        self.cancel_capture(&[id]);
        self.cancel_garrison(&[id]);
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if !self.can_toggle_rad_deploy_for(side, i) {
            return false;
        }
        self.agents[i].order = super::super::Order::Idle;
        self.agents[i].retaliate = false;
        self.agents[i].maneuver = super::super::maneuvers::Maneuver::None;
        self.set_rad_deployed_at(i, id, !self.field.radiation.is_deployed(id));
        true
    }

    /// Undeploy a rad deployer without clearing orders (move-site leave).
    pub(in crate::battle) fn leave_rad_deploy(&mut self, ui: usize) {
        let id = self.units[ui].id;
        if !self.field.radiation.is_deployed(id) {
            return;
        }
        self.set_rad_deployed_at(ui, id, false);
    }

    pub(in crate::battle) fn is_rad_deployed_unit(&self, id: u32) -> bool {
        self.field.radiation.is_deployed(id)
    }

    pub(in crate::battle) fn rad_deploy_switched_at(&self, id: u32) -> Option<u32> {
        self.field.radiation.deployer_switched_at(id)
    }

    fn set_rad_deployed_at(&mut self, ui: usize, id: u32, deployed: bool) {
        let Some(di) = self.field.radiation.deployer_index(id) else {
            return;
        };
        let tick = self.tick;
        let other_cool = self.agents[ui].cooldown;
        let row = &mut self.field.radiation.deployers[di];
        if row.deployed == deployed {
            return;
        }
        row.deployed = deployed;
        row.switched_at = Some(tick);
        if deployed {
            row.prep = DEPLOY_PREP_BASE.saturating_add(other_cool);
            row.fire_count = 0;
            row.auto_left = if row.undeploy_delay > 0 {
                Some(row.undeploy_delay)
            } else {
                None
            };
        } else {
            row.prep = 0;
            row.fire_count = 0;
            row.auto_left = None;
        }
        self.agents[ui].burst = Default::default();
        self.record_deployment(ui, crate::battle::DeploymentChange::Stance(deployed));
    }

    pub(super) fn tick_rad_deployers(&mut self) {
        if self.field.radiation.deployers.is_empty() || self.winner.is_some() {
            return;
        }
        // Keep the deployer table aligned with living units (sorted remove, no swap).
        let mut di = 0;
        while di < self.field.radiation.deployers.len() {
            let id = self.field.radiation.deployers[di].id;
            let Some(ui) = self.index_of(id) else {
                // A passenger is temporarily absent from the ground roster.
                // Permanent removal already releases bindings in field_forget.
                di += 1;
                continue;
            };
            if self.units[ui].hp <= 0 {
                self.field.radiation.forget_unit(id);
                continue;
            }
            if !self.field.radiation.deployers[di].deployed {
                di += 1;
                continue;
            }

            // Auto-undeploy when the timer elapses outside an in-progress fire-up.
            if let Some(left) = self.field.radiation.deployers[di].auto_left {
                let next = left.saturating_sub(1);
                if next == 0 {
                    self.field.radiation.deployers[di].auto_left = None;
                    // Only retract while idle / preparing (baseline gate).
                    if self.field.radiation.deployers[di].prep > 0
                        || self.field.radiation.deployers[di].fire_count == 0
                        || !self.field.radiation.deployers[di].fire_once
                    {
                        self.set_rad_deployed_at(ui, id, false);
                        di += 1;
                        continue;
                    }
                } else {
                    self.field.radiation.deployers[di].auto_left = Some(next);
                }
            }

            let fire_once = self.field.radiation.deployers[di].fire_once;
            let fire_count = self.field.radiation.deployers[di].fire_count;
            if fire_once && fire_count > 0 {
                // Weapon spent; stay deployed until toggle / leave / auto.
                di += 1;
                continue;
            }

            if self.field.radiation.deployers[di].prep > 0 {
                self.field.radiation.deployers[di].prep -= 1;
                di += 1;
                continue;
            }

            let level = self.field.radiation.deployers[di].level;
            let radius_256 = self.field.radiation.deployers[di].radius_256;
            let x = self.units[ui].x;
            let y = self.units[ui].y;
            let site = self.field.radiation.site_level_at(x, y);
            let cool = self
                .field
                .radiation
                .deploy_fire_cooldown(site, level, fire_count);
            if cool > 0 {
                di += 1;
                continue;
            }
            let _ = self.create_rad_site_256(x, y, level, radius_256);
            self.field.radiation.deployers[di].fire_count = fire_count.saturating_add(1);
            di += 1;
        }
    }

    fn apply_radiation_damage(&mut self) {
        if self.winner.is_some() || self.field.radiation.levels.is_empty() {
            return;
        }
        // Visit each foot object once, even when its death creates another
        // field and reorders the sparse cell table. Ignore path reservations.
        let rules = self.field.radiation.rules;
        let site_radiation = self.field.radiation.site_radiation;
        let site_verses = self.field.radiation.site_verses;
        let penetrates = self.field.radiation.site_penetrates_bunker;
        for ui in 0..self.units.len() {
            let u = self.units[ui];
            if !u.has_combat_position()
                || u.kind == KIND_BASE
                || self.agents[ui].mobility == MOBILITY_FLY
                || self.air_target(ui)
            {
                continue;
            }
            let [x, y, _] = self.object_center_256(ui);
            let level = self.rad_level_at((x + 128).div_euclid(256), (y + 128).div_euclid(256));
            if level == 0
                || (site_radiation && self.field.radiation.is_immune(u.id))
                || self.bunker_spares(ui, penetrates)
            {
                continue;
            }
            let armor = self.agents[ui]
                .spec
                .map_or(0, |s| usize::from(s.armor.min(10)));
            let vet = self.veteran_mult_at(ui, crate::battle::ability_bits::STRONGER);
            let crate_armor = self
                .abilities
                .rows
                .get(ui)
                .map_or(1000, |row| row.crate_bonus.armor_1000);
            let applied = rad_dose_hp(
                level.min(rules.level_max),
                rules.level_factor,
                site_verses[armor],
                vet,
                crate_armor,
            );
            if applied > 0 && self.power_damage(u.id, applied, 0, 0, true) > 0 {
                if self.units[ui].hp <= 0 {
                    self.combat_fell(ui, self.site_death);
                } else {
                    self.scatter_on_wound(ui, 0, 0);
                }
            }
        }
    }
}

fn pack_xy(x: i32, y: i32) -> u32 {
    let xx = (x + 32_768) as u32;
    let yy = (y + 32_768) as u32;
    (yy << 16) | (xx & 0xffff)
}

#[cfg(test)]
mod tests;
