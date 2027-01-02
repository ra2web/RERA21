//! TeamType script facility enter (60–63) and cross-tick seek completion.
//! Mirrors baseline queueTeamBuildingEntry: success detaches; miss waits one tick
//! then advances. Grinder / absorb seeks continue after detach until consumed or boarded.
//! Marks are required for 60–62 — unmarked own buildings are never grinders/docks/absorb.

use rera21_sim::battle::{Battle, KIND_BASE};

use super::{ScriptFx, Teams};

/// EnterGrinder
pub(super) const ACT_ENTER_GRINDER: u32 = 60;
/// EnterTankBunker
pub(super) const ACT_ENTER_TANK_BUNKER: u32 = 61;
/// EnterBioReactor
pub(super) const ACT_ENTER_BIO_REACTOR: u32 = 62;
/// EnterBattleBunker
pub(super) const ACT_ENTER_BATTLE_BUNKER: u32 = 63;

/// AbilityProfile-derived marks for one building id (sparse; absent → reject 60–62).
#[derive(Clone, Copy, Default)]
pub(in crate::mission) struct FacilityMark {
    pub grinding: bool,
    pub bunker: bool,
    pub infantry_absorb: bool,
    pub unit_absorb: bool,
    pub battle_bunker: bool,
}

/// Construct a facility mark from AbilityProfile bits (mission / rules wiring).
pub(in crate::mission) fn facility_mark(
    grinding: bool,
    bunker: bool,
    infantry_absorb: bool,
    unit_absorb: bool,
    battle_bunker: bool,
) -> FacilityMark {
    FacilityMark {
        grinding,
        bunker,
        infantry_absorb,
        unit_absorb,
        battle_bunker,
    }
}

impl FacilityMark {
    pub(super) fn pack(self) -> u8 {
        let mut m = 0u8;
        if self.grinding {
            m |= 1;
        }
        if self.bunker {
            m |= 2;
        }
        if self.infantry_absorb {
            m |= 4;
        }
        if self.unit_absorb {
            m |= 8;
        }
        if self.battle_bunker {
            m |= 16;
        }
        m
    }
}

/// Detached facility seek that still needs grind consume / absorb board completion.
#[derive(Clone, Copy)]
pub(super) struct FacilitySeek {
    pub unit: u32,
    pub building: u32,
    pub kind: u8,
    pub side: u8,
    pub marks: u8,
}

impl Teams {
    /// Register AbilityProfile marks for a living building (outer Rules wiring).
    pub(in crate::mission) fn mark_facility(&mut self, id: u32, mark: FacilityMark) {
        if mark.pack() == 0 {
            self.facility_marks.remove(&id);
        } else {
            self.facility_marks.insert(id, mark);
        }
    }

    /// EnterGrinder / EnterTankBunker / EnterBioReactor / EnterBattleBunker (60–63).
    ///
    /// Each living bound member independently picks a nearest admissible building,
    /// issues a real enter order, and detaches on success. Members without a target
    /// cancel prior orders, wait one tick, then continue. Emptied instances release.
    pub(super) fn apply_facility_enter(
        &mut self,
        group_id: u32,
        battle: &mut Battle,
        side: u8,
        kind: u32,
        fx: &ScriptFx<'_>,
    ) {
        let kind_u8 = kind as u8;
        if !matches!(
            kind,
            ACT_ENTER_GRINDER
                | ACT_ENTER_TANK_BUNKER
                | ACT_ENTER_BIO_REACTOR
                | ACT_ENTER_BATTLE_BUNKER
        ) {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.index = g.index.saturating_add(1);
                g.phase = super::Phase::Ready;
            }
            return;
        }
        if !self.load_bound_members(group_id) {
            if let Some(g) = self.groups.get_mut(&group_id) {
                g.done = true;
            }
            return;
        }
        let members = std::mem::take(&mut self.scratch_members);
        self.scratch_ids.clear();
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
            match find_facility_target(battle, self, fx, uid, kind_u8) {
                Some(target) => {
                    let marks = self
                        .facility_marks
                        .get(&target)
                        .copied()
                        .unwrap_or_default()
                        .pack();
                    if battle.script_facility_enter(side, uid, target, kind_u8, marks) {
                        self.scratch_ids.push(uid);
                        // Grinder / absorb may still need cross-tick completion.
                        if matches!(kind, ACT_ENTER_GRINDER | ACT_ENTER_BIO_REACTOR)
                            && !battle.is_carried(uid)
                            && !battle.entry_pending_unit(uid)
                        {
                            self.facility_seeks.push(FacilitySeek {
                                unit: uid,
                                building: target,
                                kind: kind_u8,
                                side,
                                marks,
                            });
                        }
                    } else {
                        self.scratch_members.push(uid);
                    }
                }
                None => {
                    self.scratch_members.push(uid);
                }
            }
        }
        let entered = std::mem::take(&mut self.scratch_ids);
        let mut remain = std::mem::take(&mut self.scratch_members);
        if !entered.is_empty() {
            // Immediate grind consume when already adjacent at issue time.
            if kind == ACT_ENTER_GRINDER {
                for &uid in &entered {
                    if let Some(idx) = self.facility_seeks.iter().position(|s| s.unit == uid) {
                        let seek = self.facility_seeks[idx];
                        if battle.script_facility_adjacent(uid, seek.building)
                            && battle.script_grind_consume(side, uid, seek.building)
                        {
                            self.facility_seeks.swap_remove(idx);
                        }
                    }
                }
            }
            self.detach(&entered);
        }
        self.scratch_ids = entered;
        self.scratch_ids.clear();
        self.scratch_members = members;

        if remain.is_empty() {
            if let Some(g) = self.groups.get_mut(&group_id) {
                if g.members.is_empty() {
                    g.done = true;
                } else {
                    g.index = g.index.saturating_add(1);
                    g.phase = super::Phase::Ready;
                }
            }
            self.scratch_ids.append(&mut remain);
            self.scratch_ids.clear();
            return;
        }

        battle.script_stop(side, &remain);
        if let Some(g) = self.groups.get_mut(&group_id) {
            g.phase = super::Phase::JumpPending {
                index: g.index.saturating_add(1),
            };
        }
        self.scratch_ids.append(&mut remain);
        self.scratch_ids.clear();
    }

    /// Advance detached facility seeks (grind consume / absorb board) each team tick.
    pub(super) fn tick_facility_seeks(&mut self, battle: &mut Battle) {
        if self.facility_seeks.is_empty() {
            return;
        }
        let seeks = std::mem::take(&mut self.facility_seeks);
        for seek in seeks {
            let alive = {
                let units = battle.units();
                units
                    .binary_search_by_key(&seek.unit, |u| u.id)
                    .ok()
                    .is_some_and(|i| units[i].hp > 0)
            };
            if !alive {
                continue;
            }
            if battle.is_carried(seek.unit) {
                continue;
            }
            let building_ok = {
                let units = battle.units();
                units
                    .binary_search_by_key(&seek.building, |u| u.id)
                    .ok()
                    .is_some_and(|i| units[i].hp > 0 && units[i].kind == KIND_BASE)
            };
            if !building_ok {
                continue;
            }
            match seek.kind {
                k if k == ACT_ENTER_GRINDER as u8 => {
                    if battle.script_facility_adjacent(seek.unit, seek.building) {
                        let _ = battle.script_grind_consume(seek.side, seek.unit, seek.building);
                    } else {
                        let _ = battle.script_facility_enter(
                            seek.side,
                            seek.unit,
                            seek.building,
                            seek.kind,
                            seek.marks,
                        );
                        self.facility_seeks.push(seek);
                    }
                }
                k if k == ACT_ENTER_BIO_REACTOR as u8
                    && battle.script_facility_ok(
                        seek.unit,
                        seek.building,
                        seek.kind,
                        seek.marks,
                    ) =>
                {
                    let _ = battle.script_facility_enter(
                        seek.side,
                        seek.unit,
                        seek.building,
                        seek.kind,
                        seek.marks,
                    );
                    if !battle.is_carried(seek.unit) {
                        self.facility_seeks.push(seek);
                    }
                }
                _ => {}
            }
        }
    }
}

fn find_facility_target(
    battle: &Battle,
    teams: &Teams,
    fx: &ScriptFx<'_>,
    unit_id: u32,
    kind: u8,
) -> Option<u32> {
    let units = battle.units();
    let ui = units.binary_search_by_key(&unit_id, |u| u.id).ok()?;
    if !units[ui].has_combat_position() {
        return None;
    }
    let origin = super::rescue_center(battle, &units[ui]);
    let own_garrison = kind == ACT_ENTER_BATTLE_BUNKER as u8;
    let mut best_id: Option<u32> = None;
    let mut best_dist = u32::MAX;
    // Only the infantry bunker can be unmarked. For the other facilities
    // visit the sparse marks directly. The distance and id fully break ties.
    let mut consider = |bi: usize| {
        let bid = units[bi].id;
        let marks = teams
            .facility_marks
            .get(&bid)
            .copied()
            .unwrap_or_default()
            .pack();
        if own_garrison {
            if !facility_owner_ok(battle, fx, unit_id, bid, units[bi].side) {
                return;
            }
        } else if units[bi].side != units[ui].side {
            return;
        }
        if !battle.script_facility_ok(unit_id, bid, kind, marks) {
            return;
        }
        let dist = super::native_team_distance(origin, super::rescue_center(battle, &units[bi]));
        let take = match best_id {
            None => true,
            Some(cur) => dist < best_dist || (dist == best_dist && bid > cur),
        };
        if take {
            best_id = Some(bid);
            best_dist = dist;
        }
    };
    if own_garrison {
        for (bi, b) in units.iter().enumerate() {
            if b.kind == KIND_BASE && b.hp > 0 {
                consider(bi);
            }
        }
    } else {
        for &bid in teams.facility_marks.keys() {
            if let Ok(bi) = units.binary_search_by_key(&bid, |u| u.id) {
                consider(bi);
            }
        }
    }
    best_id
}

fn facility_owner_ok(
    battle: &Battle,
    fx: &ScriptFx<'_>,
    unit_id: u32,
    building_id: u32,
    building_side: u8,
) -> bool {
    match (
        fx.owner_by_unit.get(&unit_id).copied(),
        fx.owner_by_unit.get(&building_id).copied(),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => {
            let units = battle.units();
            let Ok(ui) = units.binary_search_by_key(&unit_id, |u| u.id) else {
                return false;
            };
            units[ui].side == building_side
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FacilityMark;

    #[test]
    fn facility_mark_pack_bits() {
        let m = FacilityMark {
            grinding: true,
            bunker: true,
            infantry_absorb: true,
            unit_absorb: false,
            battle_bunker: true,
        };
        assert_eq!(m.pack(), 1 | 2 | 4 | 16);
        assert_eq!(FacilityMark::default().pack(), 0);
    }
}
