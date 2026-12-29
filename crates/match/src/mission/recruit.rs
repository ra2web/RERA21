//! CreateTeam / DestroyTeam recruiter for campaign missions.
//! Recruits living non-building map units by TeamType House + TaskForce counts;
//! never spawns. Script launch goes through `scripts::Teams::{start,attach}`.
//!
//! Also hosts [`house_ai::HouseAi`]: AITriggersBegin switches, condition/weight
//! picks, and CreateTeam intents run at the top of [`Recruiter::run_after_house_order`].

use std::collections::{HashMap, HashSet, VecDeque};

use rera21_sim::battle::{Battle, KIND_BASE};

use super::Sections;
use super::actions;
use super::scripts::Teams;

#[path = "house_ai.rs"]
mod house_ai;

pub(crate) use house_ai::{AiDifficulty, HouseObs};
pub(super) use house_ai::{HouseAi, TeamPick};

const ACT_CREATE_TEAM: u32 = 4;
const ACT_DESTROY_TEAM: u32 = 5;

/// Additive ranking cost, in squared leptons. An allowed mismatch does not
/// automatically lose to a distant member of the same group.
const OTHER_GROUP_COST: u64 = 12_800;

fn blocked_missions(map: &Sections, rules: Option<&Sections>) -> u32 {
    let mut blocked = 0;
    for source in rules.into_iter().chain([map]) {
        for (name, entries) in source {
            let Some(raw) = entries
                .iter()
                .rev()
                .find(|(key, _)| key.eq_ignore_ascii_case("Recruitable"))
                .map(|(_, value)| value)
            else {
                continue;
            };
            let Some((_, mission)) = crate::rules::ai_plan::RECRUIT_MISSIONS
                .into_iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
            else {
                continue;
            };
            let bit = 1 << (mission as u32);
            if parse_bool_flag(raw) {
                blocked &= !bit;
            } else {
                blocked |= bit;
            }
        }
    }
    blocked
}

#[derive(Clone)]
struct TaskEntry {
    /// Index into `Recruiter::type_index` values (normalized name).
    type_idx: u32,
    count: u16,
}

#[derive(Clone)]
struct TeamSpec {
    house: String,
    /// Population slot bound to the template house. `usize::MAX` means unknown.
    house_slot: usize,
    task_force: Vec<TaskEntry>,
    full: bool,
    /// Automatic creation quota. Negative means unlimited. Explicit actions bypass it.
    max: i32,
    recruiter: bool,
    reinforce: bool,
    base_defense: bool,
    /// TeamType.Autocreate=yes — factory/recruit path after action 13.
    autocreate: bool,
    /// TeamType `Waypoint` center in leptons. Recruitment takes the nearest
    /// eligible member for each TaskForce slot.
    origin: Option<[i32; 2]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Assemble before any script instance exists.
    Forming,
    /// Keep filling an already-started Recruiter instance.
    Augment { group: u32 },
    /// A running team keeps its script and quota while it replaces casualties.
    Replace { group: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingKind {
    Waiting,
    Request,
}

struct Creation {
    key: String,
    /// None preserves map action and automatic template ownership.
    owner: Option<usize>,
    born: u32,
}

struct Request {
    team_key: String,
    owner: usize,
    pending: Vec<u32>,
    /// Remaining TaskForce slots by type index.
    remaining: Vec<(u32, u16)>,
    mode: Mode,
    /// Birth sequence for TotalAITeamCap defense eviction age.
    born_seq: u32,
}

/// A passenger is unavailable to other teams until its flight finishes forming.
/// A command can take ownership during the gap between individual landings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AirClaim {
    Assigned,
    Detached,
}

/// Pending CreateTeam / DestroyTeam scheduler over existing battle units.
pub(super) struct Recruiter {
    pub(super) exclude_engaged: bool,
    blocked_missions: u32,
    aircraft_types: HashSet<u32>,
    teams: HashMap<String, TeamSpec>,
    /// Living unit id → interned type name index (filled by `observe`).
    unit_types: HashMap<u32, u32>,
    /// Normalized type name → dense index (never shrinks).
    type_index: HashMap<String, u32>,
    /// Dense index → normalized type name (for House AI ownership counts).
    type_names: Vec<String>,
    /// Reserved unit → owning request index into `requests`.
    reserved: HashMap<u32, usize>,
    /// Unlike request slots, these claims survive request list rebuilds.
    air_claims: HashMap<u32, AirClaim>,
    requests: Vec<Request>,
    /// Accepted creation intents in action order, one entry per instance.
    waiting: VecDeque<Creation>,
    /// DestroyTeam team keys to apply on `run` (deduped per queue).
    cancels: Vec<(String, u32)>,
    scratch_ids: Vec<u32>,
    /// Campaign AITrigger engine (switches / conditions / weights / picks).
    ai: HouseAi,
    /// Size of the append-only population index, including country aliases.
    bound_names: usize,
    /// Stable house keys for AI enemy walk (capacity reused).
    house_order: Vec<String>,
    /// Parallel pop slots for `house_order` (stable numeric keys).
    house_slots: Vec<usize>,
    /// Scratch counts for (house_slot, type_idx) → living units.
    type_count_scratch: HashMap<(usize, u32), u32>,
    /// One-pass team totals / defense by house_slot (capacity reused).
    team_total_scratch: Vec<u32>,
    team_defense_scratch: Vec<u32>,
    /// Reused pick / autocreate buffers (capacity preserved).
    scratch_picks: Vec<u32>,
    /// Live roster buckets, ordered by id and reused across simulation steps.
    candidates: HashMap<(usize, u32), Vec<u32>>,
    /// Reused `(distance, id)` ranking buffer for waypoint teams.
    scratch_ranked: Vec<(u64, u32)>,
    scratch_queue: Vec<String>,
    /// Ordered fill rows `(house_slot, type_idx, count)` — house_order × request order.
    production_rows: Vec<(u32, u32, u16)>,
    /// Spare units, queued products and factory deliveries by house and type.
    under_scratch: HashMap<(u32, u32), u16>,
    /// AI picks of the current pass (capacity reused).
    last_picks: Vec<TeamPick>,
    /// Last tick that ran the Autocreate sweep (`u32::MAX` = never).
    last_autocreate: u32,
    /// Monotonic birth sequence for waiting / requests / script groups.
    born_seq: u32,
}

impl Recruiter {
    #[cfg(test)]
    pub(super) fn new(sections: &Sections) -> Self {
        Self::with_rules(sections, None)
    }

    /// Same as [`Self::new`], merging rules-file `[AITriggerTypes]` / `[General]`.
    pub(super) fn with_rules(sections: &Sections, rule_sections: Option<&Sections>) -> Self {
        let index = SectionIndex::new(sections);
        let mut type_index = HashMap::new();
        let mut type_names = Vec::new();
        let mut task_forces = HashMap::new();
        if let Some(list) = index.get("TaskForces") {
            for (_, id) in list {
                let id = id.trim();
                if id.is_empty() || is_none(id) {
                    continue;
                }
                let key = normalize(id);
                if task_forces.contains_key(&key) {
                    continue;
                }
                if let Some(entries) = read_task_force(&index, id, &mut type_index, &mut type_names)
                {
                    task_forces.insert(key, entries);
                }
            }
        }

        // House AI loads triggers next so condition objects share this type_index.
        let mut ai = HouseAi::new(sections, rule_sections, &mut type_index, &mut type_names);
        let rules = rule_sections
            .filter(|_| ai.uses_regions())
            .map(SectionIndex::new);

        let waypoints = super::waypoint_cells(index.get("Waypoints"));
        let mut aircraft_types = HashSet::new();
        for source in rule_sections.into_iter().chain([sections]) {
            for (_, rows) in source
                .iter()
                .filter(|(key, _)| key.eq_ignore_ascii_case("AircraftTypes"))
            {
                for (_, name) in rows {
                    if let Some(&idx) = type_index.get(&normalize(name)) {
                        aircraft_types.insert(idx);
                    }
                }
            }
        }
        let mut teams = HashMap::new();
        if let Some(list) = index.get("TeamTypes") {
            for (_, id) in list {
                let id = id.trim();
                if id.is_empty() || is_none(id) {
                    continue;
                }
                let key = normalize(id);
                if teams.contains_key(&key) {
                    continue;
                }
                let Some(entries) = index.get(id) else {
                    continue;
                };
                let house = entry(entries, "House")
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !is_none(s))
                    .map(normalize)
                    .unwrap_or_default();
                let Some(tf_raw) = entry(entries, "TaskForce")
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !is_none(s))
                else {
                    continue;
                };
                let tf_key = normalize(tf_raw);
                let Some(task_force) = task_forces.get(&tf_key).cloned() else {
                    continue;
                };
                if task_force.is_empty() {
                    continue;
                }
                if ai.uses_regions() {
                    ai.bind_route(
                        &key,
                        task_force.iter().map(|member| {
                            let name = &type_names[member.type_idx as usize];
                            let field = |key: &str| {
                                index
                                    .last(name, key)
                                    .or_else(|| rules.as_ref()?.last(name, key))
                            };
                            (
                                field("MovementZone").unwrap_or("Normal"),
                                field("Naval").is_some_and(parse_bool_flag),
                                field("Passengers").and_then(parse_i32).unwrap_or(0),
                            )
                        }),
                    );
                }
                let full = entry(entries, "Full").map(parse_bool_flag).unwrap_or(false);
                let max = entry(entries, "Max").and_then(parse_i32).unwrap_or(-1);
                let recruiter = entry(entries, "Recruiter")
                    .map(parse_bool_flag)
                    .unwrap_or(false);
                let base_defense = entry(entries, "IsBaseDefense")
                    .map(parse_bool_flag)
                    .unwrap_or(false);
                let autocreate = entry(entries, "Autocreate")
                    .map(parse_bool_flag)
                    .unwrap_or(false);
                let origin = entry(entries, "Waypoint")
                    .and_then(super::parse_alpha_waypoint)
                    .and_then(|wp| waypoints.get(&wp))
                    .filter(|&&cell| cell != (0, 0))
                    .map(|&(x, y)| [x.saturating_mul(256), y.saturating_mul(256)]);
                teams.insert(
                    key,
                    TeamSpec {
                        house,
                        house_slot: usize::MAX,
                        task_force,
                        full,
                        max,
                        recruiter,
                        reinforce: entry(entries, "Reinforce").is_some_and(parse_bool_flag),
                        base_defense,
                        autocreate,
                        origin,
                    },
                );
            }
        }

        Self {
            exclude_engaged: false,
            blocked_missions: blocked_missions(sections, rule_sections),
            aircraft_types,
            teams,
            unit_types: HashMap::new(),
            type_index,
            type_names,
            reserved: HashMap::new(),
            air_claims: HashMap::new(),
            requests: Vec::new(),
            waiting: VecDeque::new(),
            cancels: Vec::new(),
            scratch_ids: Vec::new(),
            ai,
            bound_names: 0,
            house_order: Vec::new(),
            house_slots: Vec::new(),
            type_count_scratch: HashMap::new(),
            team_total_scratch: Vec::new(),
            team_defense_scratch: Vec::new(),
            scratch_picks: Vec::new(),
            scratch_ranked: Vec::new(),
            candidates: HashMap::new(),
            scratch_queue: Vec::new(),
            production_rows: Vec::new(),
            under_scratch: HashMap::new(),
            last_picks: Vec::new(),
            last_autocreate: u32::MAX,
            born_seq: 0,
        }
    }

    // --- House AI control surface (Mission actions / battle loop wire these) ---

    pub(super) fn ai_mut(&mut self) -> &mut HouseAi {
        &mut self.ai
    }

    pub(super) fn ai(&self) -> &HouseAi {
        &self.ai
    }

    /// Normalized type id for a living observed unit, when known.
    pub(super) fn type_name_of(&self, id: u32) -> Option<&str> {
        let &idx = self.unit_types.get(&id)?;
        self.type_names.get(idx as usize).map(String::as_str)
    }

    pub(super) fn set_ai_triggers(&mut self, house: &str, enabled: bool) {
        self.ai.set_ai_triggers(house, enabled);
    }

    pub(super) fn set_ai_ratio(&mut self, house: &str, ratio: i32) {
        self.ai.set_ai_ratio(house, ratio);
    }

    pub(super) fn set_preferred_target(&mut self, house: &str, target_type: i32) {
        self.ai.set_preferred_target(house, target_type);
    }

    pub(super) fn make_ally(&mut self, a: &str, b: &str) {
        self.ai.make_ally(a, b);
    }

    pub(super) fn make_enemy(&mut self, a: &str, b: &str) {
        self.ai.make_enemy(a, b);
    }

    pub(super) fn set_production(&mut self, house: &str, on: bool) {
        self.ai.set_production(house, on);
    }

    pub(super) fn set_autocreate(&mut self, house: &str, on: bool) {
        self.ai.set_autocreate(house, on);
    }

    pub(super) fn set_ai_difficulty(&mut self, diff: AiDifficulty) {
        self.ai.set_difficulty(diff);
    }

    pub(super) fn set_require_both_defense_teams(&mut self, required: bool) {
        self.ai.set_require_both_defense_teams(required);
    }

    pub(super) fn observe_ai_house(&mut self, house: &str, obs: HouseObs) {
        self.ai.observe_house(house, obs);
    }

    pub(super) fn record_team_outcome(&mut self, team_id: &str, succeeded: bool) {
        self.ai.record_team_outcome(team_id, succeeded);
    }

    /// Stable unique house keys (by pop slot) from the latest order refresh.
    pub(super) fn house_order_keys(&self) -> &[String] {
        &self.house_order
    }

    /// Parallel pop slots for [`Self::house_order_keys`].
    pub(super) fn house_order_slots(&self) -> &[usize] {
        &self.house_slots
    }

    /// House-ordered fill rows after the last pass (slot, type_idx, count).
    pub(super) fn production_rows(&self) -> &[(u32, u32, u16)] {
        &self.production_rows
    }

    /// Interned type name for a dense index from [`Self::production_rows`].
    pub(super) fn type_name(&self, type_idx: u32) -> Option<&str> {
        self.type_names.get(type_idx as usize).map(String::as_str)
    }

    #[cfg(test)]
    pub(super) fn queue(&mut self, kind: u32, team_id: &str) {
        self.queue_through(kind, team_id, u32::MAX);
    }

    /// Trigger actions are ordered. Each explicit creation requests a distinct
    /// team, even if its members will only become available on a later tick.
    pub(super) fn queue_through(&mut self, kind: u32, team_id: &str, through: u32) {
        let key = normalize(team_id);
        if key.is_empty() || is_none(&key) {
            return;
        }
        match kind {
            ACT_CREATE_TEAM if self.teams.contains_key(&key) => self.enqueue_instance(key, None),
            ACT_DESTROY_TEAM => {
                // DestroyTeam targets the template across houses and only
                // affects earlier creations. Live groups and reservations
                // are released once the battle and script state are available.
                let before = self.waiting.len();
                self.waiting.retain(|intent| intent.key != key);
                for _ in self.waiting.len()..before {
                    self.record_team_outcome(&key, false);
                }
                // A later reinforcement can start immediately, before this
                // cancellation reaches the battle. Keep its script alive.
                if let Some((_, limit)) = self.cancels.iter_mut().find(|(name, _)| *name == key) {
                    *limit = through;
                } else {
                    self.cancels.push((key, through));
                }
            }
            _ => {}
        }
    }

    /// AI picks and periodic scans can both request the same type this pass.
    /// They share the quota and never enqueue a duplicate or undo a cancellation.
    fn queue_automatic(&mut self, key: String, scripted: &Teams) {
        self.queue_for_house(key, None, scripted);
    }

    fn queue_for_house(&mut self, key: String, owner: Option<usize>, scripted: &Teams) {
        let Some(spec) = self.teams.get(&key) else {
            return;
        };
        let slot = owner.unwrap_or(spec.house_slot);
        if self.cancels.iter().any(|(name, _)| *name == key)
            || self
                .waiting
                .iter()
                .any(|q| q.key == key && q.owner.unwrap_or(spec.house_slot) == slot)
            || !self.has_automatic_capacity(&key, spec, scripted, slot)
        {
            return;
        }
        self.enqueue_instance(key, owner);
    }

    fn enqueue_instance(&mut self, key: String, owner: Option<usize>) {
        let born = self.next_born_seq();
        self.waiting.push_back(Creation { key, owner, born });
    }

    fn next_born_seq(&mut self) -> u32 {
        self.born_seq = self.born_seq.saturating_add(1);
        if self.born_seq == 0 {
            self.born_seq = 1;
        }
        self.born_seq
    }

    /// Make a completed factory product available before the next roster pass.
    pub(super) fn delivered(&mut self, id: u32, type_idx: u32) {
        self.unit_types.insert(id, type_idx);
    }

    /// Refresh unit type names. Only resolve IDs not already cached.
    /// Limbo passengers stay cached while they are alive.
    pub(super) fn observe<'a>(
        &mut self,
        battle: &Battle,
        resolve: impl Fn(u32) -> Option<(&'a str, bool)>,
    ) {
        self.scratch_ids.clear();
        for unit in battle.units() {
            if unit.hp > 0 {
                self.scratch_ids.push(unit.id);
            }
        }
        for (_, unit) in battle.passengers() {
            if unit.hp > 0 {
                self.scratch_ids.push(unit.id);
            }
        }
        self.scratch_ids.sort_unstable();
        self.scratch_ids.dedup();
        self.unit_types
            // A lost reservation still needs its type to restore the missing
            // task-force slot in prune_lost before the next recruitment pass.
            .retain(|id, _| {
                self.scratch_ids.binary_search(id).is_ok() || self.reserved.contains_key(id)
            });
        for i in 0..self.scratch_ids.len() {
            let id = self.scratch_ids[i];
            if self.unit_types.contains_key(&id) {
                continue;
            }
            let Some((name, _)) = resolve(id) else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() || is_none(name) {
                continue;
            }
            if let Some(idx) = self.intern_type(name) {
                self.unit_types.insert(id, idx);
            }
        }
    }

    pub(super) fn claim_air_member(&mut self, id: u32) {
        self.air_claims.insert(id, AirClaim::Assigned);
    }

    pub(super) fn take_air_member(&mut self, id: u32) -> bool {
        self.air_claims.remove(&id) == Some(AirClaim::Assigned)
    }

    pub(super) fn detach(&mut self, ids: &[u32]) {
        for &id in ids {
            if let Some(claim) = self.air_claims.get_mut(&id) {
                *claim = AirClaim::Detached;
            }
            let Some(req_idx) = self.reserved.remove(&id) else {
                continue;
            };
            if let Some(req) = self.requests.get_mut(req_idx) {
                if let Some(pos) = req.pending.iter().position(|&u| u == id) {
                    req.pending.swap_remove(pos);
                }
                if let Some(&type_idx) = self.unit_types.get(&id) {
                    give_back_slot(&mut req.remaining, type_idx);
                }
            }
        }
        self.reindex_reserved();
    }

    #[cfg(test)]
    pub(super) fn run(
        &mut self,
        battle: &mut Battle,
        scripted: &mut Teams,
        owner_by_unit: &HashMap<u32, usize>,
        house_pop_index: &HashMap<String, usize>,
        under_construction: &[(u32, u32, u16)],
    ) {
        scripted.rebuild_active_counts(battle);
        self.refresh_house_order(house_pop_index);
        self.run_after_house_order(
            battle,
            scripted,
            owner_by_unit,
            house_pop_index,
            under_construction,
        );
    }

    /// One recruit pass. The caller has refreshed the house order and the active
    /// TeamType counts of this step.
    pub(super) fn run_after_house_order(
        &mut self,
        battle: &mut Battle,
        scripted: &mut Teams,
        owner_by_unit: &HashMap<u32, usize>,
        house_pop_index: &HashMap<String, usize>,
        under_construction: &[(u32, u32, u16)],
    ) {
        self.feed_ai_type_counts(owner_by_unit, house_pop_index);
        self.run_house_ai(battle, scripted);
        self.run_autocreate(battle.tick_count(), scripted);
        self.apply_cancels(battle, scripted);
        self.prune_lost(battle, owner_by_unit);
        for &(group, team) in &scripted.losses {
            let key = &scripted.team_order()[team as usize];
            let Some(spec) = self.teams.get(key).filter(|t| t.reinforce) else {
                continue;
            };
            if !scripted.group_alive(group)
                || self.requests.iter().any(
                    |r| matches!(r.mode,Mode::Augment{group:g}|Mode::Replace{group:g} if g==group),
                )
            {
                continue;
            }
            self.requests.push(Request {
                team_key: key.clone(),
                owner: scripted.recruit_owner(group).unwrap_or(spec.house_slot),
                pending: Vec::new(),
                remaining: remaining_from_task_force(&spec.task_force),
                mode: Mode::Replace { group },
                born_seq: group,
            });
        }
        self.under_scratch.clear();
        if !self.requests.is_empty() || !self.waiting.is_empty() {
            self.index_candidates(battle, owner_by_unit);
            // Give earlier incomplete instances first claim on newly available units.
            self.progress_requests(battle, scripted);
            self.promote_waiting(battle, scripted);
        }
        self.rebuild_production_rows(battle, scripted, under_construction);
    }

    /// Replay campaign-control flags after the recruiter is rebuilt (`with_rules`).
    pub(super) fn resync_from_acts(
        &mut self,
        acts: &actions::State,
        player_keys: &HashSet<String>,
        ally_keys: &HashSet<String>,
    ) {
        for (house, &on) in &acts.ai_triggers {
            self.set_ai_triggers(house, on);
        }
        for (house, &ratio) in &acts.ai_ratio {
            self.set_ai_ratio(house, ratio);
        }
        for (house, &ty) in &acts.preferred_target {
            self.set_preferred_target(house, ty);
        }
        for house in &acts.production {
            self.set_production(house, true);
        }
        for (house, &on) in &acts.autocreate {
            self.set_autocreate(house, on);
        }
        for (a, b) in &acts.alliances {
            self.make_ally(a, b);
        }
        for p in player_keys {
            for a in ally_keys {
                self.make_ally(p, a);
            }
        }
    }

    /// Population slots are append-only for the lifetime of a mission. A late
    /// owner registration can add a name, but cannot reassign an existing one.
    pub(super) fn refresh_house_order(&mut self, house_pop_index: &HashMap<String, usize>) {
        if self.bound_names == house_pop_index.len() {
            return;
        }
        self.bound_names = house_pop_index.len();
        // Prefer the declared house over a country alias for the same slot.
        // Sort borrowed names so the result is independent of hash iteration.
        let mut names: Vec<_> = house_pop_index
            .iter()
            .map(|(key, &slot)| (slot, !self.ai.is_declared_house(key), key))
            .collect();
        names.sort_unstable();
        names.dedup_by_key(|row| row.0);
        self.house_order.clear();
        self.house_slots.clear();
        for (slot, _, key) in names {
            self.house_slots.push(slot);
            self.house_order.push(key.clone());
        }
        for spec in self.teams.values_mut() {
            spec.house_slot = house_pop_index
                .get(&spec.house)
                .copied()
                .unwrap_or(usize::MAX);
        }
    }

    fn feed_ai_type_counts(
        &mut self,
        owner_by_unit: &HashMap<u32, usize>,
        _house_pop_index: &HashMap<String, usize>,
    ) {
        // One pass over living typed units → (slot, type_idx) counts; no string keys.
        self.type_count_scratch.clear();
        for (&id, &type_idx) in &self.unit_types {
            let Some(&slot) = owner_by_unit.get(&id) else {
                continue;
            };
            *self.type_count_scratch.entry((slot, type_idx)).or_insert(0) += 1;
        }
        self.ai.clear_type_counts();
        for (&(slot, type_idx), &count) in &self.type_count_scratch {
            self.ai.note_type_count(slot as u32, type_idx, count);
        }
    }

    fn run_house_ai(&mut self, battle: &mut Battle, scripted: &mut Teams) {
        // One-pass merge over live groups, requests and waiting intents.
        // Numeric indices only — no per-entry team_key clone into scratch.
        let max_slot = self.house_slots.iter().copied().max().unwrap_or(0);
        let n_slots = max_slot.saturating_add(1);
        if self.team_total_scratch.len() < n_slots {
            self.team_total_scratch.resize(n_slots, 0);
            self.team_defense_scratch.resize(n_slots, 0);
        } else {
            for v in &mut self.team_total_scratch[..n_slots] {
                *v = 0;
            }
            for v in &mut self.team_defense_scratch[..n_slots] {
                *v = 0;
            }
        }
        self.ai.clear_team_reserved();
        self.ai.clear_forced_defense_full();

        // Account by instance, since active groups with the same TeamType
        // can belong to different houses. Augment and replacement requests
        // already have a live group and must not consume another slot.
        for (key, owner) in scripted.active_teams() {
            let Some((slot, defense)) = self.team_owner_defense(key, owner) else {
                continue;
            };
            self.apply_count_to_slot(slot, defense, 1, n_slots);
            self.ai.add_team_reserved(key, slot);
        }
        for i in 0..self.requests.len() {
            let req = &self.requests[i];
            if req.mode != Mode::Forming {
                continue;
            }
            let Some(spec) = self.teams.get(&req.team_key) else {
                continue;
            };
            self.ai.add_team_reserved(&req.team_key, req.owner);
            self.apply_count_to_slot(req.owner, spec.base_defense, 1, n_slots);
        }
        for i in 0..self.waiting.len() {
            let q = &self.waiting[i];
            let Some(spec) = self.teams.get(&q.key) else {
                continue;
            };
            let slot = q.owner.unwrap_or(spec.house_slot);
            self.ai.add_team_reserved(&q.key, slot);
            self.apply_count_to_slot(slot, spec.base_defense, 1, n_slots);
        }

        for (i, house) in self.house_order.iter().enumerate() {
            let slot = self.house_slots[i];
            let mut obs = self.ai.obs_snapshot(house);
            obs.team_total = self.team_total_scratch.get(slot).copied().unwrap_or(0);
            obs.team_defense = self.team_defense_scratch.get(slot).copied().unwrap_or(0);
            self.ai.observe_house(house, obs);
        }

        // TotalAITeamCap overflow: drop oldest defense team, free one slot, force defense_full.
        let total_cap = self.ai.total_team_cap();
        let n_houses = self.house_order.len();
        for i in 0..n_houses {
            let slot = self.house_slots[i];
            let total = self.team_total_scratch.get(slot).copied().unwrap_or(0);
            let defense = self.team_defense_scratch.get(slot).copied().unwrap_or(0);
            if total < total_cap || defense < total / 2 {
                continue;
            }
            let house = self.house_order[i].clone();
            if !self.remove_oldest_defense_team(&house, scripted, battle) {
                continue;
            }
            if slot < n_slots {
                self.team_total_scratch[slot] = self.team_total_scratch[slot].saturating_sub(1);
                self.team_defense_scratch[slot] = self.team_defense_scratch[slot].saturating_sub(1);
            }
            self.ai.force_defense_full(&house);
            let mut obs = self.ai.obs_snapshot(&house);
            obs.team_total = self.team_total_scratch.get(slot).copied().unwrap_or(0);
            obs.team_defense = self.team_defense_scratch.get(slot).copied().unwrap_or(0);
            self.ai.observe_house(&house, obs);
        }

        let frame = battle.tick_count().saturating_sub(1);
        // Pick into reusable last_picks via clear+extend (no intermediate Vec clone).
        // Weighted select consumes RNG in house_order sequence — unchanged.
        self.last_picks.clear();
        self.last_picks.extend_from_slice(self.ai.pick(
            battle,
            frame,
            &self.house_order,
            &self.house_slots,
        ));
        // Index + clone team_id so queue can mutably borrow self without holding last_picks.
        for i in 0..self.last_picks.len() {
            let team_id = self.last_picks[i].team_id.clone();
            let slot = self.last_picks[i].owner;
            self.queue_for_house(team_id, Some(slot), scripted);
        }
    }

    fn team_owner_defense(&self, team: &str, owner: Option<usize>) -> Option<(usize, bool)> {
        if let Some(spec) = self.teams.get(team) {
            return Some((owner.unwrap_or(spec.house_slot), spec.base_defense));
        }
        let (house, defense) = self.ai.team_house_defense(team)?;
        Some((owner.unwrap_or_else(|| self.slot_of_house(house)), defense))
    }

    fn apply_count_to_slot(&mut self, slot: usize, defense: bool, count: u32, n_slots: usize) {
        if slot != usize::MAX && slot < n_slots {
            self.team_total_scratch[slot] = self.team_total_scratch[slot].saturating_add(count);
            if defense {
                self.team_defense_scratch[slot] =
                    self.team_defense_scratch[slot].saturating_add(count);
            }
        }
    }

    fn slot_of_house(&self, house: &str) -> usize {
        if let Some(i) = self.house_order.iter().position(|h| h == house) {
            return self.house_slots[i];
        }
        let key = normalize(house);
        self.house_order
            .iter()
            .position(|h| h == &key)
            .map(|i| self.house_slots[i])
            .unwrap_or(usize::MAX)
    }

    /// Drop the oldest IsBaseDefense team for `house` (pending or live).
    /// Pending removals record a failure weight; live release uses Success latch.
    fn remove_oldest_defense_team(
        &mut self,
        house: &str,
        scripted: &mut Teams,
        battle: &mut Battle,
    ) -> bool {
        let slot = self.slot_of_house(house);
        let mut best_pending: Option<(u32, PendingKind, usize, String)> = None;
        for (i, req) in self.requests.iter().enumerate() {
            if !matches!(req.mode, Mode::Forming) {
                continue;
            }
            let Some(spec) = self.teams.get(&req.team_key) else {
                continue;
            };
            if !spec.base_defense || req.owner != slot {
                continue;
            }
            let cand = (req.born_seq, PendingKind::Request, i, req.team_key.clone());
            best_pending = Some(match best_pending {
                Some(prev) if prev.0 <= cand.0 => prev,
                _ => cand,
            });
        }
        for (i, q) in self.waiting.iter().enumerate() {
            let Some(spec) = self.teams.get(&q.key) else {
                continue;
            };
            if !spec.base_defense || q.owner.unwrap_or(spec.house_slot) != slot {
                continue;
            }
            if best_pending.as_ref().is_none_or(|best| q.born < best.0) {
                best_pending = Some((q.born, PendingKind::Waiting, i, q.key.clone()));
            }
        }
        let active_info = scripted
            .oldest_live_group(|team, owner| {
                self.team_owner_defense(team, owner) == Some((slot, true))
            })
            .map(|(gid, born, team)| (gid, born, team.to_string()));

        match (active_info, best_pending) {
            (Some((gid, born_a, team)), Some((born_p, kind, idx, pteam))) => {
                if born_a <= born_p {
                    self.finish_defense_evict_active(gid, &team, slot, scripted, battle)
                } else {
                    self.finish_defense_evict_pending(kind, idx, &pteam, slot)
                }
            }
            (Some((gid, _, team)), None) => {
                self.finish_defense_evict_active(gid, &team, slot, scripted, battle)
            }
            (None, Some((_, kind, idx, pteam))) => {
                self.finish_defense_evict_pending(kind, idx, &pteam, slot)
            }
            (None, None) => false,
        }
    }

    fn finish_defense_evict_active(
        &mut self,
        gid: u32,
        team: &str,
        slot: usize,
        scripted: &mut Teams,
        battle: &mut Battle,
    ) -> bool {
        if !scripted.release_group(gid, battle) {
            return false;
        }
        self.ai.sub_team_reserved(team, slot);
        true
    }

    fn finish_defense_evict_pending(
        &mut self,
        kind: PendingKind,
        idx: usize,
        team: &str,
        slot: usize,
    ) -> bool {
        match kind {
            PendingKind::Waiting => {
                if idx >= self.waiting.len() {
                    return false;
                }
                self.waiting.remove(idx);
            }
            PendingKind::Request => {
                if idx >= self.requests.len() {
                    return false;
                }
                self.remove_request(idx);
            }
        }
        self.ai.sub_team_reserved(team, slot);
        self.record_team_outcome(team, false);
        true
    }

    /// Rebuild missing TaskForce slots for houses with production latch on.
    /// Count vacancies in house and request order after this visit's attachments.
    fn rebuild_production_rows(
        &mut self,
        battle: &Battle,
        scripted: &Teams,
        under_construction: &[(u32, u32, u16)],
    ) {
        self.production_rows.clear();
        let n_houses = self.house_order.len();
        for hi in 0..n_houses {
            let house = self.house_order[hi].as_str();
            let house_slot = self.house_slots[hi] as u32;
            if !self.ai.production_active(house) {
                continue;
            }
            let want_slot = self.house_slots[hi];
            let n_req = self.requests.len();
            for ri in 0..n_req {
                if self.requests[ri].owner != want_slot {
                    continue;
                }
                for &(type_idx, c) in &self.requests[ri].remaining {
                    if c == 0 {
                        continue;
                    }
                    match self.production_rows.last_mut() {
                        Some((s, t, n)) if *s == house_slot && *t == type_idx => {
                            *n = n.saturating_add(c);
                        }
                        _ => self.production_rows.push((house_slot, type_idx, c)),
                    }
                }
            }
        }
        // A team visits only one member per entry. Spare units can cover
        // later visits already. Consume each requested bucket once, keeping
        // its allocation for the next roster pass, even for non-adjacent rows.
        for &(house, kind, _) in &self.production_rows {
            let Some(ids) = self.candidates.get_mut(&(house as usize, kind)) else {
                continue;
            };
            let free = ids
                .drain(..)
                .filter(|&id| {
                    !self.reserved.contains_key(&id)
                        && scripted.spare_for_production(id)
                        && battle
                            .inventory_mission(id)
                            .is_some_and(|m| self.blocked_missions & (1 << m as u32) == 0)
                })
                .count();
            if free > 0 {
                let slot = self.under_scratch.entry((house, kind)).or_default();
                *slot = slot.saturating_add(u16::try_from(free).unwrap_or(u16::MAX));
            }
        }
        // Production and delivery use the same house and product keys.
        for &(house_slot, type_idx, c) in under_construction {
            if c == 0 {
                continue;
            }
            let slot = self
                .under_scratch
                .entry((house_slot, type_idx))
                .or_insert(0);
            *slot = slot.saturating_add(c);
        }
        if !self.under_scratch.is_empty() {
            // Priority belongs to the oldest request for a product, even
            // when some of its total demand is already covered. Keep that
            // row until the last unit is accounted for.
            for (house, kind, count) in self.production_rows.iter_mut().rev() {
                if let Some(supply) = self.under_scratch.get_mut(&(*house, *kind)) {
                    let take = (*supply).min(*count);
                    *supply -= take;
                    *count -= take;
                }
            }
            self.production_rows.retain(|&(_, _, count)| count > 0);
        }
    }

    /// Action 13 houses: every 90 ticks queue Autocreate=yes TeamTypes (recruit path).
    fn run_autocreate(&mut self, tick: u32, scripted: &Teams) {
        if tick == self.last_autocreate || tick % 90 != 0 {
            return;
        }
        self.last_autocreate = tick;
        self.scratch_queue.clear();
        for (team_key, spec) in &self.teams {
            if !spec.autocreate {
                continue;
            }
            if !self.ai.autocreate_active(&spec.house) {
                continue;
            }
            self.scratch_queue.push(team_key.clone());
        }
        self.scratch_queue.sort();
        let mut queued = std::mem::take(&mut self.scratch_queue);
        for team_key in queued.drain(..) {
            self.queue_automatic(team_key, scripted);
        }
        self.scratch_queue = queued;
    }

    fn apply_cancels(&mut self, battle: &mut Battle, scripted: &mut Teams) {
        if self.cancels.is_empty() {
            return;
        }
        let mut cancels = std::mem::take(&mut self.cancels);
        for (team_key, through) in cancels.drain(..) {
            // Live groups, including those receiving more members, report once
            // through release_team. Only independent forming teams remain.
            let mut pending_n = 0;
            self.scratch_ids.clear();
            for (idx, req) in self.requests.iter().enumerate() {
                if req.team_key == team_key {
                    if req.mode == Mode::Forming {
                        pending_n += 1;
                    }
                    self.scratch_ids.push(idx as u32);
                }
            }
            self.scratch_ids.sort_unstable();
            while let Some(idx) = self.scratch_ids.pop() {
                self.remove_request(idx as usize);
            }
            scripted.release_team_through(&team_key, through, battle);
            for _ in 0..pending_n {
                self.record_team_outcome(&team_key, false);
            }
        }
        self.cancels = cancels;
    }

    fn prune_lost(&mut self, battle: &Battle, owner_by_unit: &HashMap<u32, usize>) {
        if self.reserved.is_empty() {
            return;
        }
        self.scratch_ids.clear();
        for (&id, &req_idx) in &self.reserved {
            // Limbo cargo leaves the roster but remains a living Team member.
            // Death and player/house takeover still release the slot.
            if !recruit_member_alive(battle, id) {
                self.scratch_ids.push(id);
                continue;
            }
            let Some(req) = self.requests.get(req_idx) else {
                self.scratch_ids.push(id);
                continue;
            };
            if battle
                .mission_house(id)
                .map(|slot| slot as usize)
                .or_else(|| owner_by_unit.get(&id).copied())
                != Some(req.owner)
            {
                self.scratch_ids.push(id);
            }
        }
        if self.scratch_ids.is_empty() {
            return;
        }
        let lost = std::mem::take(&mut self.scratch_ids);
        self.detach(&lost);
        self.scratch_ids = lost;
    }

    fn promote_waiting(&mut self, battle: &Battle, scripted: &mut Teams) {
        while let Some(Creation {
            key: team_key,
            owner,
            born: born_front,
        }) = self.waiting.pop_front()
        {
            let Some(spec) = self.teams.get(&team_key) else {
                continue;
            };
            let house_slot = owner.unwrap_or(spec.house_slot);
            if house_slot == usize::MAX {
                continue;
            }
            let full = spec.full;
            let mut remaining = remaining_from_task_force(&spec.task_force);
            // Take the reusable buffer so pick_candidates(&self, out) is disjoint.
            let mut picks = std::mem::take(&mut self.scratch_picks);
            let mut ranked = std::mem::take(&mut self.scratch_ranked);
            picks.clear();
            self.pick_candidates(
                battle,
                scripted,
                house_slot,
                (&team_key, spec, Mode::Forming),
                (&remaining, &[]),
                (&mut picks, &mut ranked),
            );
            self.scratch_ranked = ranked;
            apply_picks_to_remaining(&mut remaining, &picks, &self.unit_types);
            let complete = remaining.iter().all(|&(_, c)| c == 0);
            let can_start_now = complete || (!full && !picks.is_empty());

            if can_start_now {
                if picks.is_empty() {
                    self.scratch_picks = picks;
                    continue;
                }
                let side = side_of_first(battle, &picks);
                let born = if born_front == 0 {
                    self.next_born_seq()
                } else {
                    born_front
                };
                let group = scripted.start_recruited(&team_key, side, born, house_slot);
                for &id in &picks {
                    scripted.attach(group, id);
                }
                scripted.set_assembly(group, complete);
                let keep_augment = !complete && group != 0;
                if keep_augment {
                    self.requests.push(Request {
                        team_key,
                        owner: house_slot,
                        pending: Vec::new(),
                        remaining,
                        mode: Mode::Augment { group },
                        born_seq: born,
                    });
                }
                picks.clear();
                self.scratch_picks = picks;
                continue;
            }

            // Admission is final. Reserve partial picks for this instance
            // without blocking unrelated teams queued behind it.
            let req_idx = self.requests.len();
            // Copy ids into the request so scratch_picks keeps its capacity.
            let mut pending = Vec::with_capacity(picks.len());
            pending.extend_from_slice(&picks);
            for &id in &pending {
                self.reserved.insert(id, req_idx);
            }
            let born = if born_front == 0 {
                self.next_born_seq()
            } else {
                born_front
            };
            self.requests.push(Request {
                team_key,
                owner: house_slot,
                pending,
                remaining,
                mode: Mode::Forming,
                born_seq: born,
            });
            picks.clear();
            self.scratch_picks = picks;
        }
    }

    fn progress_requests(&mut self, battle: &mut Battle, scripted: &mut Teams) {
        let mut idx = 0usize;
        while idx < self.requests.len() {
            let Some(spec) = self.teams.get(&self.requests[idx].team_key) else {
                self.remove_request(idx);
                continue;
            };
            let house_slot = self.requests[idx].owner;
            if self.house_slots.binary_search(&house_slot).is_err() {
                self.remove_request(idx);
                continue;
            }
            let full = spec.full;
            if let Mode::Augment { group } | Mode::Replace { group } = self.requests[idx].mode {
                if !scripted.group_alive(group) {
                    self.remove_request(idx);
                    continue;
                }
                let remaining = &mut self.requests[idx].remaining;
                for (kind, count) in remaining.iter_mut() {
                    *count = spec
                        .task_force
                        .iter()
                        .filter(|e| e.type_idx == *kind)
                        .fold(0u16, |n, e| n.saturating_add(e.count));
                }
                apply_picks_to_remaining(
                    remaining,
                    scripted.forming_members(group),
                    &self.unit_types,
                );
            }
            // Take the reusable buffer so pick_candidates(&self, out) is disjoint.
            let mut picks = std::mem::take(&mut self.scratch_picks);
            let mut ranked = std::mem::take(&mut self.scratch_ranked);
            picks.clear();
            self.pick_candidates(
                battle,
                scripted,
                house_slot,
                (&self.requests[idx].team_key, spec, self.requests[idx].mode),
                (&self.requests[idx].remaining, &self.requests[idx].pending),
                (&mut picks, &mut ranked),
            );
            self.scratch_ranked = ranked;
            for &id in &picks {
                let Some(&type_idx) = self.unit_types.get(&id) else {
                    continue;
                };
                if !take_slot(&mut self.requests[idx].remaining, type_idx) {
                    continue;
                }
                self.reserved.insert(id, idx);
                self.requests[idx].pending.push(id);
            }
            picks.clear();
            self.scratch_picks = picks;

            let complete = self.requests[idx].remaining.iter().all(|&(_, c)| c == 0);
            let has_members = !self.requests[idx].pending.is_empty();
            let mode = self.requests[idx].mode;

            match mode {
                Mode::Forming => {
                    let start_now = complete || (has_members && !full);
                    if !start_now || !has_members {
                        idx = idx.saturating_add(1);
                        continue;
                    }
                    let members = std::mem::take(&mut self.requests[idx].pending);
                    for &id in &members {
                        self.reserved.remove(&id);
                    }
                    let side = side_of_first(battle, &members);
                    let born = self.requests[idx].born_seq;
                    let born = if born == 0 {
                        self.next_born_seq()
                    } else {
                        born
                    };
                    let group = scripted.start_recruited(
                        &self.requests[idx].team_key,
                        side,
                        born,
                        house_slot,
                    );
                    for &id in &members {
                        scripted.attach(group, id);
                    }
                    scripted.set_assembly(group, complete);
                    let keep_augment = !complete && group != 0;
                    if keep_augment {
                        self.requests[idx].mode = Mode::Augment { group };
                        self.requests[idx].born_seq = born;
                        idx = idx.saturating_add(1);
                    } else {
                        self.remove_request(idx);
                    }
                }
                Mode::Replace { group } => {
                    let members = std::mem::take(&mut self.requests[idx].pending);
                    let desired = spec.task_force.iter().map(|e| usize::from(e.count)).sum();
                    for &id in &members {
                        self.reserved.remove(&id);
                        scripted.join_line(group, id, battle, true);
                    }
                    let hold = crate::battle::under_strength(
                        scripted.forming_members(group).len(),
                        desired,
                    );
                    scripted.hold_for_replacements(group, battle, hold, complete);
                    if complete {
                        self.remove_request(idx);
                    } else {
                        idx += 1;
                    }
                }
                Mode::Augment { group } => {
                    if group == 0 || !scripted.group_alive(group) {
                        self.remove_request(idx);
                        continue;
                    }
                    let members = std::mem::take(&mut self.requests[idx].pending);
                    for &id in &members {
                        self.reserved.remove(&id);
                        scripted.attach(group, id);
                    }
                    scripted.set_assembly(group, complete);
                    if complete {
                        self.remove_request(idx);
                    } else {
                        idx = idx.saturating_add(1);
                    }
                }
            }
        }
    }

    fn index_candidates(&mut self, battle: &Battle, owners: &HashMap<u32, usize>) {
        for ids in self.candidates.values_mut() {
            ids.clear();
        }
        for (index, unit) in battle.units().iter().enumerate() {
            if unit.hp <= 0 || unit.kind == KIND_BASE || unit.in_parasite_limbo() {
                continue;
            }
            let Some(&kind) = self.unit_types.get(&unit.id) else {
                continue;
            };
            // Population keeps the permanent owner while a controller has
            // the unit. Team orders always belong to the current house.
            let Some(owner) = battle
                .mission_house_at(index)
                .map(|slot| slot as usize)
                .or_else(|| owners.get(&unit.id).copied())
            else {
                continue;
            };
            // The job has left the queue, but the factory still owns the
            // exit manoeuvre. Count it once against demand without offering
            // it to a team that could consume its orders inside the door.
            if battle.factory_delivering(index) {
                let count = self.under_scratch.entry((owner as u32, kind)).or_default();
                *count = count.saturating_add(1);
                continue;
            }
            if !battle.is_carried(unit.id) && !self.air_claims.contains_key(&unit.id) {
                self.candidates
                    .entry((owner, kind))
                    .or_default()
                    .push(unit.id);
            }
        }
    }

    fn pick_candidates(
        &self,
        battle: &Battle,
        scripted: &Teams,
        house_slot: usize,
        team: (&str, &TeamSpec, Mode),
        slots: (&[(u32, u16)], &[u32]),
        buffers: (&mut Vec<u32>, &mut Vec<(u64, u32)>),
    ) {
        let (name, spec, mode) = team;
        let active = match mode {
            Mode::Forming => None,
            Mode::Augment { group } | Mode::Replace { group } => Some(group),
        };
        let (group, priority, unloading) = scripted.recruit_policy(name, active);
        let (remaining, pending) = slots;
        let (out, ranked) = buffers;
        let position = |id| battle.surface_position(id).map(|(p, _)| [p[0], p[1]]);
        let mut center = spec
            .origin
            .filter(|_| !matches!(mode, Mode::Replace { .. }))
            .or_else(|| {
                battle
                    .script_recruit_center(active.map_or(pending, |g| scripted.forming_members(g)))
            });

        // Slots of the same type are merged. Pending members are reserved.
        for &(kind, count) in remaining {
            if count == 0 {
                continue;
            }
            let Some(bucket) = self.candidates.get(&(house_slot, kind)) else {
                continue;
            };
            let aircraft = self.aircraft_types.contains(&kind);
            let eligible = |id: u32| {
                if self.reserved.contains_key(&id) {
                    return None;
                }
                let state = scripted.recruit_state(id, priority)?;
                let mismatch = state.group != group;
                if mismatch && group != -2 && !spec.recruiter {
                    return None;
                }
                if spec.autocreate {
                    if !state.automatic && !unloading && !aircraft {
                        return None;
                    }
                } else if !state.scripted {
                    return None;
                }
                // A delivered recruit already counts in the production census,
                // but the producer retains control until the exit is clear.
                if battle.awaiting_factory_exit(id) {
                    return None;
                }
                let mission = battle.recruit_mission(id, self.exclude_engaged)?;
                if self.blocked_missions & (1 << mission as u32) != 0 {
                    return None;
                }
                let penalty = if mismatch { OTHER_GROUP_COST } else { 0 };
                Some((position(id)?, penalty))
            };
            // Each deficient TaskForce entry has one recruitment opportunity per
            // team visit. Multiple entries for the same type share a bucket.
            let entries = spec
                .task_force
                .iter()
                .filter(|e| e.type_idx == kind)
                .count();
            let mut want = usize::from(count).min(entries);
            let mut first = None;
            if center.is_none() {
                // The simulation puts the centre of cell zero at (0, 0).
                // The world origin is half a cell before it on both axes.
                let Some((_, id, at)) = bucket
                    .iter()
                    .filter_map(|&id| {
                        let (at, penalty) = eligible(id)?;
                        Some((distance_squared(at, [-128, -128]) + penalty, id, at))
                    })
                    .min()
                else {
                    continue;
                };
                if battle.script_recruit_center(&[id]).is_some() {
                    center = Some(at);
                }
                first = Some(id);
                out.push(id);
                want -= 1;
            }
            if want == 0 {
                continue;
            }
            let at = center.unwrap_or([-128, -128]);
            let scores = bucket.iter().filter_map(|&id| {
                if Some(id) == first {
                    return None;
                }
                let (point, penalty) = eligible(id)?;
                Some((distance_squared(point, at) + penalty, id))
            });
            if want == 1 {
                if let Some((_, id)) = scores.min() {
                    out.push(id);
                }
                continue;
            }
            ranked.clear();
            ranked.extend(scores);
            let take = want.min(ranked.len());
            if take == 0 {
                continue;
            }
            if take < ranked.len() {
                ranked.select_nth_unstable(take - 1);
            }
            // The first slot can anchor a blocked rally. Keep task order
            // across slots and deterministic distance/id order within one.
            ranked[..take].sort_unstable();
            out.extend(ranked[..take].iter().map(|&(_, id)| id));
        }
    }

    fn has_automatic_capacity(
        &self,
        team_key: &str,
        spec: &TeamSpec,
        scripted: &Teams,
        slot: usize,
    ) -> bool {
        if spec.max < 0 {
            return true;
        }
        let active = scripted.active_count(team_key);
        let forming = self
            .requests
            .iter()
            .filter(|r| r.mode == Mode::Forming && r.owner == slot && r.team_key == team_key)
            .count();
        let cap = spec.max as usize;
        if forming >= cap {
            return false;
        }
        if active < cap - forming {
            return true;
        }
        // A shared template can reach the global count in other houses.
        // The per-house tally includes forming requests and script groups.
        self.ai.reserved(team_key, slot) < spec.max as u32
    }

    fn remove_request(&mut self, idx: usize) {
        if idx >= self.requests.len() {
            return;
        }
        let removed = self.requests.remove(idx);
        for id in removed.pending {
            self.reserved.remove(&id);
        }
        self.reindex_reserved();
    }

    fn reindex_reserved(&mut self) {
        self.reserved.clear();
        for (idx, req) in self.requests.iter().enumerate() {
            for &id in &req.pending {
                self.reserved.insert(id, idx);
            }
        }
    }

    pub(super) fn intern_type(&mut self, name: &str) -> Option<u32> {
        let key = normalize(name);
        if key.is_empty() {
            return None;
        }
        if let Some(&idx) = self.type_index.get(&key) {
            return Some(idx);
        }
        let idx = u32::try_from(self.type_index.len()).ok()?;
        self.type_names.push(key.clone());
        self.type_index.insert(key, idx);
        Some(idx)
    }
}

fn distance_squared(a: [i32; 2], b: [i32; 2]) -> u64 {
    let dx = u64::from(a[0].abs_diff(b[0]));
    let dy = u64::from(a[1].abs_diff(b[1]));
    dx * dx + dy * dy
}

fn remaining_from_task_force(entries: &[TaskEntry]) -> Vec<(u32, u16)> {
    let mut out: Vec<(u32, u16)> = Vec::new();
    for e in entries {
        if let Some(slot) = out.iter_mut().find(|(t, _)| *t == e.type_idx) {
            slot.1 = slot.1.saturating_add(e.count);
        } else {
            out.push((e.type_idx, e.count));
        }
    }
    out
}

fn apply_picks_to_remaining(
    remaining: &mut [(u32, u16)],
    picks: &[u32],
    unit_types: &HashMap<u32, u32>,
) {
    for &id in picks {
        if let Some(&type_idx) = unit_types.get(&id) {
            let _ = take_slot(remaining, type_idx);
        }
    }
}

fn take_slot(remaining: &mut [(u32, u16)], type_idx: u32) -> bool {
    if let Some(slot) = remaining.iter_mut().find(|(t, c)| *t == type_idx && *c > 0) {
        slot.1 = slot.1.saturating_sub(1);
        true
    } else {
        false
    }
}

fn give_back_slot(remaining: &mut Vec<(u32, u16)>, type_idx: u32) {
    if let Some(slot) = remaining.iter_mut().find(|(t, _)| *t == type_idx) {
        slot.1 = slot.1.saturating_add(1);
    } else {
        remaining.push((type_idx, 1));
    }
}

fn side_of_first(battle: &Battle, ids: &[u32]) -> u8 {
    for &id in ids {
        if let Ok(i) = battle.units().binary_search_by_key(&id, |u| u.id) {
            let u = &battle.units()[i];
            if u.hp > 0 {
                return u.side;
            }
        }
        if let Some((_, u)) = battle.passengers().find(|(_, u)| u.id == id)
            && u.hp > 0
        {
            return u.side;
        }
    }
    1
}

/// On-map or limbo passenger with hp > 0. Boarding alone is not loss.
fn recruit_member_alive(battle: &Battle, id: u32) -> bool {
    if let Ok(i) = battle.units().binary_search_by_key(&id, |u| u.id) {
        return battle.units()[i].hp > 0;
    }
    battle.passengers().any(|(_, u)| u.id == id && u.hp > 0)
}

fn read_task_force(
    index: &SectionIndex<'_>,
    id: &str,
    type_index: &mut HashMap<String, u32>,
    type_names: &mut Vec<String>,
) -> Option<Vec<TaskEntry>> {
    let entries = index.get(id)?;
    let mut out = Vec::new();
    // Sparse keys must not require walking up to the largest authored index.
    let mut slots = std::collections::BTreeMap::new();
    for (key, value) in entries {
        if let Ok(slot) = key.trim().parse::<u32>() {
            slots.entry(slot).or_insert(value.as_str());
        }
    }
    for raw in slots.into_values() {
        let mut parts = raw.splitn(2, ',');
        let count = parse_i32(parts.next().unwrap_or(""))?;
        if count <= 0 {
            continue;
        }
        let type_id = parts.next().unwrap_or("").trim();
        if type_id.is_empty() || is_none(type_id) {
            continue;
        }
        let key = normalize(type_id);
        let type_idx = if let Some(&idx) = type_index.get(&key) {
            idx
        } else {
            let idx = u32::try_from(type_index.len()).ok()?;
            type_names.push(key.clone());
            type_index.insert(key, idx);
            idx
        };
        let count = (count as i64).min(i64::from(u16::MAX)) as u16;
        out.push(TaskEntry { type_idx, count });
    }
    if out.is_empty() { None } else { Some(out) }
}

struct SectionIndex<'a> {
    map: HashMap<String, &'a [(String, String)]>,
}

impl<'a> SectionIndex<'a> {
    fn new(sections: &'a Sections) -> Self {
        let mut map = HashMap::new();
        for (name, entries) in sections {
            map.insert(normalize(name), entries.as_slice());
        }
        Self { map }
    }

    fn last(&self, normalized: &str, field: &str) -> Option<&'a str> {
        self.map
            .get(normalized)?
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(field))
            .map(|(_, value)| value.as_str())
    }

    fn get(&self, name: &str) -> Option<&'a [(String, String)]> {
        self.map.get(&normalize(name)).copied()
    }
}

fn entry<'a>(entries: &'a [(String, String)], key: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

fn normalize(s: &str) -> String {
    s.trim().to_ascii_uppercase()
}

fn is_none(s: &str) -> bool {
    s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("<none>")
}

fn parse_bool_flag(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    matches!(t.as_bytes()[0].to_ascii_uppercase(), b'1' | b'T' | b'Y')
}

fn parse_i32(s: &str) -> Option<i32> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<i32>().ok()
}

#[cfg(test)]
mod tests;
