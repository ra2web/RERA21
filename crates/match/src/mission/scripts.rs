//! Bounded deterministic TeamType script interpreter for campaign missions.
//! Parses TeamTypes → Script → ScriptTypes / Waypoints; drives Battle via
//! campaign-only script orders. Group `0` means no script.

mod objectives;
mod orders;
mod powers;
mod rally;

pub(super) use orders::facility_mark as orders_facility_mark;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rera21_sim::battle::{
    Battle, CampaignEvent, HelpOrder, Holder, KIND_BASE, KIND_INFANTRY, KIND_TANK, SIDE_ALLY,
    SIDE_ENEMY, SIDE_PLAYER, ScriptTarget, TICKS_PER_SECOND,
};

const MAX_SCRIPT_SLOTS: usize = 50;
const MAX_STEPS_PER_TICK: u32 = 16;
/// Deploy (9) refusal wait for the non-aiTriggerDifficulty campaign path.
/// TODO(compat): when house aiTriggerDifficulty is visible here, lobby native uses 1 tick.
const DEPLOY_RETRY_TICKS: u32 = 15;
const ATTACK_MISS_WAIT: u32 = 1;
/// Parameter of line 11 for a watch over the surroundings.
const MISSION_AREA_GUARD: i32 = 11;
/// Pause before looking again for a way into, or a shot at, the named building.
const ENGAGE_RETRY_TICKS: u32 = TICKS_PER_SECOND;
/// AssignMission refresh interval (native TeamClass ~15 ticks).
const ASSIGN_REFRESH_TICKS: u32 = TICKS_PER_SECOND;

const ACT_ATTACK: u32 = 0;
const ACT_ATTACK_WAYPOINT: u32 = 1;
const ACT_MOVE_WAYPOINT: u32 = 3;
const ACT_GUARD: u32 = 5;
const ACT_JUMP: u32 = 6;
const ACT_UNLOAD: u32 = 8;
const ACT_DEPLOY: u32 = 9;
const ACT_FOLLOW_FRIENDLIES: u32 = 10;
const ACT_ASSIGN_MISSION: u32 = 11;
const ACT_IDLE_ANIM: u32 = 13;
const ACT_LOAD: u32 = 14;
const ACT_PATROL: u32 = 16;
const ACT_CHANGE_SCRIPT: u32 = 17;
const ACT_CHANGE_TEAM: u32 = 18;
const ACT_PANIC: u32 = 19;
const ACT_CHANGE_HOUSE: u32 = 20;
const ACT_SCATTER: u32 = 21;
const ACT_MOVE_TO_SHROUD: u32 = 22;
const ACT_PLAY_SPEECH: u32 = 24;
const ACT_PLAY_SOUND: u32 = 25;
const ACT_BEGIN_PRODUCTION: u32 = powers::ACT_BEGIN_PRODUCTION;
const ACT_FIRE_SALE: u32 = 30;
const ACT_CENTER_VIEW: u32 = 34;
const ACT_DELETE_TEAM: u32 = 37;
const ACT_SET_LOCAL: u32 = 39;
const ACT_CLEAR_LOCAL: u32 = 40;
const ACT_UNPANIC: u32 = 41;
const ACT_FORCE_FACING: u32 = 42;
const ACT_WAIT_FULL: u32 = 43;
const ACT_TRUCK_UNLOAD: u32 = 44;
const ACT_TRUCK_LOAD: u32 = 45;
const ACT_ATTACK_ENEMY_BUILDING: u32 = 46;
const ACT_MOVE_ENEMY_BUILDING: u32 = 47;
const ACT_SCOUT: u32 = 48;
const ACT_SUCCESS: u32 = 49;
const ACT_FLASH: u32 = 50;
const ACT_PLAY_ANIM: u32 = 51;
const ACT_GATHER_ENEMY: u32 = 53;
const ACT_GATHER_BASE: u32 = 54;
const ACT_IRON_CURTAIN: u32 = powers::ACT_IRON_CURTAIN;
const ACT_CHRONO_ATTACK_BUILDING: u32 = powers::ACT_CHRONO_ATTACK_BUILDING;
const ACT_CHRONO_ATTACK: u32 = powers::ACT_CHRONO_ATTACK;
const ACT_MOVE_OWN_BUILDING: u32 = 58;
const ACT_ATTACK_BUILDING_WP: u32 = 59;
const ACT_ENTER_GRINDER: u32 = orders::ACT_ENTER_GRINDER;
const ACT_ENTER_TANK_BUNKER: u32 = orders::ACT_ENTER_TANK_BUNKER;
const ACT_ENTER_BIO_REACTOR: u32 = orders::ACT_ENTER_BIO_REACTOR;
const ACT_ENTER_BATTLE_BUNKER: u32 = orders::ACT_ENTER_BATTLE_BUNKER;
/// EnterNearestOccupiableBuilding — distinct from 60–63 facility enters.
const ACT_ENTER_NEAREST: u32 = 64;

/// Mission flash / cue / owner / House tables borrowed for one `tick_teams` pass.
/// House maps are Mission truth for the ScriptFx lifetime — no Teams-side copies.
pub(super) struct ScriptFx<'a> {
    pub owner_by_unit: &'a mut HashMap<u32, usize>,
    pub flashes: &'a mut super::flashes::Flashes,
    pub cues: &'a mut Vec<super::MissionCue>,
    pub cue_seq: &'a mut u32,
    pub tick: u32,
    pub house_by_id: &'a HashMap<i64, String>,
    pub house_pop_index: &'a HashMap<String, usize>,
    pub player_keys: &'a HashSet<String>,
    pub ally_keys: &'a HashSet<String>,
    /// Live vehicle types and bindings for deployment and cargo changes.
    pub deploy: Option<crate::battle::ScriptDeploy<'a>>,
    /// Live Support catalog for real IronCurtain / ChronoSphere team fires.
    pub support: Option<&'a mut crate::battle::support::Support>,
}

impl ScriptFx<'_> {
    fn push_camera_cue(&mut self, speed: i32, [x, y, _]: [i32; 3]) {
        // Snapshot the leader's feet once. Its reserved cell may be a stride ahead.
        let cell = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
        let offset = (x - cell.0 * 256, y - cell.1 * 256);
        self.push_cue(48, speed.to_string(), Some(cell), offset);
    }

    fn push_cue(
        &mut self,
        kind: u32,
        value: String,
        cell: Option<(i32, i32)>,
        camera_offset: (i32, i32),
    ) {
        *self.cue_seq = self.cue_seq.saturating_add(1);
        self.cues.push(super::MissionCue {
            seq: *self.cue_seq,
            tick: self.tick,
            kind,
            value,
            x: cell.map(|p| p.0),
            y: cell.map(|p| p.1),
            camera_offset,
            duration: None,
        });
    }

    /// Same polarity as `effects::effect_side` / `Mission::side_of` for ChangeHouse.
    fn house_side(&self, owner: &str) -> u8 {
        let key = normalize(owner);
        if key == "NEUTRAL" || key == "SPECIAL" {
            // effects.rs SIDE_NON_ENEMY == SIDE_ALLY
            SIDE_ALLY
        } else if self.player_keys.contains(&key) {
            SIDE_PLAYER
        } else if self.ally_keys.contains(&key) {
            SIDE_ALLY
        } else {
            SIDE_ENEMY
        }
    }

    fn resolve_house(&self, house_id: i64) -> Option<(usize, u8)> {
        let owner = self.house_by_id.get(&house_id)?;
        let slot = *self.house_pop_index.get(&normalize(owner))?;
        let side = self.house_side(owner);
        Some((slot, side))
    }
}

#[derive(Clone)]
struct ScriptDef {
    actions: Vec<Action>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Action {
    pub(crate) kind: u32,
    pub(crate) param: i32,
}

#[derive(Clone)]
struct TeamScriptRef {
    /// Dense TeamType index (stable; parallel to `team_order`).
    idx: u32,
    /// Index into `scripts` catalog; absent / empty → group 0.
    script: Option<usize>,
    tag: Option<String>,
    on_trans_only: bool,
    capture_decision: u8,
    aggressive: bool,
    suicide: bool,
    group: i32,
    priority: i32,
    members_recruitable: bool,
    /// TeamType `IsBaseDefense`. Its members help buildings under attack.
    base_defense: bool,
    /// TeamTypes `Full=yes` — reinforcement preload only (not recruit).
    full: bool,
}

/// What the team of a unit permits when a building calls for help.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HelpDuty {
    Barred,
    Free,
    Team(HelpOrder),
}

impl TeamScriptRef {
    fn assign(&self, states: &mut HashMap<u32, super::Recruitment>, id: u32) {
        if self.group == -1 && self.members_recruitable {
            if let Some(state) = states.get_mut(&id) {
                state.group = -1;
                state.automatic = true;
            }
        } else {
            let state = states.entry(id).or_default();
            state.group = self.group;
            state.automatic = self.members_recruitable;
        }
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Phase {
    /// The placement visit binds members and preloads cargo before the script runs.
    Placed,
    /// Evaluate / dispatch the current script line.
    Ready,
    /// The current order needs a field member. Resume on a real touchdown.
    AwaitingLanding,
    /// A completed line commits its next cursor at the next team visit.
    JumpPending {
        index: usize,
    },
    /// Preserve the patrol leg while a shared contact interrupts travel.
    Patrolling {
        x: i32,
        y: i32,
        issued: bool,
        contact: Option<u32>,
    },
    Gathering {
        cell: (i32, i32),
        issued: bool,
    },
    /// Movement completes on arrival, independent of journey time.
    Moving {
        x: i32,
        y: i32,
        issued: bool,
    },
    /// Guard until `battle.tick_count() >= end_tick` (start + secs×15).
    Guarding {
        end_tick: u32,
    },
    /// An empty attack waypoint remains a fixed cell for the entire line.
    Bombarding {
        x: i32,
        y: i32,
        issued: bool,
    },
    /// Attack a selected target, or wait briefly when none matched.
    Attacking {
        target: Option<u32>,
        waited: u32,
        issued: bool,
    },
    /// Enter or attack one building until it is gone, changes hands or nobody
    /// is left to do it. `rest` spaces out retries for members that found
    /// nothing to do there.
    Engaging {
        target: u32,
        holder: Holder,
        rest: u32,
    },
    /// AssignMission (11): terminal line; refresh idle bound members every 15 ticks.
    Assigning {
        mission: i32,
        waited: u32,
    },
    /// Unload (8): retry until cabins empty, then apply snapshotted policy.
    Unloading {
        policy: u8,
        issued: bool,
    },
    /// LoadOntoTransport (14) holds while a passenger can still board.
    Loading,
    /// WaitUntilFullyLoaded (43): hold while any bound member still has vacancies.
    WaitingFull,
    /// ForceFacing (42): turn already issued in Ready; advance when all bound idle.
    Turning,
    /// Deploy (9): wait then retry only vehicles that returned Some(false).
    Deploying {
        waited: u32,
    },
    /// ChangeScript attached a replacement; cursor stays at -1 until a separate
    /// legitimate script start. Production Advance / runScript is not wired above
    /// this interpreter, so the hold persists across ticks (no auto line-0).
    ScriptHold,
    /// Failed ChangeScript / ChangeTeam: stay on the current line without re-dispatch.
    LineHold,
    /// ChangeTeam activation: one-tick delay (WaitTicks 1) before line 0.
    ResumePending,
    /// IronCurtainTeam (55): charge nearly ready — re-evaluate same line next tick.
    IronWaiting,
    /// ChronoAttack (56/57): fired; advance when `battle.tick_count() >= advance_at`.
    ChronoPending {
        advance_at: u32,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Assembly {
    Filling,
    Replacing,
    Joined,
    Regroup,
    Ready,
}

struct Group {
    assembly: Assembly,
    lost_member: bool,
    /// Normalized TeamType id — not ScriptType; shared scripts stay distinct.
    team: String,
    /// Dense TeamType index for O(1) active counts (House×TeamType key).
    team_idx: u32,
    /// Recruitment owns an instance independently of its shared TeamType.
    /// Direct script arrivals use the template's declared house.
    recruit_owner: Option<usize>,
    side: u8,
    script: usize,
    index: usize,
    phase: Phase,
    members: Vec<u32>,
    /// Oldest to newest, only allocated when joining out of ID order.
    /// Orders, tags and command batches always use the sorted roster above.
    join_order: Vec<u32>,
    done: bool,
    /// Full reinforcement: one-shot instant `script_load` before the first step.
    preload: bool,
    /// The reinforcement manifest holds the members until touchdown. Its
    /// team can already run script lines that do not require a field body.
    in_transit: bool,
    /// Positions of released guards count before they join the ground roster.
    guard_drops: Vec<u32>,
    /// Carriers snapshotted when unload (8) begins.
    snap_carriers: Vec<u32>,
    /// Cabin members snapshotted when unload (8) begins.
    snap_passengers: Vec<u32>,
    /// Vehicles awaiting Deploy retry after Some(false); never holds infantry.
    deploy_retry: Vec<u32>,
    /// Interrupted movers still owe this script line a visit to the waypoint.
    suspended_movers: Vec<u32>,
    /// Success (49) latch; weight feedback fires once on release / cleanup.
    succeeded: bool,
    /// When false, drop skips AITrigger weight (ChangeTeam handoff).
    weight_on_drop: bool,
    /// Recruiter / mission birth sequence for TotalAITeamCap eviction age.
    born_seq: u32,
}

impl Group {
    fn arrivals(&self) -> &[u32] {
        if self.join_order.is_empty() {
            &self.members
        } else {
            &self.join_order
        }
    }

    fn add_member(&mut self, id: u32) {
        let Err(pos) = self.members.binary_search(&id) else {
            return;
        };
        if self.join_order.is_empty() && pos != self.members.len() {
            self.join_order.clone_from(&self.members);
        }
        if !self.join_order.is_empty() {
            self.join_order.push(id);
        }
        self.members.insert(pos, id);
    }

    fn remove_member(&mut self, id: u32) {
        self.lost_member = true;
        self.members.retain(|&m| m != id);
        self.join_order.retain(|&m| m != id);
        self.deploy_retry.retain(|&m| m != id);
        self.guard_drops.retain(|&m| m != id);
    }

    /// A grip can reject a route at dispatch or erase it in transit. Only
    /// the released member needs a fresh order. Peers keep their paths.
    fn route_blocked(
        &mut self,
        battle: &mut Battle,
        (x, y): (i32, i32),
        issued: bool,
        check_channel: bool,
    ) -> bool {
        if issued {
            for &id in &self.suspended_movers {
                if self.members.binary_search(&id).is_ok() && !battle.script_move_suspended(id) {
                    battle.script_move(self.side, &[id], x, y);
                }
            }
        }
        let mut waiting = false;
        self.suspended_movers.clear();
        for &id in &self.members {
            if battle.script_move_suspended(id) {
                self.suspended_movers.push(id);
            } else if issued && check_channel && !waiting {
                waiting = battle.script_waiting_for_channel(id);
            }
        }
        issued && (waiting || !self.suspended_movers.is_empty())
    }

    fn alive(&self) -> bool {
        !self.done && (self.in_transit || !self.members.is_empty())
    }
}

/// Live TeamType script instances keyed by group id (`0` reserved = none).
pub(super) struct Teams {
    scripts: Vec<ScriptDef>,
    /// Normalized TeamType id → script catalog index.
    teams: HashMap<String, TeamScriptRef>,
    /// TeamTypes list order for ChangeTeam (18) operands — not HashMap walk order.
    team_order: Vec<String>,
    /// Group, unit and TeamType index, in membership order. The script may
    /// finish or the unit may be detached before the next world observation.
    pending_tags: Vec<(u32, u32, u32)>,
    /// Live non-done group counts by dense TeamType index (capacity reused).
    active_by_team: Vec<u32>,
    pub(super) losses: Vec<(u32, u32)>,
    waypoints: HashMap<u32, (i32, i32)>,
    stray: u32,
    pub(super) rallies: Option<rally::Rallies>,
    patrol_scan: u32,
    leadership: Vec<i32>,
    quarry: Vec<Quarry>,
    patrol_cell: Vec<u32>,
    groups: BTreeMap<u32, Group>,
    unit_group: HashMap<u32, u32>,
    /// Object attributes persist after a group releases its members.
    recruitment: HashMap<u32, super::Recruitment>,
    next_group: u32,
    /// Reused across ticks / in-frame steps to avoid per-step Vec allocs.
    scratch_ids: Vec<u32>,
    scratch_members: Vec<u32>,
    /// Scratch house slots for one-pass superweapon gate sync.
    scratch_houses: Vec<u32>,
    /// One mission-wide MT19937 stream for scripted scatter picks (not per group).
    rng: super::script_rng::ScriptRng,
    /// Building AbilityProfile marks for facility enter (60–63).
    facility_marks: HashMap<u32, orders::FacilityMark>,
    /// Detached grind / absorb seeks completed across ticks.
    facility_seeks: Vec<orders::FacilitySeek>,
    /// Houses that ran BeginProduction (29); pop index keys.
    production_houses: BTreeSet<u32>,
    /// Iron Curtain charge gates by house pop index.
    iron_gates: HashMap<u32, powers::SuperGate>,
    /// ChronoSphere charge gates by house pop index.
    chrono_gates: HashMap<u32, powers::SuperGate>,
    /// IronCurtainDuration ticks (CombatDamage); 0 → default 750.
    iron_frames: u32,
    /// FireSale (30) house names queued for Mission → WorldEffect.
    pending_fire_sales: Vec<String>,
    /// Ordered writes that changed the value, including two flips within one tick.
    pub(super) local_changes: Vec<u32>,
    /// TeamType outcomes (Success latch / natural end / DestroyTeam) for AITrigger weights.
    pending_outcomes: Vec<(String, bool)>,
}

impl super::Mission {
    pub(crate) fn bind_patrol(&mut self, sections: &super::Sections, rules: &crate::rules::Rules) {
        self.scripted.bind_patrol(sections, rules);
    }

    pub(crate) fn pending_full_transport(&self, group: u32) -> bool {
        self.scripted
            .groups
            .get(&group)
            .is_some_and(|g| !g.done && g.preload)
    }

    pub(crate) fn finish_full_transport(&mut self, group: u32) {
        if let Some(g) = self.scripted.groups.get_mut(&group) {
            g.preload = false;
        }
    }
}

fn patrol_interval(raw: Option<&str>) -> u32 {
    let minutes = raw
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.016);
    ((minutes * f64::from(TICKS_PER_SECOND * 60)) as u32).max(1)
}

impl Teams {
    /// Read the final rules overlay once. Catalog ordinals stay valid across
    /// reinforcements and changes of ownership.
    pub(super) fn bind_patrol(&mut self, sections: &super::Sections, rules: &crate::rules::Rules) {
        self.stray = rules.general.stray_256;
        if let Some(book) = self.rallies.as_mut() {
            book.distance = rules.general.safe_distance;
            book.stray = rules.general.relaxed_stray_256;
        }
        self.leadership.clear();
        self.leadership.resize(rules.iter().count(), 5);
        self.quarry.resize(self.leadership.len(), Quarry::default());
        for t in rules.iter() {
            if let Some(q) = self.quarry.get_mut(usize::from(t.index)) {
                *q = Quarry {
                    harvester: t.harvester,
                    factory: !t.factory.is_empty(),
                    armed: t.primary.is_some() || t.secondary.is_some(),
                    power: t.power > 0,
                    shelter: t.quarters.capacity > 0,
                    needs_engineer: t.needs_engineer,
                };
            }
        }
        for (section, entries) in sections {
            let last = |key: &str| {
                entries
                    .iter()
                    .rev()
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map(|(_, raw)| raw.as_str())
            };
            if section.eq_ignore_ascii_case("AI") {
                self.patrol_scan = patrol_interval(last("PatrolScan"));
            } else if let Some(raw) = last("LeadershipRating")
                && let Some(techno) = rules.get(section)
                && let Some(slot) = self.leadership.get_mut(usize::from(techno.index))
            {
                *slot = raw.trim().parse().unwrap_or(5);
            }
        }
    }

    pub(super) fn enable_house_sites(&mut self) {
        self.rallies.get_or_insert_with(rally::Rallies::new);
    }

    pub(super) fn new(sections: &super::Sections) -> Self {
        let index = SectionIndex::new(sections);
        let waypoints = super::waypoint_cells(index.get("Waypoints"));
        let (mut scripts, script_ids) = read_scripts(&index);
        let (mut teams, team_order) = read_team_scripts(&index, &script_ids);
        // A team may carry a tag without any executable orders. Give its
        // members a group identity until the normal empty-script exit.
        let empty = scripts.len();
        for spec in teams.values_mut() {
            if spec.tag.is_some() && spec.script.is_none() {
                spec.script = Some(empty);
                if scripts.len() == empty {
                    scripts.push(ScriptDef {
                        actions: Vec::new(),
                    });
                }
            }
        }
        let active_by_team = vec![0u32; team_order.len()];
        let rallies = scripts
            .iter()
            .any(|s| {
                s.actions
                    .iter()
                    .any(|a| matches!(a.kind, ACT_GATHER_ENEMY | ACT_GATHER_BASE))
            })
            .then(rally::Rallies::new);
        Self {
            scripts,
            teams,
            team_order,
            pending_tags: Vec::new(),
            active_by_team,
            losses: Vec::new(),
            waypoints,
            stray: 2 * 256,
            rallies,
            patrol_scan: patrol_interval(None),
            leadership: Vec::new(),
            quarry: Vec::new(),
            patrol_cell: Vec::new(),
            groups: BTreeMap::new(),
            unit_group: HashMap::new(),
            recruitment: HashMap::new(),
            next_group: 1,
            scratch_ids: Vec::new(),
            scratch_members: Vec::new(),
            scratch_houses: Vec::new(),
            rng: super::script_rng::ScriptRng::new(0),
            facility_marks: HashMap::new(),
            facility_seeks: Vec::new(),
            production_houses: BTreeSet::new(),
            iron_gates: HashMap::new(),
            chrono_gates: HashMap::new(),
            iron_frames: 750,
            pending_fire_sales: Vec::new(),
            local_changes: Vec::new(),
            pending_outcomes: Vec::new(),
        }
    }

    /// Drain TeamType success/failure rows for AITrigger weight feedback.
    /// Appends into `out` (capacity reused by the caller) then clears the pending buffer.
    pub(in crate::mission) fn drain_team_outcomes(&mut self, out: &mut Vec<(String, bool)>) {
        out.append(&mut self.pending_outcomes);
    }

    /// Dense TeamTypes list order.
    pub(super) fn team_order(&self) -> &[String] {
        &self.team_order
    }

    pub(super) fn active_teams(&self) -> impl Iterator<Item = (&str, Option<usize>)> {
        self.groups
            .values()
            .filter(|g| g.alive())
            .map(|g| (g.team.as_str(), g.recruit_owner))
    }

    pub(super) fn recruit_owner(&self, group: u32) -> Option<usize> {
        self.groups.get(&group)?.recruit_owner
    }

    fn push_team_outcome(&mut self, team: String, succeeded: bool) {
        if team.is_empty() || is_none(&team) {
            return;
        }
        self.pending_outcomes.push((team, succeeded));
    }

    /// Reset the campaign script RNG once per mission load / replay.
    /// Never re-seed per member or per script line.
    pub(super) fn set_script_seed(&mut self, seed: u32) {
        self.rng = super::script_rng::ScriptRng::new(seed);
    }

    pub(super) fn draw(&mut self, upper: u32) -> u32 {
        self.rng.pick(upper)
    }

    /// Allocate a group for `team_id`. Returns `0` when the team has no usable script
    /// or its nonzero group ID space is exhausted.
    pub(super) fn start(&mut self, team_id: &str, side: u8) -> u32 {
        let key = normalize(team_id);
        if key.is_empty() || is_none(&key) {
            return 0;
        }
        let Some(team) = self.teams.get(&key) else {
            return 0;
        };
        let team_idx = team.idx;
        let Some(script) = team.script else {
            return 0;
        };
        if self
            .scripts
            .get(script)
            .is_none_or(|s| s.actions.is_empty() && team.tag.is_none())
        {
            return 0;
        }
        if self.next_group == 0 {
            return 0;
        }
        let id = self.next_group;
        self.next_group = self.next_group.checked_add(1).unwrap_or(0);
        self.groups.insert(
            id,
            Group {
                assembly: Assembly::Ready,
                lost_member: false,
                team: key,
                team_idx,
                recruit_owner: None,
                side,
                script,
                index: 0,
                phase: Phase::Ready,
                members: Vec::new(),
                join_order: Vec::new(),
                done: false,
                preload: false,
                in_transit: false,
                guard_drops: Vec::new(),
                snap_carriers: Vec::new(),
                snap_passengers: Vec::new(),
                deploy_retry: Vec::new(),
                suspended_movers: Vec::new(),
                succeeded: false,
                weight_on_drop: true,
                born_seq: 0,
            },
        );
        if let Some(slot) = self.active_by_team.get_mut(team_idx as usize) {
            *slot = slot.saturating_add(1);
        }
        id
    }

    /// Like [`Self::start`], stamping `born_seq` for AI team-cap eviction age.
    pub(super) fn start_recruited(
        &mut self,
        team_id: &str,
        side: u8,
        born_seq: u32,
        owner: usize,
    ) -> u32 {
        let id = self.start(team_id, side);
        if id != 0
            && let Some(g) = self.groups.get_mut(&id)
        {
            g.born_seq = born_seq;
            g.recruit_owner = Some(owner);
        }
        id
    }

    /// Reinforcement entry: like [`Self::start`], but `Full=yes` teams preload cargo
    /// once before the first script step. Recruit must keep using [`Self::start`].
    pub(super) fn start_arrival(&mut self, team_id: &str, side: u8) -> u32 {
        let full = self.teams.get(&normalize(team_id)).is_some_and(|t| t.full);
        let id = self.start(team_id, side);
        if id == 0 {
            return 0;
        }
        if let Some(g) = self.groups.get_mut(&id) {
            g.preload = full;
            g.phase = Phase::Placed;
        }
        id
    }

    /// The carrier is not a team member. It owns the manifest, so there is
    /// no second Full preload to perform when the passengers reach the ground.
    pub(super) fn start_airlift(&mut self, team_id: &str, side: u8) -> u32 {
        let id = self.start(team_id, side);
        if let Some(group) = self.groups.get_mut(&id) {
            group.in_transit = true;
        }
        id
    }

    /// A late passenger joins the current line, without resetting its clock
    /// or issuing a new order to members already on the ground.
    pub(super) fn land_airlift_member(&mut self, group: u32, id: u32, battle: &mut Battle) {
        let Some(g) = self.groups.get(&group) else {
            return;
        };
        if g.done || !g.in_transit || self.busy(id) {
            return;
        }
        self.join_line(group, id, battle, false);
    }

    /// A replacement inherits only the current order. During a guard line
    /// it must first travel to the survivors, not the original team waypoint.
    pub(super) fn join_line(
        &mut self,
        group: u32,
        id: u32,
        battle: &mut Battle,
        replacement: bool,
    ) {
        let Some(g) = self.groups.get(&group) else {
            return;
        };
        let (side, phase) = (g.side, g.phase);
        let waypoint = matches!(phase, Phase::Attacking { .. })
            && self
                .scripts
                .get(g.script)
                .and_then(|s| s.actions.get(g.index))
                .is_some_and(|line| line.kind == ACT_ATTACK_WAYPOINT);
        let rally = (matches!(phase, Phase::Guarding { .. })
            || (replacement && g.assembly == Assembly::Replacing))
            .then(|| battle.script_team_center(&g.members))
            .flatten();
        self.attach(group, id);
        if let Some([x, y]) = rally {
            if replacement {
                battle.script_move(side, &[id], x / 256, y / 256);
            } else if !battle.drop_rally_pending(id) {
                // Only the arrival needs to join a guard already in progress.
                battle.script_stop(side, &[id]);
                battle.script_gather(side, &[id], (x / 256, y / 256), self.stray, false, true);
            }
            return;
        }
        match phase {
            Phase::AwaitingLanding => {
                if let Some(g) = self.groups.get_mut(&group) {
                    g.phase = Phase::Ready;
                }
            }
            Phase::Moving {
                x, y, issued: true, ..
            }
            | Phase::Patrolling {
                x,
                y,
                issued: true,
                contact: None,
            } => battle.script_move(side, &[id], x, y),
            Phase::Patrolling {
                contact: Some(target),
                ..
            } if target_alive(battle, target) => battle.script_attack(side, &[id], target),
            Phase::Attacking {
                target: Some(target),
                issued: true,
                ..
            } if target_alive(battle, target) => {
                let target = if waypoint {
                    ScriptTarget::Waypoint(target)
                } else {
                    ScriptTarget::Contact(target)
                };
                battle.script_attack_target(side, &[id], target);
            }
            Phase::Bombarding { x, y, issued: true } => {
                battle.script_attack_ground(side, &[id], x, y);
            }
            Phase::Guarding { .. } => battle.script_guard(side, &[id]),
            Phase::Assigning { mission, .. } => battle.script_assign(side, &[id], mission),
            _ => {}
        }
    }

    /// Commit exactly once, even when the entire manifest has been lost.
    /// A removed or completed script cannot be recreated by a late landing.
    pub(super) fn finish_airlift(&mut self, id: u32) -> bool {
        let Some(group) = self.groups.get_mut(&id) else {
            return false;
        };
        if group.done || !std::mem::take(&mut group.in_transit) {
            return false;
        }
        if matches!(group.phase, Phase::AwaitingLanding) {
            group.phase = Phase::Ready;
        }
        true
    }

    pub(super) fn seed_recruitment(&mut self, rows: &[(u32, super::Recruitment)]) {
        self.recruitment.extend(rows.iter().copied());
    }

    pub(super) fn recruit_policy(&self, key: &str, active: Option<u32>) -> (i32, i32, bool) {
        let Some(spec) = self.teams.get(key) else {
            return (-1, 7, false);
        };
        // A team that has yet to form has no current action, even if
        // its script starts with Unload.
        let action = active
            .and_then(|id| self.groups.get(&id))
            .filter(|g| g.assembly == Assembly::Ready)
            .and_then(|g| self.scripts[g.script].actions.get(g.index));
        (
            spec.group,
            spec.priority,
            action.is_some_and(|line| line.kind == ACT_UNLOAD),
        )
    }

    pub(super) fn recruit_state(&self, id: u32, priority: i32) -> Option<super::Recruitment> {
        if let Some(current) = self.unit_group.get(&id).and_then(|g| self.groups.get(g))
            && self
                .teams
                .get(&current.team)
                .is_none_or(|old| old.priority >= priority)
        {
            return None;
        }
        Some(self.recruitment.get(&id).copied().unwrap_or_default())
    }

    /// Both recruitment flags of the unit have to be set. A team that does not defend the
    /// base keeps its members. The current line of a base defense team decides how far its
    /// members can go.
    pub(super) fn help_duty(&self, id: u32) -> HelpDuty {
        let state = self.recruitment.get(&id).copied().unwrap_or_default();
        if !state.scripted || !state.automatic {
            return HelpDuty::Barred;
        }
        let Some(group) = self.unit_group.get(&id).and_then(|g| self.groups.get(g)) else {
            return HelpDuty::Free;
        };
        if !self.teams.get(&group.team).is_some_and(|t| t.base_defense) {
            return HelpDuty::Barred;
        }
        // Members of a team that still gathers keep their own guard mission.
        if group.assembly != Assembly::Ready {
            return HelpDuty::Team(HelpOrder::Guard);
        }
        HelpDuty::Team(match group.phase {
            Phase::Assigning {
                mission: MISSION_AREA_GUARD,
                ..
            } => HelpOrder::Guard,
            Phase::Moving { .. } | Phase::Patrolling { .. } | Phase::Gathering { .. } => {
                HelpOrder::Detour
            }
            // Every other line gives its own mission again at once.
            _ => HelpOrder::Hold,
        })
    }

    /// Inventory cannot borrow from lower-priority teams and is independent
    /// of a requesting team's group or autocreate setting.
    pub(super) fn spare_for_production(&self, id: u32) -> bool {
        !self.busy(id)
            && self
                .recruitment
                .get(&id)
                .is_none_or(|policy| policy.scripted)
    }

    pub(super) fn forming_members(&self, group: u32) -> &[u32] {
        self.groups
            .get(&group)
            .map_or(&[], |g| g.members.as_slice())
    }

    pub(super) fn set_assembly(&mut self, group: u32, complete: bool) {
        if let Some(g) = self.groups.get_mut(&group) {
            g.assembly = if complete {
                Assembly::Joined
            } else {
                Assembly::Filling
            };
        }
    }

    pub(super) fn hold_for_replacements(
        &mut self,
        group: u32,
        battle: &mut Battle,
        hold: bool,
        complete: bool,
    ) {
        let Some(g) = self.groups.get_mut(&group) else {
            return;
        };
        if g.assembly == Assembly::Replacing {
            if complete {
                g.assembly = Assembly::Ready;
            }
        } else if hold && !complete {
            battle.script_stop(g.side, &g.members);
            // Deactivation ends the old route. A full roster starts again at
            // line zero; neither a stale contact nor a guard timer survives.
            g.index = 0;
            g.phase = Phase::Ready;
            g.suspended_movers.clear();
            g.assembly = Assembly::Replacing;
        }
    }

    /// Whether `id` is still bound to a live script group.
    pub(super) fn busy(&self, id: u32) -> bool {
        self.unit_group.contains_key(&id)
    }

    /// A live group has field members or an outstanding airlift manifest.
    pub(super) fn group_alive(&self, group: u32) -> bool {
        if group == 0 {
            return false;
        }
        let Some(g) = self.groups.get(&group) else {
            return false;
        };
        g.alive()
    }

    /// Active (non-done) instances for this TeamType, not ScriptType.
    /// Uses the dense TeamType index — no per-call group scan.
    /// Exact key hit skips normalize when the caller already passes a catalog key.
    pub(super) fn active_count(&self, team_id: &str) -> usize {
        if let Some(team) = self.teams.get(team_id) {
            return self
                .active_by_team
                .get(team.idx as usize)
                .copied()
                .unwrap_or(0) as usize;
        }
        let key = normalize(team_id);
        if key.is_empty() || is_none(&key) {
            return 0;
        }
        let Some(team) = self.teams.get(&key) else {
            return 0;
        };
        self.active_by_team
            .get(team.idx as usize)
            .copied()
            .unwrap_or(0) as usize
    }

    /// Rebuild dense active counts from live groups (call once per recruit pass).
    pub(super) fn rebuild_active_counts(&mut self, battle: &Battle) {
        // Reconcile casualties before the recruitment pass, while a replacement
        // can still join in the same tick. Group order breaks simultaneous losses.
        self.prune_members(battle);
        self.active_by_team.fill(0);
        self.losses.clear();
        for (&group, g) in &mut self.groups {
            if !g.alive() {
                continue;
            }
            if !g.in_transit && std::mem::take(&mut g.lost_member) {
                self.losses.push((group, g.team_idx));
            }
            if let Some(c) = self.active_by_team.get_mut(g.team_idx as usize) {
                *c = c.saturating_add(1);
            }
        }
    }

    /// Current-group membership for flash action 104: non-done groups of `team_id`,
    /// only units still bound to that group, sorted and stably deduped by id.
    pub(super) fn members_for_flash(&self, team_id: &str) -> Vec<u32> {
        let key = normalize(team_id);
        if key.is_empty() || is_none(&key) {
            return Vec::new();
        }
        let mut ids = Vec::new();
        for (&gid, g) in &self.groups {
            if g.done || g.team != key {
                continue;
            }
            for &uid in &g.members {
                if self.unit_group.get(&uid) == Some(&gid) {
                    ids.push(uid);
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Oldest live group admitted by `admit(team_key, recruit_owner)`.
    /// Returns `(group_id, born_seq, team_key)`; `born_seq` falls back to group id.
    pub(super) fn oldest_live_group(
        &self,
        mut admit: impl FnMut(&str, Option<usize>) -> bool,
    ) -> Option<(u32, u32, &str)> {
        let mut best: Option<(u32, u32, &str)> = None;
        for (&gid, g) in &self.groups {
            if !g.alive() || !admit(&g.team, g.recruit_owner) {
                continue;
            }
            let born = if g.born_seq == 0 { gid } else { g.born_seq };
            best = Some(match best {
                Some((bg, bb, bt)) if bb < born || (bb == born && bg < gid) => (bg, bb, bt),
                _ => (gid, born, g.team.as_str()),
            });
        }
        best
    }

    /// Release one script instance (TotalAITeamCap defense eviction).
    /// Records Success-latch weight outcome when `weight_on_drop`.
    pub(super) fn release_group(&mut self, group: u32, battle: &mut Battle) -> bool {
        if group == 0 {
            return false;
        }
        let Some(g) = self.groups.remove(&group) else {
            return false;
        };
        if g.weight_on_drop {
            self.push_team_outcome(g.team.clone(), g.succeeded);
        }
        if !g.done
            && let Some(c) = self.active_by_team.get_mut(g.team_idx as usize)
        {
            *c = c.saturating_sub(1);
        }
        if !g.members.is_empty() {
            self.scratch_members.clear();
            for &uid in &g.members {
                if self.unit_group.get(&uid) == Some(&group) {
                    self.scratch_members.push(uid);
                }
            }
            if !self.scratch_members.is_empty() {
                let members = std::mem::take(&mut self.scratch_members);
                battle.script_stop(g.side, &members);
                battle.dismiss_aircraft(&members);
                for &uid in &members {
                    self.unit_group.remove(&uid);
                }
                self.scratch_members = members;
            }
        }
        true
    }

    /// Group IDs are monotonic. Exhaustion leaves the next ID at zero.
    pub(super) fn last_group_id(&self) -> u32 {
        self.next_group.wrapping_sub(1)
    }

    #[cfg(test)]
    pub(super) fn release_team(&mut self, team_id: &str, battle: &mut Battle) {
        self.release_team_through(team_id, self.last_group_id(), battle);
    }

    /// DestroyTeam: stop scripts for members still on this TeamType's groups,
    /// clear bidirectional indices, leave living units on the map.
    pub(super) fn release_team_through(
        &mut self,
        team_id: &str,
        through: u32,
        battle: &mut Battle,
    ) {
        let key = normalize(team_id);
        if key.is_empty() || is_none(&key) {
            return;
        }
        self.scratch_ids.clear();
        for (&gid, g) in self.groups.range(..=through) {
            if g.team == key {
                self.scratch_ids.push(gid);
            }
        }
        let ids = std::mem::take(&mut self.scratch_ids);
        for &gid in &ids {
            let Some(g) = self.groups.remove(&gid) else {
                continue;
            };
            // DestroyTeam / forced release: one weight row per instance (Success latch).
            if g.weight_on_drop {
                self.push_team_outcome(g.team.clone(), g.succeeded);
            }
            if !g.done
                && let Some(c) = self.active_by_team.get_mut(g.team_idx as usize)
            {
                *c = c.saturating_sub(1);
            }
            if !g.members.is_empty() {
                // Only members still indexed to this group (not player/other team).
                self.scratch_members.clear();
                for &uid in &g.members {
                    if self.unit_group.get(&uid) == Some(&gid) {
                        self.scratch_members.push(uid);
                    }
                }
                if !self.scratch_members.is_empty() {
                    let members = std::mem::take(&mut self.scratch_members);
                    battle.disband_team(g.side, &members);
                    battle.dismiss_aircraft(&members);
                    for &uid in &members {
                        self.unit_group.remove(&uid);
                    }
                    self.scratch_members = members;
                }
            }
        }
        self.scratch_ids = ids;
    }

    pub(super) fn drain_tags(&mut self, mut bind: impl FnMut(u32, u32, &str, bool)) {
        for (group, id, index) in self.pending_tags.drain(..) {
            let team = &self.teams[&self.team_order[index as usize]];
            if let Some(tag) = team.tag.as_deref() {
                bind(group, id, tag, team.on_trans_only);
            }
        }
    }

    // Cargo receives its tag when the object is created. It does not join
    // the ground roster until a successful, unclaimed touchdown.
    pub(super) fn bind_air_member(
        &mut self,
        group: u32,
        team: &str,
        released: &[u32],
        battle: &mut Battle,
    ) {
        let Some(&id) = released.last() else { return };
        if group != 0
            && let Some(spec) = self.teams.get(team)
            && spec.tag.is_some()
        {
            self.pending_tags.push((group, id, spec.idx));
        }
        // A guard or mission assignment has no waypoint of its own. Its
        // initial destination is chosen on release. Timed guards continue
        // gathering after touchdown.
        if let Some(g) = self.groups.get_mut(&group)
            && g.in_transit
            && !g.done
            && let Some(line) = self.scripts[g.script].actions.get(g.index)
            && matches!(line.kind, ACT_GUARD | ACT_ASSIGN_MISSION)
        {
            battle.script_drop_rally(g.side, id, released, self.stray);
            if line.kind == ACT_GUARD
                && matches!(g.phase, Phase::Guarding { end_tick } if battle.tick_count() < end_tick)
            {
                g.guard_drops.push(id);
            }
        }
    }

    pub(super) fn attach(&mut self, group: u32, id: u32) {
        if group == 0 {
            return;
        }
        let Some(g) = self.groups.get(&group) else {
            return;
        };
        if g.done {
            return;
        }
        let tag_idx = self.teams.get(&g.team).and_then(|spec| {
            spec.assign(&mut self.recruitment, id);
            spec.tag.as_ref().map(|_| spec.idx)
        });
        if let Some(prev) = self.unit_group.insert(id, group) {
            if prev == group {
                return;
            }
            if let Some(old) = self.groups.get_mut(&prev) {
                old.remove_member(id);
            }
        }
        if let Some(idx) = tag_idx {
            self.pending_tags.push((group, id, idx));
        }
        if let Some(g) = self.groups.get_mut(&group) {
            g.add_member(id);
        }
    }

    pub(super) fn capture_decision(&self, id: u32) -> u8 {
        self.unit_group
            .get(&id)
            .and_then(|i| self.groups.get(i))
            .filter(|g| !g.done)
            .and_then(|g| self.teams.get(&g.team))
            .map_or(0, |team| team.capture_decision)
    }

    pub(super) fn detach(&mut self, ids: &[u32]) {
        for &id in ids {
            let Some(group) = self.unit_group.remove(&id) else {
                continue;
            };
            if let Some(g) = self.groups.get_mut(&group) {
                g.remove_member(id);
            }
        }
    }

    /// Test / legacy wrapper: building ordinals are empty so type-indexed
    /// building scripts miss rather than invent a target.
    #[cfg(test)]
    pub(super) fn tick(&mut self, battle: &mut Battle, locals: &mut HashMap<u32, bool>) {
        let empty = HashMap::new();
        let empty_by_id: HashMap<i64, String> = HashMap::new();
        let empty_pop: HashMap<String, usize> = HashMap::new();
        let empty_keys = HashSet::new();
        let mut owner_by_unit = HashMap::new();
        let mut flashes = super::flashes::Flashes::new();
        let mut cues = Vec::new();
        let mut cue_seq = 0u32;
        let mut fx = ScriptFx {
            owner_by_unit: &mut owner_by_unit,
            flashes: &mut flashes,
            cues: &mut cues,
            cue_seq: &mut cue_seq,
            tick: battle.tick_count(),
            house_by_id: &empty_by_id,
            house_pop_index: &empty_pop,
            player_keys: &empty_keys,
            ally_keys: &empty_keys,
            deploy: None,
            support: None,
        };
        self.prune_members(battle);
        self.tick_with_targets(battle, locals, &empty, &mut fx);
    }

    pub(super) fn tick_with_targets(
        &mut self,
        battle: &mut Battle,
        locals: &mut HashMap<u32, bool>,
        ordinals: &HashMap<u32, usize>,
        fx: &mut ScriptFx<'_>,
    ) {
        self.local_changes.clear();
        self.tick_facility_seeks(battle);
        // Hits are in simulation order. Route them once through the existing
        // membership index, including when many teams share a script.
        for j in 0..battle.settled_wounds().len() {
            let (id, _, _, source, owner, damage) = battle.settled_wounds()[j];
            let Some(g) = self
                .unit_group
                .get(&id)
                .and_then(|key| self.groups.get(key))
            else {
                continue;
            };
            // The member answers incoming fire before a patrol acquires its
            // shared contact. This does not consume the team's waypoint.
            let en_route = match g.phase {
                Phase::Moving { issued: true, .. } => self.scripts[g.script]
                    .actions
                    .get(g.index)
                    .is_some_and(|a| a.kind == ACT_MOVE_WAYPOINT),
                Phase::Patrolling {
                    issued: true,
                    contact: None,
                    ..
                } => true,
                _ => false,
            };
            if damage > 0
                && en_route
                && let Some(team) = self.teams.get(&g.team).filter(|team| !team.suicide)
            {
                let engage = team.aggressive && matches!(g.phase, Phase::Patrolling { .. });
                battle.script_answer_fire(g.side, id, source, owner, engage);
            }
        }
        self.scratch_ids.clear();
        self.scratch_ids
            .extend(self.groups.iter().filter_map(|(&id, group)| {
                (!matches!(group.phase, Phase::AwaitingLanding)).then_some(id)
            }));
        let ids = std::mem::take(&mut self.scratch_ids);
        for &group_id in &ids {
            let mut steps = 0u32;
            while steps < MAX_STEPS_PER_TICK {
                steps = steps.saturating_add(1);
                let cont = self.step_group(group_id, battle, locals, ordinals, fx);
                if !cont {
                    break;
                }
            }
        }
        self.scratch_ids = ids;
        // Natural script end / emptied roster: one AITrigger weight row per instance.
        self.scratch_ids.clear();
        for (&gid, g) in &self.groups {
            if !g.alive() {
                self.scratch_ids.push(gid);
            } else if self
                .teams
                .get(&g.team)
                .is_some_and(|t| t.aggressive && !t.suicide)
            {
                battle.script_move_search(g.side, &g.members);
            }
        }
        let doomed = std::mem::take(&mut self.scratch_ids);
        for &gid in &doomed {
            if let Some(g) = self.groups.remove(&gid) {
                battle.end_team_script(&g.members);
                battle.dismiss_aircraft(&g.members);
                if g.weight_on_drop {
                    self.push_team_outcome(g.team, g.succeeded);
                }
            }
        }
        self.scratch_ids = doomed;
        self.scratch_ids.clear();
        self.unit_group
            .retain(|_, gid| self.groups.contains_key(gid));
        self.publish_members(battle);
    }

    /// A script owns the default watch of computer recruits as well as the
    /// target permissions of units belonging to a human house.
    fn publish_members(&mut self, battle: &mut Battle) {
        self.scratch_ids.clear();
        self.scratch_ids.extend(self.unit_group.keys().copied());
        self.scratch_ids.sort_unstable();
        battle.set_script_members(&self.scratch_ids);
        self.scratch_ids.clear();
    }

    fn prune_members(&mut self, battle: &Battle) {
        if self.unit_group.is_empty() {
            return;
        }
        let units = battle.units();
        self.scratch_ids.clear();
        for &id in self.unit_group.keys() {
            if battle.is_carried(id) {
                continue;
            }
            let alive = units
                .binary_search_by_key(&id, |u| u.id)
                .ok()
                .is_some_and(|i| units[i].hp > 0);
            if !alive {
                self.scratch_ids.push(id);
            }
        }
        let drop_units = std::mem::take(&mut self.scratch_ids);
        for &id in &drop_units {
            if let Some(gid) = self.unit_group.remove(&id)
                && let Some(g) = self.groups.get_mut(&gid)
            {
                g.remove_member(id);
            }
        }
        self.scratch_ids = drop_units;
        self.scratch_ids.clear();
    }

    /// Begin a line that sends the team at a building. Returns whether one was
    /// found, or `None` when the team is over because nobody is left.
    fn start_building_line(
        &mut self,
        group_id: u32,
        action: Action,
        battle: &Battle,
        side: u8,
        ordinals: &HashMap<u32, usize>,
    ) -> Option<bool> {
        let manned = self.load_members(group_id);
        let g = self.groups.get_mut(&group_id)?;
        if !manned {
            g.done = true;
            return None;
        }
        let target = objectives::choose(
            battle,
            side,
            &self.scratch_members,
            action,
            &self.waypoints,
            ordinals,
        )
        .and_then(|(id, _, _)| Some((id, battle.structure_holder(id)?)));
        if let Some((target, holder)) = target {
            g.phase = Phase::Engaging {
                target,
                holder,
                rest: 0,
            };
        }
        Some(target.is_some())
    }

    /// Fill `scratch_members` from the group; returns false when missing / done / empty.
    fn load_members(&mut self, group_id: u32) -> bool {
        self.scratch_members.clear();
        let Some(g) = self.groups.get(&group_id) else {
            return false;
        };
        if g.done || g.members.is_empty() {
            return false;
        }
        self.scratch_members.extend_from_slice(&g.members);
        true
    }

    /// Fill `scratch_members` with members still indexed to `group_id`
    /// (skips player-taken / remapped units).
    fn load_bound_members(&mut self, group_id: u32) -> bool {
        self.scratch_members.clear();
        let Some(g) = self.groups.get(&group_id) else {
            return false;
        };
        if g.done || g.members.is_empty() {
            return false;
        }
        for &uid in &g.members {
            if self.unit_group.get(&uid) == Some(&group_id) {
                self.scratch_members.push(uid);
            }
        }
        !self.scratch_members.is_empty()
    }

    /// Returns true when another in-frame step may run for this group.
    fn step_group(
        &mut self,
        group_id: u32,
        battle: &mut Battle,
        locals: &mut HashMap<u32, bool>,
        ordinals: &HashMap<u32, usize>,
        fx: &mut ScriptFx<'_>,
    ) -> bool {
        // Arrivals already have a manifest. Recruited teams first fill their
        // roster, then gather within the configured radius before line zero.
        if let Some(g) = self.groups.get_mut(&group_id) {
            match g.assembly {
                Assembly::Replacing | Assembly::Filling => return false,
                // Membership changed during this visit. Recount before the
                // next visit's gathering orders. The script has its own turn.
                Assembly::Joined => {
                    g.assembly = Assembly::Regroup;
                    return false;
                }
                Assembly::Regroup => {
                    if battle.script_regroup(g.side, g.arrivals(), self.stray) {
                        g.assembly = Assembly::Ready;
                    }
                    return false;
                }
                Assembly::Ready => {}
            }
        }
        // Full reinforcement: one instant load once members exist, before any line.
        let (preload, preload_side) = {
            let Some(g) = self.groups.get(&group_id) else {
                return false;
            };
            (g.preload, g.side)
        };
        if preload && self.load_members(group_id) {
            let members = std::mem::take(&mut self.scratch_members);
            let _ = battle.script_load(preload_side, &members, true);
            self.scratch_members = members;
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.preload = false;
            }
        }

        let (script_idx, index, phase, side, in_transit, has_members, alive) = {
            let Some(g) = self.groups.get(&group_id) else {
                return false;
            };
            (
                g.script,
                g.index,
                g.phase,
                g.side,
                g.in_transit,
                !g.members.is_empty(),
                g.alive(),
            )
        };
        if !alive {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.done = true;
            }
            return false;
        }
        // A casualty or reassignment can leave no field members between
        // consecutive drops. Keep the pending order for the next survivor.
        if !has_members
            && !matches!(
                phase,
                Phase::Ready | Phase::JumpPending { .. } | Phase::Guarding { .. }
            )
        {
            return false;
        }
        let script_len = self
            .scripts
            .get(script_idx)
            .map(|s| s.actions.len())
            .unwrap_or(0);
        if index >= script_len {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.done = true;
            }
            return false;
        }

        match phase {
            Phase::Placed => {
                let Some(g) = self.groups.get_mut(&group_id) else {
                    return false;
                };
                g.phase = Phase::Ready;
                // Direct entry claims a facility before the first stride.
                // In particular, an exterior spot reserved by a doorway
                // delivery would prevent the entrant from stepping inward.
                return !in_transit
                    && matches!(
                        self.scripts[script_idx].actions[index].kind,
                        ACT_ENTER_GRINDER
                            | ACT_ENTER_TANK_BUNKER
                            | ACT_ENTER_BIO_REACTOR
                            | ACT_ENTER_BATTLE_BUNKER
                    );
            }
            Phase::JumpPending { index: jump_to } => {
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = jump_to;
                    g.phase = Phase::Ready;
                }
                return true;
            }
            Phase::Patrolling {
                x,
                y,
                issued,
                contact,
            } => {
                let Some(group) = self.groups.get_mut(&group_id) else {
                    return false;
                };
                let members = &group.members;
                let current = if battle.tick_count().is_multiple_of(self.patrol_scan) {
                    battle.script_patrol_target(
                        side,
                        group.arrivals(),
                        &self.leadership,
                        &mut self.patrol_cell,
                    )
                } else {
                    contact.filter(|&id| target_alive(battle, id))
                };
                if contact != current
                    && let Some(previous) = contact
                {
                    battle.script_release_patrol_contact(side, members, previous);
                }
                if let Some(target) = current {
                    // One member can lose its own order while the rest keep
                    // fighting. Reissuing to the whole patrol cancels aiming.
                    group.suspended_movers.clear();
                    self.scratch_members.clear();
                    self.scratch_members
                        .extend(members.iter().copied().filter(|&id| {
                            (contact != current || battle.order_idle(id))
                                && !battle.script_move_suspended(id)
                                && !battle.script_patrol_reply(id)
                        }));
                    if !self.scratch_members.is_empty() {
                        battle.script_attack(side, &self.scratch_members, target);
                    }
                } else {
                    let dispatch = !issued || contact.is_some();
                    if group.route_blocked(battle, (x, y), !dispatch, false) {
                        return false;
                    }
                    let members = &group.members;
                    // Releasing a contact restores the waypoint. Test the same
                    // arrival radius as a move before issuing any new orders.
                    let members = if self.teams.get(&group.team).is_some_and(|t| t.aggressive) {
                        self.scratch_members.clear();
                        self.scratch_members.extend(
                            members
                                .iter()
                                .copied()
                                .filter(|&id| !battle.script_waypoint_contact(side, id, dispatch)),
                        );
                        &self.scratch_members
                    } else {
                        members
                    };
                    let arrived = if members.is_empty() {
                        true
                    } else if group.recruit_owner.is_some()
                        && index == 0
                        && contact.is_none()
                        && battle.cell_playable(x, y)
                    {
                        // The team's first patrol starts while some recruits still
                        // own a rendezvous route. Give idle members the new goal
                        // and let the others pick it up as their routes end.
                        !battle.script_gather(side, members, (x, y), self.stray, false, false)
                    } else if dispatch {
                        if battle.cell_playable(x, y) {
                            !battle.script_gather(side, members, (x, y), self.stray, false, true)
                        } else {
                            battle.script_move(side, members, x, y);
                            false
                        }
                    } else {
                        send_fighters_back(battle, side, members, (x, y), self.stray);
                        team_arrived(battle, members, (x, y), self.stray)
                    };
                    if arrived && !in_transit && group.suspended_movers.is_empty() {
                        group.index = index.saturating_add(1);
                        group.phase = Phase::Ready;
                        return false;
                    }
                }
                group.phase = Phase::Patrolling {
                    x,
                    y,
                    issued: true,
                    contact: current,
                };
                return false;
            }
            Phase::Gathering { cell, issued } => {
                if in_transit || !self.load_members(group_id) {
                    return false;
                }
                let g = self.groups.get_mut(&group_id).unwrap();
                let aggressive = self.teams.get(&g.team).is_some_and(|t| t.aggressive);
                let radius = self.rallies.as_ref().map_or(self.stray, |book| book.stray);
                g.phase = if battle.script_gather(
                    side,
                    &self.scratch_members,
                    cell,
                    radius,
                    aggressive,
                    !issued,
                ) {
                    Phase::Gathering { cell, issued: true }
                } else {
                    Phase::JumpPending { index: index + 1 }
                };
                return false;
            }
            Phase::Moving { x, y, issued } => {
                if !self.load_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                if self.scripts[script_idx].actions[index].kind == ACT_MOVE_WAYPOINT
                    && !battle.cell_playable(x, y)
                {
                    battle.script_departures(
                        side,
                        &self.scratch_members,
                        (x, y),
                        &mut self.scratch_ids,
                    );
                    if !self.scratch_ids.is_empty() {
                        let departed = std::mem::take(&mut self.scratch_ids);
                        self.detach(&departed);
                        self.scratch_ids = departed;
                        if !self.load_members(group_id) {
                            return false;
                        }
                    }
                }
                // A held member may lose an order in flight or reject it at
                // dispatch. Resume only that member, leaving other paths intact.
                let Some(g) = self.groups.get_mut(&group_id) else {
                    return false;
                };
                let waypoint = self.scripts[script_idx].actions[index].kind == ACT_MOVE_WAYPOINT;
                if g.route_blocked(battle, (x, y), issued, waypoint) {
                    return false;
                }
                if waypoint && self.teams.get(&g.team).is_some_and(|team| team.aggressive) {
                    // A contact counts as present for this line. Do not clear
                    // the route until a successor actually gives an order.
                    self.scratch_members
                        .retain(|&id| !battle.script_waypoint_contact(side, id, !issued));
                    if self.scratch_members.is_empty()
                        && !in_transit
                        && g.suspended_movers.is_empty()
                    {
                        g.index = index + 1;
                        g.phase = Phase::Ready;
                        return false;
                    }
                }
                let members = &self.scratch_members;
                if !issued {
                    // A resting squad can already be within the waypoint's
                    // arrival radius. Only send the outlying members. Entry,
                    // exit and interrupted moves still need their navigation.
                    let on_map = |(x, y)| {
                        (0..battle.map_width()).contains(&x)
                            && (0..battle.map_height()).contains(&y)
                            && battle.cell_playable(x, y)
                    };
                    let resting = waypoint
                        && !in_transit
                        && g.suspended_movers.is_empty()
                        && on_map((x, y))
                        && members.iter().all(|&id| {
                            battle.is_carried(id)
                                || (battle.script_move_settled(id)
                                    && first_living_cell(battle, &[id]).is_some_and(on_map))
                        });
                    let moving = if resting {
                        battle.script_gather(side, members, (x, y), self.stray, false, true)
                    } else {
                        battle.script_move(side, members, x, y);
                        true
                    };
                    g.phase = if moving {
                        Phase::Moving { x, y, issued: true }
                    } else {
                        Phase::JumpPending { index: index + 1 }
                    };
                    return false;
                }
                // Scouts and followers each have a goal of their own.
                let shared = !matches!(
                    self.scripts[script_idx].actions[index].kind,
                    ACT_FOLLOW_FRIENDLIES | ACT_SCOUT | ACT_MOVE_TO_SHROUD
                );
                if shared {
                    send_fighters_back(battle, side, members, (x, y), self.stray);
                }
                let arrived = !in_transit
                    && if shared {
                        team_arrived(battle, members, (x, y), self.stray)
                    } else {
                        team_all_idle(battle, members)
                    };
                if arrived {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                    // Completing a waypoint consumes this visit. Fetch the
                    // successor on the next visit, even for a passive action.
                    return !waypoint;
                }
                return false;
            }
            Phase::Guarding { end_tick } => {
                if let Some(g) = self.groups.get(&group_id) {
                    battle.maintain_script_guard(side, g.arrivals(), self.stray);
                    if battle.tick_count() < end_tick
                        && !g.guard_drops.is_empty()
                        && !g.members.is_empty()
                    {
                        battle.maintain_drop_guard(side, &g.guard_drops, &g.members, self.stray);
                    }
                }
                // Expiry marks the line complete. Fetching another line is
                // a distinct visit, with no new countdown on the successor.
                if battle.tick_count() >= end_tick
                    && let Some(g) = self.groups.get_mut(&group_id)
                {
                    g.guard_drops.clear();
                    g.phase = Phase::JumpPending {
                        index: index.saturating_add(1),
                    };
                }
                return false;
            }
            Phase::Bombarding { x, y, issued } => {
                let Some(g) = self.groups.get_mut(&group_id) else {
                    return false;
                };
                if !battle.script_team_ready(&g.members) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                    return true;
                }
                if issued && !team_all_idle(battle, &g.members) {
                    return false;
                }
                if battle.script_attack_ground(side, &g.members, x, y) {
                    g.phase = Phase::Bombarding { x, y, issued: true };
                    return false;
                }
                g.index = index.saturating_add(1);
                g.phase = Phase::Ready;
                return true;
            }
            Phase::Attacking {
                target,
                waited,
                issued,
            } => match target {
                Some(tid) => {
                    let quarry = self.scripts[script_idx].actions[index].kind == ACT_ATTACK;
                    let members = &self.groups[&group_id].members;
                    let depleted = quarry && !battle.script_team_ready(members);
                    if depleted || !target_alive(battle, tid) {
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            // A waypoint names a single object. A quarry line
                            // continues with a fresh search until exhausted.
                            if !quarry || depleted {
                                g.index = index.saturating_add(1);
                            }
                            g.phase = Phase::Ready;
                        }
                        return true;
                    }
                    if !self.load_members(group_id) {
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.done = true;
                        }
                        return false;
                    }
                    let members = std::mem::take(&mut self.scratch_members);
                    let objective = if quarry {
                        ScriptTarget::Contact(tid)
                    } else {
                        ScriptTarget::Waypoint(tid)
                    };
                    if !issued {
                        battle.script_attack_target(side, &members, objective);
                        self.scratch_members = members;
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.phase = Phase::Attacking {
                                target: Some(tid),
                                waited: 0,
                                issued: true,
                            };
                        }
                        return false;
                    }
                    if attackers_idle(battle, &members) {
                        if !battle.script_can_attack_target(side, &members, objective) {
                            self.scratch_members = members;
                            if let Some(g) = self.groups.get_mut(&group_id) {
                                if !quarry {
                                    g.index = index.saturating_add(1);
                                }
                                g.phase = Phase::Ready;
                            }
                            return true;
                        }
                        battle.script_attack_target(side, &members, objective);
                    }
                    self.scratch_members = members;
                    return false;
                }
                None => {
                    if waited >= ATTACK_MISS_WAIT {
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.index = index.saturating_add(1);
                            g.phase = Phase::Ready;
                        }
                        return true;
                    }
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.phase = Phase::Attacking {
                            target: None,
                            waited: waited.saturating_add(1),
                            issued: false,
                        };
                    }
                    return false;
                }
            },
            Phase::Engaging {
                target,
                holder,
                rest,
            } => {
                let manned = self.load_members(group_id);
                let now = battle.structure_holder(target);
                let kept = now.is_some_and(|now| now.same_as(holder));
                if manned && !kept {
                    battle.script_leave_structure(side, &self.scratch_members, target);
                }
                // Members in their seats stay on the team for the lines that follow.
                let more = manned && kept && battle.script_team_ready(&self.scratch_members);
                let rest = if !more || rest > 0 {
                    rest.saturating_sub(1)
                } else if battle.script_engage_structure(side, &self.scratch_members, target) {
                    0
                } else {
                    ENGAGE_RETRY_TICKS
                };
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = if more {
                        Phase::Engaging {
                            target,
                            holder,
                            rest,
                        }
                    } else {
                        Phase::JumpPending {
                            index: index.saturating_add(1),
                        }
                    };
                }
                return false;
            }
            Phase::Assigning { mission, waited } => {
                let next = waited.saturating_add(1);
                if next >= ASSIGN_REFRESH_TICKS {
                    if self.load_bound_members(group_id) {
                        let members = std::mem::take(&mut self.scratch_members);
                        battle.script_assign(side, &members, mission);
                        self.scratch_members = members;
                    }
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.phase = Phase::Assigning { mission, waited: 0 };
                    }
                } else if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Assigning {
                        mission,
                        waited: next,
                    };
                }
                // Terminal: never advance past AssignMission in-frame.
                return false;
            }
            Phase::Unloading { policy, issued } => {
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.snap_carriers.clear();
                        g.snap_passengers.clear();
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                if !issued {
                    self.snapshot_unload(group_id, battle, &members);
                }
                let empty = battle.script_unload(side, &members);
                self.scratch_members = members;
                if empty {
                    // Riders remaining on the team must begin the outward
                    // stride before another line can issue Guard or Enter.
                    let retains_riders = self.apply_unload_policy(group_id, policy);
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.index = index.saturating_add(1);
                        g.phase = Phase::Ready;
                        if g.members.is_empty() {
                            g.done = true;
                            return false;
                        }
                    }
                    return !retains_riders;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Unloading {
                        policy,
                        issued: true,
                    };
                }
                return false;
            }
            Phase::Loading => {
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                if !battle.script_load(side, &self.scratch_members, false) {
                    return false;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                return true;
            }
            Phase::WaitingFull => {
                // Member disappearance ends the team (no empty spin on a hollow roster).
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                let waiting = battle.script_any_transport_vacancies(&members);
                self.scratch_members = members;
                if waiting {
                    return false;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                return true;
            }
            Phase::Turning => {
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                if team_all_body_idle(battle, &members) {
                    self.scratch_members = members;
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.index = index.saturating_add(1);
                        g.phase = Phase::Ready;
                    }
                    return true;
                }
                self.scratch_members = members;
                return false;
            }
            Phase::Deploying { waited } => {
                return self.step_deploy_retry(group_id, battle, side, index, waited, fx);
            }
            Phase::ScriptHold | Phase::LineHold => {
                // Parked: ChangeScript Reset / failed indexed replace. No auto line-0;
                // ScriptHold exits only via a separate legitimate start (not wired yet).
                return false;
            }
            Phase::ResumePending => {
                // ChangeTeam WaitTicks(1): next tick enters Ready at line 0.
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = 0;
                    g.phase = Phase::Ready;
                }
                return true;
            }
            Phase::IronWaiting => {
                // Re-enter Ready for the next team tick only (no same-tick spin).
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Ready;
                }
                return false;
            }
            Phase::ChronoPending { advance_at } => {
                if battle.tick_count() < advance_at {
                    return false;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                return true;
            }
            Phase::AwaitingLanding => return false,
            Phase::Ready => {}
        }

        let Some(action) = self
            .scripts
            .get(script_idx)
            .and_then(|s| s.actions.get(index))
            .copied()
        else {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.done = true;
            }
            return false;
        };

        // Attack by category makes a single acquisition attempt on entry.
        // The flight's carrier is outside the roster. With no deployed
        // attackers the line completes empty, even if a target appears later.
        if in_transit && !has_members && action.kind == ACT_ATTACK {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::JumpPending { index: index + 1 };
            }
            return false;
        }

        // Team clocks and script control flow do not require an on-map
        // member. Never issue ground orders to passengers still in transit.
        if in_transit
            && !has_members
            && !matches!(
                action.kind,
                ACT_GUARD
                    | ACT_JUMP
                    | ACT_SET_LOCAL
                    | ACT_CLEAR_LOCAL
                    | ACT_SUCCESS
                    | ACT_PLAY_SPEECH
            )
        {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::AwaitingLanding;
            }
            return false;
        }
        match action.kind {
            ACT_MOVE_WAYPOINT | ACT_PATROL => {
                let Some(&(x, y)) = self.waypoints.get(&(action.param.max(0) as u32)) else {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.index = index.saturating_add(1);
                        g.phase = Phase::Ready;
                    }
                    return true;
                };
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = if action.kind == ACT_PATROL {
                        Phase::Patrolling {
                            x,
                            y,
                            issued: false,
                            contact: None,
                        }
                    } else {
                        Phase::Moving {
                            x,
                            y,
                            issued: false,
                        }
                    };
                }
                true
            }
            ACT_GUARD => {
                let secs = action.param.max(0) as u32;
                let duration = secs.saturating_mul(TICKS_PER_SECOND);
                let end_tick = battle.tick_count().saturating_add(duration);
                if self.load_members(group_id) {
                    let members = std::mem::take(&mut self.scratch_members);
                    battle.script_guard(side, &members);
                    self.scratch_members = members;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = if duration == 0 {
                        Phase::JumpPending {
                            index: index.saturating_add(1),
                        }
                    } else {
                        Phase::Guarding { end_tick }
                    };
                }
                false
            }
            ACT_JUMP => {
                let dest = action.param.max(1) as usize;
                let next = dest.saturating_sub(1);
                let next = if next == index {
                    index.saturating_add(1)
                } else {
                    next
                };
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::JumpPending { index: next };
                }
                false
            }
            ACT_SET_LOCAL | ACT_CLEAR_LOCAL => {
                let id = action.param.max(0) as u32;
                let value = action.kind == ACT_SET_LOCAL;
                if locals.insert(id, value).unwrap_or(false) != value {
                    self.local_changes.push(id);
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                    // A local change must remain observable by triggers before
                    // another line can change it. Retire completed scripts now.
                    g.done = g.index >= self.scripts[script_idx].actions.len();
                }
                false
            }
            ACT_PANIC | ACT_UNPANIC | ACT_SCATTER => {
                // Panic changes infantry state without replacing navigation.
                // Scatter issues moves, but the team never waits for arrival.
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                for &id in &self.scratch_members {
                    if action.kind == ACT_SCATTER {
                        battle.script_scatter_one(side, id, &mut |upper| self.rng.pick(upper));
                    } else {
                        battle.set_script_panic(side, id, action.kind == ACT_PANIC);
                    }
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::JumpPending { index: index + 1 };
                }
                false
            }
            ACT_FORCE_FACING => {
                // ForceFacing: issue once per member; zero-ROT snaps and may advance
                // same step; positive ROT waits without re-dispatching completed units.
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                battle.script_force_facing(side, &members, action.param);
                let idle = team_all_body_idle(battle, &members);
                self.scratch_members = members;
                if idle {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.index = index.saturating_add(1);
                        g.phase = Phase::Ready;
                    }
                    return true;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Turning;
                }
                false
            }
            ACT_ATTACK => {
                if !self.load_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                let target = self.pick_quarry_target(battle, side, &members, action.param);
                self.scratch_members = members;
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Attacking {
                        target,
                        waited: 0,
                        issued: false,
                    };
                }
                true
            }
            ACT_ATTACK_WAYPOINT => {
                let Some(g) = self.groups.get_mut(&group_id) else {
                    return false;
                };
                if g.members.is_empty() {
                    g.done = true;
                    return false;
                }
                // Resolve the correct layer once. A later occupant cannot
                // convert a fixed barrage into a tracking order.
                let cell = u32::try_from(action.param)
                    .ok()
                    .and_then(|wp| self.waypoints.get(&wp))
                    .copied();
                let target = cell.and_then(|(x, y)| battle.script_waypoint_occupant(x, y));
                g.phase = if let Some((target, (x, y))) = target.zip(cell)
                    && battle.building_covers(target, x, y)
                    && let Some(holder) = battle.structure_holder(target)
                {
                    Phase::Engaging {
                        target,
                        holder,
                        rest: 0,
                    }
                } else if let (None, Some((x, y))) = (target, cell) {
                    Phase::Bombarding {
                        x,
                        y,
                        issued: false,
                    }
                } else {
                    Phase::Attacking {
                        target: target.filter(|&id| {
                            battle.script_can_attack_target(
                                side,
                                &g.members,
                                ScriptTarget::Waypoint(id),
                            )
                        }),
                        waited: 0,
                        issued: false,
                    }
                };
                true
            }
            ACT_ASSIGN_MISSION => {
                // Terminal mission line: enter Assigning and never skip ahead.
                let mission = action.param;
                if self.load_bound_members(group_id) {
                    let members = std::mem::take(&mut self.scratch_members);
                    battle.script_assign(side, &members, mission);
                    self.scratch_members = members;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Assigning { mission, waited: 0 };
                }
                false
            }
            ACT_UNLOAD => {
                let policy = action.param.clamp(0, 3) as u8;
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Unloading {
                        policy,
                        issued: false,
                    };
                }
                true
            }
            ACT_DEPLOY => self.dispatch_deploy(group_id, battle, side, index, fx),
            ACT_LOAD => {
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.phase = Phase::Loading;
                }
                true
            }
            ACT_WAIT_FULL => {
                // Vacancy poll: hold while any bound carrier still has seats.
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                let waiting = battle.script_any_transport_vacancies(&members);
                self.scratch_members = members;
                if waiting {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.phase = Phase::WaitingFull;
                    }
                    return false;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_TRUCK_LOAD | ACT_TRUCK_UNLOAD => {
                if let Some(deploy) = fx.deploy.as_mut()
                    && self.load_bound_members(group_id)
                {
                    deploy.set_truck_load(
                        battle,
                        side,
                        &self.scratch_members,
                        action.kind == ACT_TRUCK_LOAD,
                    );
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_DELETE_TEAM => {
                if self.load_bound_members(group_id) {
                    let members = std::mem::take(&mut self.scratch_members);
                    battle.script_delete(side, &members);
                    for &uid in &members {
                        self.unit_group.remove(&uid);
                    }
                    self.scratch_members = members;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.members.clear();
                    g.join_order.clear();
                    g.done = true;
                }
                false
            }
            // Success: latch aiSucceeded; weight feedback on release / cleanup.
            // Mission drains via `drain_team_outcomes` → `record_team_outcome`.
            ACT_SUCCESS => {
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.succeeded = true;
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                false
            }
            ACT_CHANGE_SCRIPT => {
                self.apply_change_script(group_id, action.param, battle, side);
                false
            }
            ACT_CHANGE_TEAM => {
                self.apply_change_team(group_id, action.param, battle, side);
                false
            }
            ACT_CHANGE_HOUSE => {
                // Real campaign house transfer: scenario_transfer + owner register.
                // Do not detach_orders (finish_transfer would unload this script).
                // Same owner / invalid house id still advances so the line completes
                // and frees TeamType.Max on the final line for continuous replacements.
                self.apply_change_house(group_id, action.param, battle, fx);
                true
            }
            ACT_CENTER_VIEW => {
                if self.load_bound_members(group_id)
                    && let Some((id, _, _)) = team_leader(battle, &self.scratch_members)
                    && let Some((position, _)) = battle.surface_position(id)
                {
                    fx.push_camera_cue(action.param, position);
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_FLASH => {
                // Instance members only (not other same-TeamType groups); fog-safe
                // flash_until, never a hidden-unit coordinate array cue.
                if self.load_bound_members(group_id) {
                    let members = std::mem::take(&mut self.scratch_members);
                    self.scratch_ids.clear();
                    {
                        let units = battle.units();
                        for &uid in &members {
                            if battle.is_carried(uid) {
                                continue;
                            }
                            let alive = units
                                .binary_search_by_key(&uid, |u| u.id)
                                .ok()
                                .is_some_and(|i| units[i].hp > 0);
                            if alive {
                                self.scratch_ids.push(uid);
                            }
                        }
                    }
                    if let Ok(duration) = u32::try_from(action.param) {
                        fx.flashes.flash_ids(&self.scratch_ids, fx.tick, duration);
                    }
                    self.scratch_members = members;
                    self.scratch_ids.clear();
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_ATTACK_ENEMY_BUILDING | ACT_ATTACK_BUILDING_WP => {
                match self.start_building_line(group_id, action, battle, side, ordinals) {
                    Some(true) => true,
                    // A line without a target still takes its visit.
                    Some(false) => {
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.phase = Phase::JumpPending {
                                index: index.saturating_add(1),
                            };
                        }
                        false
                    }
                    None => false,
                }
            }
            ACT_FOLLOW_FRIENDLIES | ACT_SCOUT => {
                // Per-member destinations (native Follow/Scout MoveTask per unit).
                if !self.load_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                let owners = if action.kind == ACT_FOLLOW_FRIENDLIES {
                    Some(&*fx.owner_by_unit)
                } else {
                    None
                };
                let mut any = false;
                let mut anchor = (0i32, 0i32);
                for &id in &members {
                    let one = [id];
                    let dest = objectives::choose_with_owners(
                        battle,
                        side,
                        &one,
                        action,
                        &self.waypoints,
                        ordinals,
                        owners,
                    )
                    .map(|(_, x, y)| (x, y));
                    if let Some((x, y)) = dest {
                        battle.script_move(side, &[id], x, y);
                        if !any {
                            anchor = (x, y);
                        }
                        any = true;
                    }
                }
                self.scratch_members = members;
                if any {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.phase = Phase::Moving {
                            x: anchor.0,
                            y: anchor.1,
                            issued: true,
                        };
                    }
                    false
                } else {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.index = index.saturating_add(1);
                        g.phase = Phase::Ready;
                    }
                    true
                }
            }
            ACT_GATHER_ENEMY | ACT_GATHER_BASE => {
                if !self.load_members(group_id) {
                    return false;
                }
                let dest = self.rally_cell(
                    battle,
                    side,
                    &self.scratch_members,
                    action.kind == ACT_GATHER_ENEMY,
                );
                let g = self.groups.get_mut(&group_id).unwrap();
                g.phase = match dest {
                    Some(cell) => Phase::Gathering {
                        cell,
                        issued: false,
                    },
                    None => Phase::JumpPending { index: index + 1 },
                };
                dest.is_some()
            }
            ACT_MOVE_ENEMY_BUILDING | ACT_MOVE_OWN_BUILDING => {
                if !self.load_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                let dest = objectives::choose_with_owners(
                    battle,
                    side,
                    &members,
                    action,
                    &self.waypoints,
                    ordinals,
                    None,
                )
                .map(|(_, x, y)| (x, y));
                self.scratch_members = members;
                match dest {
                    Some((x, y)) => {
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.phase = Phase::Moving {
                                x,
                                y,
                                issued: false,
                            };
                        }
                        true
                    }
                    None => {
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.index = index.saturating_add(1);
                            g.phase = Phase::Ready;
                        }
                        true
                    }
                }
            }
            ACT_ENTER_NEAREST => {
                self.apply_enter_nearest(group_id, battle, side);
                false
            }
            ACT_ENTER_GRINDER
            | ACT_ENTER_TANK_BUNKER
            | ACT_ENTER_BIO_REACTOR
            | ACT_ENTER_BATTLE_BUNKER => {
                self.apply_facility_enter(group_id, battle, side, action.kind, fx);
                false
            }
            ACT_IDLE_ANIM => {
                if self.load_bound_members(group_id) {
                    let members = std::mem::take(&mut self.scratch_members);
                    battle.script_idle_anim(side, &members);
                    self.scratch_members = members;
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_MOVE_TO_SHROUD => {
                // Team-wide shroud escape: every survivor gets its own boundary cell.
                if !self.load_bound_members(group_id) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.done = true;
                    }
                    return false;
                }
                let members = std::mem::take(&mut self.scratch_members);
                let mut any = false;
                let mut anchor = (0i32, 0i32);
                for &id in &members {
                    if let Some((x, y)) = battle.script_shroud_escape(id) {
                        battle.script_move(side, &[id], x, y);
                        if !any {
                            anchor = (x, y);
                        }
                        any = true;
                    }
                }
                self.scratch_members = members;
                if any {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.phase = Phase::Moving {
                            x: anchor.0,
                            y: anchor.1,
                            issued: true,
                        };
                    }
                    false
                } else {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.index = index.saturating_add(1);
                        g.phase = Phase::Ready;
                    }
                    true
                }
            }
            ACT_PLAY_SPEECH => {
                // Leader-once indexed speech cue (DialogList index as value).
                fx.push_cue(19, action.param.max(0).to_string(), None, (0, 0));
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_PLAY_SOUND => {
                let cell = if self.load_bound_members(group_id) {
                    let members = std::mem::take(&mut self.scratch_members);
                    let cell = first_living_cell(battle, &members);
                    self.scratch_members = members;
                    cell
                } else {
                    None
                };
                fx.push_cue(99, action.param.max(0).to_string(), cell, (0, 0));
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_FIRE_SALE => {
                // Leader-once: queue house FireSale for Mission → WorldEffect.
                if let Some(h) = self.leader_house_name(group_id, fx)
                    && !self.pending_fire_sales.iter().any(|n| n == &h)
                {
                    self.pending_fire_sales.push(h);
                }
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_PLAY_ANIM => {
                let cell = if self.load_bound_members(group_id) {
                    let members = std::mem::take(&mut self.scratch_members);
                    let cell = first_living_cell(battle, &members);
                    self.scratch_members = members;
                    cell
                } else {
                    None
                };
                fx.push_cue(41, action.param.max(0).to_string(), cell, (0, 0));
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
            ACT_BEGIN_PRODUCTION => self.apply_begin_production(group_id, fx),
            ACT_IRON_CURTAIN => self.apply_iron_curtain(group_id, battle, side, fx),
            ACT_CHRONO_ATTACK_BUILDING | ACT_CHRONO_ATTACK => {
                self.apply_chrono(group_id, battle, side, action, ordinals, fx)
            }
            _ => {
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.index = index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
                true
            }
        }
    }

    /// ChangeScript (17): replace ScriptTypes by list index; clear pending; hold until a
    /// separate legitimate script start (not the next tick).
    ///
    /// Index is the `[ScriptTypes]` list order stored in `scripts` (not HashMap walk order).
    /// TODO(compat): AI-catalog / TeamType.Script-first identity merge for ByIndex operands
    /// is not applied here; campaign map `[ScriptTypes]` order only until that catalog lands.
    /// TODO(compat): upper-layer Advance / runScript that exits [`Phase::ScriptHold`] is not
    /// wired; hold persists. `start_arrival` / `attach` open new Ready groups and are not a
    /// resume signal for an existing ScriptHold instance.
    fn apply_change_script(&mut self, group_id: u32, param: i32, battle: &mut Battle, side: u8) {
        if param < 0 || (param as usize) >= self.scripts.len() {
            // Illegal index: retain script position; do not re-dispatch this line.
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::LineHold;
            }
            return;
        }
        let script = param as usize;
        // Clear pending mission orders so prior callbacks cannot consume line 0.
        if self.load_members(group_id) {
            let members = std::mem::take(&mut self.scratch_members);
            battle.script_stop(side, &members);
            self.scratch_members = members;
        }
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.script = script;
            g.index = 0;
            g.phase = Phase::ScriptHold;
            g.preload = false;
            g.snap_carriers.clear();
            g.snap_passengers.clear();
            g.deploy_retry.clear();
        }
    }

    /// Deploy (9): issue once per actionable bound member in stable roster order.
    /// Infantry toggles stance once per line; vehicles use `fx.deploy` when present.
    /// Some(true) unbinds; Some(false) enters a failure-only retry wait; None skips.
    /// TODO(compat): deployToLand / LandDeploymentTask is not modelled — no fake branch.
    fn dispatch_deploy(
        &mut self,
        group_id: u32,
        battle: &mut Battle,
        side: u8,
        index: usize,
        fx: &mut ScriptFx<'_>,
    ) -> bool {
        if !self.load_bound_members(group_id) {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.deploy_retry.clear();
                g.done = true;
            }
            return false;
        }
        let members = std::mem::take(&mut self.scratch_members);
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.deploy_retry.clear();
        }
        // Reuse scratch_ids as the morph-success detach buffer (no third Vec).
        self.scratch_ids.clear();
        for &id in &members {
            if !deploy_member_actionable(battle, side, &self.unit_group, group_id, id) {
                continue;
            }
            let kind = {
                let units = battle.units();
                match units.binary_search_by_key(&id, |u| u.id) {
                    Ok(i) => units[i].kind,
                    Err(_) => continue,
                }
            };
            if kind == KIND_INFANTRY {
                // One toggle per infantry per Deploy line — never re-issued on vehicle retry.
                let _ = battle.script_toggle_stance(side, id);
                continue;
            }
            if kind != KIND_TANK {
                continue;
            }
            // Vehicle DeploysInto morph only when the outer layer supplied context.
            let Some(ctx) = fx.deploy.as_mut() else {
                // No deploy context: lack of capability must not block continuation.
                continue;
            };
            match ctx.attempt(battle, side, id) {
                None => {}
                Some(true) => self.scratch_ids.push(id),
                Some(false) => {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.deploy_retry.push(id);
                    }
                }
            }
        }
        let detach = std::mem::take(&mut self.scratch_ids);
        if !detach.is_empty() {
            self.detach(&detach);
        }
        self.scratch_ids = detach;
        self.scratch_ids.clear();
        self.scratch_members = members;

        let has_retry = self
            .groups
            .get(&group_id)
            .is_some_and(|g| !g.deploy_retry.is_empty());
        if has_retry {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::Deploying { waited: 0 };
            }
            return false;
        }
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.deploy_retry.clear();
            g.index = index.saturating_add(1);
            g.phase = Phase::Ready;
            if g.members.is_empty() {
                g.done = true;
                return false;
            }
        }
        true
    }

    /// Cross-tick Deploy refusal wait: scrub dead/unbound ids, then retry failures only.
    fn step_deploy_retry(
        &mut self,
        group_id: u32,
        battle: &mut Battle,
        side: u8,
        index: usize,
        waited: u32,
        fx: &mut ScriptFx<'_>,
    ) -> bool {
        self.scrub_deploy_retry(group_id, battle, side);
        let empty = self
            .groups
            .get(&group_id)
            .is_none_or(|g| g.deploy_retry.is_empty());
        if empty {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.deploy_retry.clear();
                g.index = index.saturating_add(1);
                g.phase = Phase::Ready;
                if g.members.is_empty() {
                    g.done = true;
                    return false;
                }
            }
            return true;
        }
        let next = waited.saturating_add(1);
        // TODO(compat): aiTriggerDifficulty lobby path uses 1-tick waits; campaign keeps 15.
        if next < DEPLOY_RETRY_TICKS {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::Deploying { waited: next };
            }
            return false;
        }

        let retry = {
            let Some(g) = self.groups.get_mut(&group_id) else {
                return false;
            };
            std::mem::take(&mut g.deploy_retry)
        };
        self.scratch_ids.clear();
        for &id in &retry {
            if !deploy_member_actionable(battle, side, &self.unit_group, group_id, id) {
                continue;
            }
            let Some(ctx) = fx.deploy.as_mut() else {
                // Context dropped mid-wait: treat as no capability and drop the id.
                continue;
            };
            match ctx.attempt(battle, side, id) {
                None => {}
                Some(true) => self.scratch_ids.push(id),
                Some(false) => {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.deploy_retry.push(id);
                    }
                }
            }
        }
        let detach = std::mem::take(&mut self.scratch_ids);
        if !detach.is_empty() {
            self.detach(&detach);
        }
        self.scratch_ids = detach;
        self.scratch_ids.clear();
        // Reclaim the taken retry allocation.
        self.scratch_members = retry;
        self.scratch_members.clear();

        let has_retry = self
            .groups
            .get(&group_id)
            .is_some_and(|g| !g.deploy_retry.is_empty());
        if has_retry {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::Deploying { waited: 0 };
            }
            return false;
        }
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.deploy_retry.clear();
            g.index = index.saturating_add(1);
            g.phase = Phase::Ready;
            if g.members.is_empty() {
                g.done = true;
                return false;
            }
        }
        true
    }

    /// Drop Deploy retry ids that left the group, died, changed side, or boarded.
    fn scrub_deploy_retry(&mut self, group_id: u32, battle: &Battle, side: u8) {
        let mut retry = {
            let Some(g) = self.groups.get_mut(&group_id) else {
                return;
            };
            if g.deploy_retry.is_empty() {
                return;
            }
            std::mem::take(&mut g.deploy_retry)
        };
        retry.retain(|&id| {
            if self.unit_group.get(&id) != Some(&group_id) {
                return false;
            }
            if battle.is_carried(id) {
                return false;
            }
            let units = battle.units();
            units
                .binary_search_by_key(&id, |u| u.id)
                .ok()
                .is_some_and(|i| units[i].hp > 0 && units[i].side == side)
        });
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.deploy_retry = retry;
        }
    }

    /// ChangeHouse (20): transfer bound living members to the House id when it
    /// resolves and differs from the current owner. Keeps script membership and
    /// advances so a one-line ChangeHouse still releases the instance.
    fn apply_change_house(
        &mut self,
        group_id: u32,
        param: i32,
        battle: &mut Battle,
        fx: &mut ScriptFx<'_>,
    ) {
        let resolved = fx.resolve_house(param as i64);

        if let Some((slot, new_side)) = resolved {
            self.scratch_ids.clear();
            if self.load_bound_members(group_id) {
                let members = std::mem::take(&mut self.scratch_members);
                {
                    let units = battle.units();
                    for &uid in &members {
                        let alive = units
                            .binary_search_by_key(&uid, |u| u.id)
                            .ok()
                            .is_some_and(|i| units[i].hp > 0);
                        if !alive {
                            continue;
                        }
                        // Exact House identity: same side + different House still transfers.
                        if fx.owner_by_unit.get(&uid).copied() == Some(slot) {
                            continue;
                        }
                        self.scratch_ids.push(uid);
                    }
                }
                if !self.scratch_ids.is_empty() {
                    let ids = std::mem::take(&mut self.scratch_ids);
                    // scenario_transfer clears stale orders; do not detach script binding.
                    let transferred =
                        battle.scenario_transfer_to_house(&ids, new_side, Some(slot as u32));
                    for &id in &transferred {
                        // OwnerChanged only when a prior House was registered and differs.
                        let differed = fx
                            .owner_by_unit
                            .get(&id)
                            .copied()
                            .is_some_and(|old| old != slot);
                        // Owner register without detach_orders (keeps script binding).
                        fx.owner_by_unit.insert(id, slot);
                        battle.assign_mission_house(id, slot as u32);
                        if differed {
                            battle.record_campaign_event(CampaignEvent::OwnerChanged { id });
                        }
                    }
                    if !transferred.is_empty()
                        && let Some(g) = self.groups.get_mut(&group_id)
                    {
                        g.side = new_side;
                    }
                    self.scratch_ids = ids;
                }
                self.scratch_members = members;
            }
            self.scratch_ids.clear();
        }

        if let Some(g) = self.groups.get_mut(&group_id) {
            g.index = g.index.saturating_add(1);
            g.phase = Phase::Ready;
        }
    }

    /// EnterNearestOccupiableBuilding (64): each living member independently picks a
    /// globally admissible shelter by foundation-center distance (larger id wins ties),
    /// issues a real walk-in garrison order, and detaches on success. Members without a
    /// target cancel prior orders, wait one tick, then continue to the next line. An
    /// emptied instance releases TeamType.Max.
    ///
    /// TODO(compat): YR Ready/warp/playfield gates, morph/deploy-before-enter, and exact
    /// native height in rescue coords are not modelled; the house is checked when the
    /// order is given and at the door only the side.
    fn apply_enter_nearest(&mut self, group_id: u32, battle: &mut Battle, side: u8) {
        if !self.load_bound_members(group_id) {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.done = true;
            }
            return;
        }
        let members = std::mem::take(&mut self.scratch_members);
        self.scratch_ids.clear();
        // Reuse emptied scratch_members as the remain buffer (no third Vec).
        for &uid in &members {
            let alive = {
                let units = battle.units();
                units
                    .binary_search_by_key(&uid, |u| u.id)
                    .ok()
                    .is_some_and(|i| units[i].hp > 0)
            };
            if !alive || battle.is_carried(uid) {
                continue;
            }
            match find_nearest_occupiable(battle, uid) {
                Some(target) if battle.script_enter_shelter(uid, target) => {
                    self.scratch_ids.push(uid);
                }
                _ => {
                    self.scratch_members.push(uid);
                }
            }
        }
        let entered = std::mem::take(&mut self.scratch_ids);
        let mut remain = std::mem::take(&mut self.scratch_members);
        if !entered.is_empty() {
            self.detach(&entered);
        }
        // Return scratch_ids after take so capacity is not discarded.
        self.scratch_ids = entered;
        self.scratch_ids.clear();
        self.scratch_members = members;

        if remain.is_empty() {
            if let Some(g) = self.groups.get_mut(&group_id) {
                if g.members.is_empty() {
                    g.done = true;
                } else {
                    // Detached successes only; advance past this line for any stray binds.
                    g.index = g.index.saturating_add(1);
                    g.phase = Phase::Ready;
                }
            }
            // Reclaim empty remain alloc into scratch_ids.
            self.scratch_ids.append(&mut remain);
            self.scratch_ids.clear();
            return;
        }

        // No target: cancel old commands (clears garrison_target via script_stop).
        battle.script_stop(side, &remain);
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.phase = Phase::JumpPending {
                index: g.index.saturating_add(1),
            };
        }
        // Reclaim remain alloc into scratch_ids after stop consumes the ids.
        self.scratch_ids.append(&mut remain);
        self.scratch_ids.clear();
    }

    /// ChangeTeam (18): replace TeamTypes by list index; transfer living same-side members.
    fn apply_change_team(&mut self, group_id: u32, param: i32, battle: &mut Battle, side: u8) {
        if param < 0 || (param as usize) >= self.team_order.len() {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::LineHold;
            }
            return;
        }
        let team_key = self.team_order[param as usize].clone();
        let recruit_owner = self.recruit_owner(group_id);
        let Some(team_ref) = self.teams.get(&team_key).cloned() else {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::LineHold;
            }
            return;
        };
        let Some(script) = team_ref.script else {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::LineHold;
            }
            return;
        };
        if self
            .scripts
            .get(script)
            .is_none_or(|s| s.actions.is_empty() && team_ref.tag.is_none())
        {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::LineHold;
            }
            return;
        }
        if self.next_group == 0 {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.phase = Phase::LineHold;
            }
            return;
        }

        // Snapshot roster before releasing the old instance.
        self.scratch_members.clear();
        if let Some(g) = self.groups.get(&group_id) {
            for &uid in &g.members {
                if self.unit_group.get(&uid) == Some(&group_id) {
                    self.scratch_members.push(uid);
                }
            }
        }
        let mut members = std::mem::take(&mut self.scratch_members);
        // Transfer in reverse encounter order (Add_Member walks reverse).
        members.reverse();
        battle.script_stop(side, &members);

        // Drop dead / wrong-side members. TaskForce name slots are not available
        // on Battle::Unit, so type-count filtering is deferred.
        // TODO(compat): replaceTeamInstance TaskForce slot / object-name acceptance,
        // canAddTeamMember gates, and formingFromChangeTeam recruitment until unit
        // type identity is visible to this interpreter.
        {
            let units = battle.units();
            members.retain(|&uid| {
                units
                    .binary_search_by_key(&uid, |u| u.id)
                    .ok()
                    .is_some_and(|i| units[i].hp > 0 && units[i].side == side)
            });
        }

        for &uid in &members {
            self.unit_group.remove(&uid);
        }
        let mut join_order = Vec::new();
        if let Some(g) = self.groups.get_mut(&group_id) {
            join_order = std::mem::take(&mut g.join_order);
            if !g.done
                && let Some(c) = self.active_by_team.get_mut(g.team_idx as usize)
            {
                *c = c.saturating_sub(1);
            }
            g.members.clear();
            g.done = true;
            // ChangeTeam handoff is not an AITrigger success/failure event.
            g.weight_on_drop = false;
            g.phase = Phase::LineHold;
            g.snap_carriers.clear();
            g.snap_passengers.clear();
            g.deploy_retry.clear();
        }

        let new_id = self.next_group;
        self.next_group = self.next_group.checked_add(1).unwrap_or(0);
        // Restore forward member order for stable flash / bind lists.
        members.reverse();
        members.sort_unstable();
        join_order.retain(|id| members.binary_search(id).is_ok());
        for &uid in &members {
            self.unit_group.insert(uid, new_id);
            team_ref.assign(&mut self.recruitment, uid);
            if team_ref.tag.is_some() {
                self.pending_tags.push((new_id, uid, team_ref.idx));
            }
        }
        let team_idx = team_ref.idx;
        self.groups.insert(
            new_id,
            Group {
                assembly: Assembly::Ready,
                lost_member: false,
                team: team_key,
                team_idx,
                recruit_owner,
                side,
                script,
                index: 0,
                phase: Phase::ResumePending,
                members,
                join_order,
                done: false,
                preload: false,
                in_transit: false,
                guard_drops: Vec::new(),
                snap_carriers: Vec::new(),
                snap_passengers: Vec::new(),
                deploy_retry: Vec::new(),
                suspended_movers: Vec::new(),
                succeeded: false,
                weight_on_drop: true,
                born_seq: 0,
            },
        );
        if let Some(c) = self.active_by_team.get_mut(team_idx as usize) {
            *c = c.saturating_add(1);
        }
        self.scratch_members.clear();
    }

    /// Capture carriers and cabin members for unload policy once boarding ends.
    fn snapshot_unload(&mut self, group_id: u32, battle: &Battle, members: &[u32]) {
        let Some(g) = self.groups.get_mut(&group_id) else {
            return;
        };
        g.snap_carriers.clear();
        g.snap_passengers.clear();
        for &id in members {
            if battle.script_carrier(id) {
                g.snap_carriers.push(id);
            }
            if battle.is_carried(id) {
                g.snap_passengers.push(id);
            }
        }
    }

    /// Detach snapshotted members per unload policy bits (0 keep all, 1 passengers,
    /// 2 transports, 3 both). Detach only — units stay on the map.
    fn apply_unload_policy(&mut self, group_id: u32, policy: u8) -> bool {
        let (carriers, passengers) = {
            let Some(g) = self.groups.get_mut(&group_id) else {
                return false;
            };
            (
                std::mem::take(&mut g.snap_carriers),
                std::mem::take(&mut g.snap_passengers),
            )
        };
        let retains_riders = policy & 1 == 0 && !passengers.is_empty();
        self.scratch_members.clear();
        if policy & 1 != 0 {
            for &id in &passengers {
                if self.unit_group.get(&id) == Some(&group_id) {
                    self.scratch_members.push(id);
                }
            }
        }
        if policy & 2 != 0 {
            for &id in &carriers {
                if self.unit_group.get(&id) == Some(&group_id) {
                    self.scratch_members.push(id);
                }
            }
        }
        let drop = std::mem::take(&mut self.scratch_members);
        if !drop.is_empty() {
            self.detach(&drop);
        }
        self.scratch_members = drop;
        self.scratch_members.clear();
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.snap_carriers = carriers;
            g.snap_carriers.clear();
            g.snap_passengers = passengers;
            g.snap_passengers.clear();
        }
        retains_riders
    }

    /// Resolve leader house name for FireSale (30).
    fn leader_house_name(&self, group_id: u32, fx: &ScriptFx<'_>) -> Option<String> {
        let slot = {
            let g = self.groups.get(&group_id)?;
            let mut found: Option<usize> = None;
            for &id in &g.members {
                if self.unit_group.get(&id) != Some(&group_id) {
                    continue;
                }
                if let Some(&s) = fx.owner_by_unit.get(&id) {
                    found = Some(s);
                    break;
                }
            }
            found?
        };
        for (name, &idx) in fx.house_pop_index {
            if idx == slot {
                return Some(name.clone());
            }
        }
        None
    }
}

/// Pick the nearest admissible shelter for script 64. One roster pass; scalar best only.
fn find_nearest_occupiable(battle: &Battle, unit_id: u32) -> Option<u32> {
    let units = battle.units();
    let ui = units.binary_search_by_key(&unit_id, |u| u.id).ok()?;
    if !units[ui].has_combat_position() {
        return None;
    }
    let origin = rescue_center(battle, &units[ui]);
    let mut best_id: Option<u32> = None;
    let mut best_dist = u32::MAX;
    for b in units {
        if b.hp <= 0 || b.kind != KIND_BASE || b.id == unit_id {
            continue;
        }
        if !battle.script_shelter_open(unit_id, b.id) {
            continue;
        }
        let dist = native_team_distance(origin, rescue_center(battle, b));
        let take = match best_id {
            None => true,
            Some(cur) => dist < best_dist || (dist == best_dist && b.id > cur),
        };
        if take {
            best_id = Some(b.id);
            best_dist = dist;
        }
    }
    best_id
}

/// Foundation / cell center in leptons: `x*256 + w*128` (Building center offset +
/// tile origin). Infantry uses the same 1×1 cell-center formula.
/// TODO(compat): terrain height (*104 tile height) and infantry subcell offsets
/// are not modelled; replace when nativeRescueObjectCoords height/subcell land.
pub(super) fn rescue_center(battle: &Battle, u: &rera21_sim::battle::Unit) -> (i32, i32, i32) {
    let (w, h) = if u.kind == KIND_BASE {
        battle.structure_size(u.id).unwrap_or((1, 1))
    } else {
        (1, 1)
    };
    let cx =
        u.x.saturating_mul(256)
            .saturating_add(w.saturating_mul(128));
    let cy =
        u.y.saturating_mul(256)
            .saturating_add(h.saturating_mul(128));
    (cx, cy, 0)
}

pub(super) fn native_team_distance(from: (i32, i32, i32), to: (i32, i32, i32)) -> u32 {
    let dx = i64::from(to.0).saturating_sub(i64::from(from.0));
    let dy = i64::from(to.1).saturating_sub(i64::from(from.1));
    let dz = i64::from(to.2).saturating_sub(i64::from(from.2));
    let sq = dx
        .saturating_mul(dx)
        .saturating_add(dy.saturating_mul(dy))
        .saturating_add(dz.saturating_mul(dz));
    if sq <= 0 {
        return 0;
    }
    // TODO(compat): nativeSqrtApprox (float-bit chopped root) not modelled;
    // std integer isqrt until the approx table/bit path is wired.
    (sq as u64).isqrt() as u32
}

/// Members holding a drain station can keep firing their primary weapon.
/// Their contact must not hold up new assignments for the rest of the team.
/// A fully committed group still waits for its current orders to settle.
fn attackers_idle(battle: &Battle, members: &[u32]) -> bool {
    let mut available = false;
    for &id in members {
        if battle.is_carried(id) || battle.is_draining(id) {
            continue;
        }
        if !battle.script_move_settled(id) {
            return false;
        }
        available = true;
    }
    available || team_all_idle(battle, members)
}

fn team_all_idle(battle: &Battle, members: &[u32]) -> bool {
    if members.is_empty() {
        return false;
    }
    for &id in members {
        if battle.is_carried(id) {
            continue;
        }
        if !battle.script_move_settled(id) {
            return false;
        }
    }
    // Cabin-only members are ignored so move / attack lines are not stuck.
    true
}

/// A line that sends the whole team to one cell ends when every member has
/// arrived there.
fn team_arrived(battle: &Battle, members: &[u32], goal: (i32, i32), stray: u32) -> bool {
    !members.is_empty()
        && members
            .iter()
            .all(|&id| battle.is_carried(id) || battle.script_arrived(id, goal, stray))
}

/// A fighter goes home from the waypoint, which does not complete the line.
/// It flies there again until it is lost.
fn send_fighters_back(
    battle: &mut Battle,
    side: u8,
    members: &[u32],
    goal: (i32, i32),
    stray: u32,
) {
    for &id in members {
        if battle.script_flight_home(id) && !battle.script_arrived(id, goal, stray) {
            battle.script_move(side, &[id], goal.0, goal.1);
        }
    }
}

fn team_all_body_idle(battle: &Battle, members: &[u32]) -> bool {
    if members.is_empty() {
        return false;
    }
    for &id in members {
        if battle.is_carried(id) {
            continue;
        }
        if !battle.body_turn_idle(id) {
            return false;
        }
    }
    true
}

/// Living, same-side, still-bound, not-carried member eligible for a Deploy order.
fn deploy_member_actionable(
    battle: &Battle,
    side: u8,
    unit_group: &HashMap<u32, u32>,
    group_id: u32,
    id: u32,
) -> bool {
    if unit_group.get(&id) != Some(&group_id) {
        return false;
    }
    if battle.is_carried(id) {
        return false;
    }
    let units = battle.units();
    let Ok(i) = units.binary_search_by_key(&id, |u| u.id) else {
        return false;
    };
    units[i].hp > 0 && units[i].side == side
}

fn target_alive(battle: &Battle, id: u32) -> bool {
    let units = battle.units();
    units
        .binary_search_by_key(&id, |u| u.id)
        .is_ok_and(|i| units[i].has_combat_position())
}

/// Static target properties are indexed once by the final type catalog.
/// Garrison occupancy and diplomacy are evaluated when a target is needed.
#[derive(Default, Clone, Copy)]
struct Quarry {
    harvester: bool,
    factory: bool,
    armed: bool,
    power: bool,
    shelter: bool,
    needs_engineer: bool,
}

impl Teams {
    fn pick_quarry_target(
        &self,
        battle: &mut Battle,
        side: u8,
        members: &[u32],
        quarry: i32,
    ) -> Option<u32> {
        battle.script_quarry_target(side, members, &self.leadership, |battle, u, index| {
            let profile = index
                .and_then(|i| self.quarry.get(usize::from(i)))
                .copied()
                .unwrap_or_default();
            match quarry {
                0 | 1 | 8 => true,
                2 => u.kind == KIND_BASE,
                3 => u.kind == KIND_TANK && profile.harvester,
                4 => u.kind == KIND_INFANTRY,
                // The vehicle roster includes parked aircraft and wing hosts.
                // Jumpjets are filtered by their altitude in the team search.
                5 => u.kind == KIND_TANK && !battle.aircraft_airborne(u.id),
                6 => u.kind == KIND_BASE && profile.factory,
                7 => {
                    u.kind == KIND_BASE
                        && (profile.armed || (profile.shelter && battle.cargo_count(u.id) > 0))
                }
                9 => u.kind == KIND_BASE && profile.power,
                10 => u.kind == KIND_BASE && profile.shelter,
                11 => u.kind == KIND_BASE && profile.needs_engineer,
                _ => false,
            }
        })
    }
}

pub(super) fn team_anchor(battle: &Battle, members: &[u32]) -> (i32, i32) {
    first_living_cell(battle, members).unwrap_or((0, 0))
}

/// Cell of the first living on-map member (CenterViewOnTeam leader tile).
fn first_living_cell(battle: &Battle, members: &[u32]) -> Option<(i32, i32)> {
    team_leader(battle, members).map(|(_, x, y)| (x, y))
}

/// First living on-map member, as `(id, x, y)`. The team acts for its house.
pub(super) fn team_leader(battle: &Battle, members: &[u32]) -> Option<(u32, i32, i32)> {
    let units = battle.units();
    for &id in members {
        if battle.is_carried(id) {
            continue;
        }
        if let Ok(i) = units.binary_search_by_key(&id, |u| u.id)
            && units[i].has_combat_position()
        {
            return Some((id, units[i].x, units[i].y));
        }
    }
    None
}

struct SectionIndex<'a> {
    map: HashMap<String, &'a [(String, String)]>,
}

impl<'a> SectionIndex<'a> {
    fn new(sections: &'a super::Sections) -> Self {
        let mut map = HashMap::new();
        for (name, entries) in sections {
            map.insert(normalize(name), entries.as_slice());
        }
        Self { map }
    }

    fn get(&self, name: &str) -> Option<&'a [(String, String)]> {
        self.map.get(&normalize(name)).copied()
    }
}

fn read_scripts(index: &SectionIndex<'_>) -> (Vec<ScriptDef>, HashMap<String, usize>) {
    let mut scripts = Vec::new();
    let mut ids = HashMap::new();
    let Some(list) = index.get("ScriptTypes") else {
        return (scripts, ids);
    };
    for (_, id) in list {
        let id = id.trim();
        if id.is_empty() || is_none(id) {
            continue;
        }
        let key = normalize(id);
        if ids.contains_key(&key) {
            continue;
        }
        let actions = index.get(id).map(read_script_actions).unwrap_or_default();
        ids.insert(key, scripts.len());
        scripts.push(ScriptDef { actions });
    }
    (scripts, ids)
}

pub(crate) fn read_script_actions(entries: &[(String, String)]) -> Vec<Action> {
    let mut out = Vec::new();
    for slot in 0..MAX_SCRIPT_SLOTS {
        let Some(raw) = entry(entries, &slot.to_string()) else {
            continue;
        };
        let mut parts = raw.splitn(2, ',');
        let kind = match parse_i64(parts.next().unwrap_or("")) {
            Some(n) if (0..i64::from(i32::MAX)).contains(&n) => n as u32,
            _ => continue,
        };
        let param = parse_i64(parts.next().unwrap_or("0")).unwrap_or(0);
        let param = param.clamp(i32::MIN as i64 + 1, i32::MAX as i64) as i32;
        out.push(Action { kind, param });
    }
    out
}

fn read_team_scripts(
    index: &SectionIndex<'_>,
    script_ids: &HashMap<String, usize>,
) -> (HashMap<String, TeamScriptRef>, Vec<String>) {
    let mut teams = HashMap::new();
    let mut team_order = Vec::new();
    let Some(list) = index.get("TeamTypes") else {
        return (teams, team_order);
    };
    for (_, id) in list {
        let id = id.trim();
        if id.is_empty() || is_none(id) {
            continue;
        }
        let key = normalize(id);
        if teams.contains_key(&key) {
            continue;
        }
        let entries = index.get(id);
        let script = entries.and_then(|entries| {
            let raw = entry(entries, "Script")?.trim();
            if raw.is_empty() || is_none(raw) {
                return None;
            }
            script_ids.get(&normalize(raw)).copied()
        });
        let full = entries
            .and_then(|entries| entry(entries, "Full"))
            .is_some_and(parse_bool_flag);
        let idx = team_order.len() as u32;
        team_order.push(key.clone());
        let capture_decision = entries
            .and_then(|fields| entry(fields, "MindControlDecision"))
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        let field = |name: &str| entries.and_then(|rows| entry(rows, name));
        let mut group = field("Group")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(-1);
        if group == -1 {
            group = field("TaskForce")
                .and_then(|tf| index.get(tf))
                .and_then(|rows| entry(rows, "Group"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(-1);
        }
        let priority = field("Priority")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(7);
        let base_defense = field("IsBaseDefense").is_some_and(parse_bool_flag);
        let members_recruitable = field("AreTeamMembersRecruitable").is_none_or(parse_bool_flag);
        teams.insert(
            key,
            TeamScriptRef {
                idx,
                script,
                full,
                tag: field("Tag")
                    .map(normalize)
                    .filter(|key| !key.is_empty() && !is_none(key)),
                on_trans_only: field("OnTransOnly").is_some_and(parse_bool_flag),
                capture_decision,
                aggressive: field("Aggressive").is_some_and(parse_bool_flag),
                suicide: field("Suicide").is_some_and(parse_bool_flag),
                group,
                priority,
                members_recruitable,
                base_defense,
            },
        );
    }
    (teams, team_order)
}

fn parse_bool_flag(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    matches!(t.as_bytes()[0].to_ascii_uppercase(), b'1' | b'T' | b'Y')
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

fn parse_i64(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<i64>().ok()
}

#[cfg(test)]
mod tests;
