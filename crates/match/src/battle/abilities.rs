//! Match-side unit ability binding and tick glue.
//! Translates once-parsed [`Rules`] ability / general tables into
//! `rera21_sim::battle` ability clocks. Sim owns state machines; this layer
//! owns type-index maps, power-center rebuilds, and spawn drains.
//!
//! # Integrator wiring
//! Owned by [`super::bindings::SessionBindings`] (open / prepare / settle / drain).
//! [`Self::prepare_tick`] before [`Battle::tick`], [`Self::settle_after_sim`]
//! after — never a second `tick_abilities`. Session drains mutations / survivors /
//! delayed once after settle and spawns via reinforce + bind_unit.
//!
//! House self-heal stacking remains in [`super::facilities`]; this module does
//! not duplicate InfantryGainSelfHeal ticks.

use std::collections::HashMap;

use rera21_sim::battle::{
    AbilityGlobals, AbilityPulse, Battle, CombatDamage, CrewTables, DelayedSpawn, GunnerMode,
    KIND_BASE, KIND_INFANTRY, KIND_TANK, Landing, LocomotorKind, MutationJob, Passing,
    RepairGlobals as SimRepairGlobals, SurvivorPlan, UnitAbilityBind, VeteranLevel,
};

use super::UnitMeta;
use crate::rules::{AbilityProfile, CountrySide, General, RepairGlobals, Rules, Techno};

pub(super) fn grazing_idle(type_id: &str) -> bool {
    type_id.eq_ignore_ascii_case("COW")
}

impl super::BattleSession {
    pub fn inactive_brightness(&self, id: u32) -> Option<u16> {
        if !self.unit_offline(id) {
            return None;
        }
        Some(self.rules.as_ref()?.powered_dim_256)
    }

    pub fn lost_player_control_center(&self) -> bool {
        self.bindings.abilities().pulses().iter().any(|pulse| {
            if let AbilityPulse::PowerOffline {
                id,
                offline: true,
                from_center: true,
            } = *pulse
            {
                return self
                    .battle
                    .as_ref()
                    .and_then(|battle| super::unit_by_sorted_id(battle.units(), id))
                    .is_some_and(|u| u.side == super::SIDE_PLAYER);
            }
            false
        })
    }

    pub fn newly_deactivated(&self) -> impl Iterator<Item = u32> + '_ {
        self.bindings
            .abilities()
            .pulses()
            .iter()
            .filter_map(|pulse| match *pulse {
                AbilityPulse::PowerOffline {
                    id, offline: true, ..
                } => Some(id),
                _ => None,
            })
    }

    /// A placed sentry's current idle sequence and simulation age. Slot zero
    /// means Ready; None leaves other infantry on their own animation path.
    pub fn sentry_idle(&self, id: u32) -> Option<(u8, u32)> {
        let battle = self.battle.as_ref()?;
        let action = battle.sentry_idle(id)?;
        let unit = super::unit_by_sorted_id(battle.units(), id)?;
        super::unit_visible(unit, self.vision.as_ref(), battle).then_some(action)
    }
}

/// Per-session ability binder.
#[derive(Default)]
pub(super) struct SessionAbilities {
    /// Lowercased type id → techno index (rules ability table key).
    type_index: HashMap<String, u16>,
    /// Techno index → packed type_key used by PoweredUnit / PowersUnit match.
    type_keys: HashMap<u16, u16>,
    /// Next monotonic type_key allocator (1..).
    next_key: u16,
    /// PowersUnit target name (lower) → type_key of the powered vehicle class.
    powers_lookup: HashMap<String, u16>,
    globals: AbilityGlobals,
    crew_prices: Vec<Option<(super::factory::PriceBook, u8)>>,
    /// Scratch drains.
    mutations: Vec<MutationJob>,
    survivors: Vec<SurvivorPlan>,
    delayed: Vec<DelayedSpawn>,
    /// Last observed pulses (cleared each tick after read).
    pulses: Vec<AbilityPulse>,
    /// Player combatant faction (0 Allied / 1 Soviet / 2 Yuri) for crew side tables.
    player_faction: u8,
    /// Optional `[Countries]` id for side-0 CountrySide resolution.
    player_country: Option<String>,
    seat_countries: Vec<(u8, String)>,
    mission_countries: Vec<(u32, String)>,
    /// House power grid online (from Factory::control_powered).
    grid_powered: bool,
    /// Bound mutation infantry type index + 1 (0 = unset).
    mutation_type: u16,
    /// Bound mutation animation duration in ticks (0 = gated off).
    mutation_duration: u32,
}

impl SessionAbilities {
    /// Build globals + type indexes from rules; push globals into the battle.
    #[cfg(test)]
    pub(super) fn new(
        rules: Option<&Rules>,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
    ) -> Self {
        let mut session = Self::from_rules(rules, battle, 0, None, true);
        session.rebind_roster(battle, meta, rules);
        battle.detection_set_power(super::SIDE_PLAYER, true);
        session
    }

    /// Load the type tables before binding house-specific defaults to the roster.
    pub(super) fn from_rules(
        rules: Option<&Rules>,
        battle: &mut Battle,
        player_faction: u8,
        player_country: Option<&str>,
        grid_powered: bool,
    ) -> Self {
        let mut session = Self {
            player_faction,
            player_country: player_country
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            grid_powered,
            ..Self::default()
        };
        if let Some(rules) = rules {
            session.ingest_rules(rules);
            let crew = session.globals.crew;
            battle.set_crew_types(
                [
                    crew.allied_crew,
                    crew.soviet_crew,
                    crew.third_crew,
                    crew.engineer,
                    crew.technician,
                ]
                .into_iter()
                .filter_map(|key| {
                    let t = session.techno_for_type_key(rules, key)?;
                    (t.kind == KIND_INFANTRY).then_some((key, t.strength.max(1), t.mobility))
                }),
            );
            battle.set_rotor_hunt_ticks(rules.general.hunt_ticks);
            battle.set_infantry_attack_ticks(rules.general.attack_ticks);
            battle.set_sabotage_ticks(rules.general.sabotage_ticks);
            battle.set_ingress_ticks(rules.general.capture_ticks, rules.general.enter_ticks);
            battle.set_unload_ticks(rules.general.unload_ticks);
            let cfg = &rules.general.prism;
            let support = rules.get(&cfg.type_id).and_then(|tower| {
                let secondary = tower.secondary.as_ref()?;
                let secondary_laser = secondary.ballistics.laser_id.checked_sub(1)?;
                let profile = rules.weapons.lasers.get(secondary_laser as usize)?;
                Some(rera21_sim::battle::PrismSupport {
                    type_key: *session.type_keys.get(&tower.index)?,
                    fire_up: cfg.fire_up,
                    animated_fire: cfg.animated_fire,
                    range_256: secondary.range_256.max(0) as u32,
                    height: cfg.support_height,
                    max: cfg.support_max,
                    modifier_1000: cfg.support_modifier_1000,
                    duration: cfg.support_duration.unwrap_or(profile.duration),
                    delay: cfg.support_delay.unwrap_or(secondary.rof),
                })
            });
            battle.set_fire_profiles(&rules.weapons.fire);
            battle.set_laser_profiles(&rules.weapons.lasers, support);
            battle.set_projectile_payloads(&rules.weapons.payloads);
            session.apply_combat_damage(battle, rules);
            session.bind_mutation(battle, rules, Some((0, rules.mutation_duration())));
            session.apply_open_topped_combat(battle, rules);
        }
        battle.set_ability_globals(session.globals);
        battle.set_threat_overrides(
            rules
                .into_iter()
                .flat_map(|r| &r.threat_overrides)
                .filter_map(|&(index, weights)| {
                    session.type_keys.get(&index).map(|&key| (key, weights))
                }),
        );
        session
    }

    /// Cache sale and experience quotes together. Only a changed price
    /// book or faction requires revisiting the production catalog.
    pub(super) fn sync_crew_prices(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        factory: &super::factory::Factory,
        opponents: &[super::opponent::Opponent],
    ) {
        self.bind_crew_prices(
            battle,
            rules,
            0,
            self.house_side_for(rules, 0),
            factory.crew_prices(),
        );
        for opp in opponents {
            let (book, faction, country) = opp.crew_prices();
            let house = country_side_for_battle_side(rules, 0, faction, country);
            self.bind_crew_prices(battle, rules, opp.side(), house, book);
        }
    }

    pub(super) fn bind_crew_prices(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        side: u8,
        house: u8,
        prices: super::factory::PriceBook,
    ) {
        let seat = usize::from(side);
        if self.crew_prices.len() <= seat {
            self.crew_prices.resize(seat + 1, None);
        }
        if self.crew_prices[seat] == Some((prices, house)) {
            return;
        }
        self.crew_prices[seat] = Some((prices, house));
        battle.set_crew_quotes(
            side,
            house,
            self.return_quotes(
                rules,
                prices,
                side == 0 || battle.human_credits(side).is_some(),
            ),
        );
        battle.set_experience_prices(side, self.experience_prices(rules, prices));
    }

    pub(super) fn set_seat_countries(&mut self, countries: &[(u8, String)]) {
        self.seat_countries = countries.to_vec();
    }

    pub(super) fn unit_country(&self, battle: &Battle, id: u32, side: u8) -> Option<&str> {
        if let Some(house) = battle.mission_house(id)
            && let Some((_, country)) = self
                .mission_countries
                .iter()
                .find(|(slot, _)| *slot == house)
        {
            return Some(country);
        }
        if side == 0 {
            self.player_country.as_deref()
        } else {
            self.seat_countries
                .iter()
                .find(|(seat, _)| *seat == side)
                .map(|(_, id)| id.as_str())
        }
    }

    pub(super) fn bind_campaign_crew(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        mission: &super::Mission,
        player: Option<&str>,
    ) {
        // The active player uses live factory quotes, including plant discounts.
        let local = player.and_then(|name| mission.house_slot(name));
        self.mission_countries.clear();
        for (name, country) in mission.houses.countries() {
            let Some(slot) = mission.house_slot(name) else {
                continue;
            };
            self.mission_countries.push((slot, country.to_string()));
            if Some(slot) == local {
                continue;
            }
            let Some(profile) = rules.country(country) else {
                continue;
            };
            let book = super::factory::PriceBook::for_country(rules, Some(country));
            battle.set_mission_crew_quotes(
                slot,
                profile.side as u8,
                self.return_quotes(rules, book, false),
            );
            battle.set_mission_experience_prices(slot, self.experience_prices(rules, book));
        }
    }

    fn experience_prices<'a>(
        &'a self,
        rules: &'a Rules,
        prices: super::factory::PriceBook,
    ) -> impl Iterator<Item = (u16, u32)> + 'a {
        rules.iter().filter_map(move |t| {
            let key = *self.type_keys.get(&t.index)?;
            Some((key, prices.price(rules, t)))
        })
    }

    fn return_quotes<'a>(
        &'a self,
        rules: &'a Rules,
        prices: super::factory::PriceBook,
        player: bool,
    ) -> impl Iterator<Item = (u16, u32, bool)> + 'a {
        rules.iter().filter_map(move |t| {
            let key = *self.type_keys.get(&t.index)?;
            if t.kind != KIND_BASE {
                return Some((key, prices.refund(rules, t, player), false));
            }
            if !rules.abilities(t.index)?.crewed {
                return None;
            }
            Some((
                key,
                prices.structure_refund(rules, t),
                t.primary.is_some() || t.secondary.is_some(),
            ))
        })
    }

    /// Bound mutation infantry (rules index + 1) and duration after open.
    pub(super) fn mutation_bind(&self) -> (u16, u32) {
        (self.mutation_type, self.mutation_duration)
    }

    /// Re-apply ability binds for the living roster (start / restart).
    pub(super) fn rebind_roster(
        &mut self,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
        rules: Option<&Rules>,
    ) {
        let units: Vec<(u32, u8)> = battle
            .units()
            .iter()
            .filter(|u| u.hp > 0)
            .map(|u| (u.id, u.side))
            .collect();
        for (id, side) in units {
            let _ = self.bind_unit(battle, meta, rules, id, side);
        }
    }

    /// Bind one living unit from its meta type id + rules profile.
    pub(super) fn bind_unit(
        &mut self,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
        rules: Option<&Rules>,
        id: u32,
        side: u8,
    ) -> bool {
        let Some(rules) = rules else {
            return battle.configure_abilities(id, UnitAbilityBind::default());
        };
        let type_id = meta.get(&id).and_then(|m| m.type_id.as_deref());
        let Some(type_id) = type_id else {
            return battle.configure_abilities(id, UnitAbilityBind::default());
        };
        let Some(techno) = rules.get(type_id) else {
            return battle.configure_abilities(id, UnitAbilityBind::default());
        };
        let fallback;
        let profile = if let Some(profile) = rules.abilities(techno.index) {
            profile
        } else {
            fallback = AbilityProfile {
                crushable: techno.kind == KIND_INFANTRY,
                ..Default::default()
            };
            &fallback
        };
        let mut bind = self.make_bind(rules, techno, profile, side);
        if profile.perma_disguise
            && profile.can_disguise
            && let Some(name) = self.unit_country(battle, id, side)
            && let Some(country) = rules.country(name)
        {
            bind.house_side = country.side as u8;
        }
        if profile.trainable
            && let Some(country) = self.unit_country(battle, id, side)
            && let Some(profile) = rules.country(country)
        {
            let list: &[String] = match techno.kind {
                KIND_INFANTRY => &profile.veteran_infantry,
                KIND_TANK if rules.aircraft_type(techno.index) => &profile.veteran_aircraft,
                KIND_TANK => &profile.veteran_units,
                _ => &[][..],
            };
            if list
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case(&techno.id))
            {
                bind.initial_level = VeteranLevel::Veteran;
            }
        }
        if !battle.configure_abilities(id, bind) {
            return false;
        }
        if techno.kind == KIND_INFANTRY {
            battle.configure_infantry_posture(id, profile.crawls, profile.fraidycat);
            battle.configure_infantry_idle(
                id,
                rules.general.audio_visual.idle_period_q16,
                profile.fraidycat,
                grazing_idle(type_id),
            );
        }
        if techno.turret.is_some() {
            battle.configure_turret_dwell(id, rules.general.guard_area_targeting_delay);
        }
        if techno.kind == KIND_BASE {
            battle.configure_building_guard(
                id,
                profile.simple_guard,
                profile.unit_repair,
                rules.general.guard_ground_ticks,
            );
        }
        if techno.kind == KIND_BASE && (profile.unit_repair || profile.bunker) {
            battle.configure_driveway(
                id,
                profile.impassable_rows,
                profile.docking_offsets.first().copied().flatten(),
                rules.general.repair_visit_ticks,
            );
        }
        if techno.kind == KIND_BASE && profile.helipad {
            battle.configure_airfield(
                id,
                techno.index,
                profile.unit_reload,
                &profile.docking_offsets,
            );
        } else if techno.mobility == rera21_sim::battle::MOBILITY_FLY
            && techno.jumpjet.is_none()
            && (profile.airport_bound
                || rules.is_pad_aircraft(type_id)
                // Paradrops, airstrikes and carriers have set up their own planes.
                || (techno.locomotor == Some(LocomotorKind::Winged)
                    && battle.airframe_yaw32(id).is_none()))
        {
            let rule = rera21_sim::battle::FixedWingProfile {
                landing: landing(rules, techno, profile),
                attitude: profile.flight_attitude,
                speed: techno.speed,
                turn_step32: profile.aircraft_turn_step32,
                flight_level: rules.flight_level_of(techno),
                ammo: profile.ammo,
                initial_ammo: profile.initial_ammo,
                reload_ticks: profile.aircraft_reload_ticks,
                attack_rate_ticks: profile.aircraft_attack_rate_ticks,
                slowdown_distance: profile.aircraft_slowdown_distance,
            };
            if !battle.configure_fixed_wing(id, rule, rules.dock_allow_list(type_id)) {
                return false;
            }
        }
        battle.set_tilts_when_crushing(id, profile.tilts_when_crushing);
        battle.set_wall_zone(id, profile.wall_zone);
        battle.configure_crushing(
            id,
            rera21_sim::battle::CrushProfile {
                crusher: profile.crusher,
                omni_crusher: profile.omni_crusher,
                crush_walls: profile.crush_walls,
            },
            profile.crushable,
            profile.deployed_crushable,
            profile.omni_crush_resistant,
        );
        self.bind_transport_loadout(battle, rules, techno, profile, id);
        true
    }

    /// The simulation owns the typed provider list. Only the grid can change
    /// independently of an actor bind, capture, sale or destruction.
    pub(super) fn prepare_tick(
        &mut self,
        battle: &mut Battle,
        _meta: &HashMap<u32, UnitMeta>,
        _rules: Option<&Rules>,
        grid_powered: bool,
    ) {
        self.grid_powered = grid_powered;
        battle.detection_set_power(super::SIDE_PLAYER, grid_powered);
    }

    /// After [`Battle::tick`]: capture ability pulses once. Does **not** call
    /// `tick_abilities` (already settled inside the sim task order).
    /// The simulator has already switched ranked loadouts before publishing.
    pub(super) fn settle_after_sim(
        &mut self,
        battle: &mut Battle,
        _meta: &HashMap<u32, UnitMeta>,
        _rules: Option<&Rules>,
        grid_powered: bool,
    ) {
        self.grid_powered = grid_powered;
        self.pulses.clear();
        self.pulses.extend_from_slice(battle.ability_pulses());
        battle.clear_ability_pulses();
    }

    /// Pulses of the last [`Self::settle_after_sim`].
    pub(super) fn pulses(&self) -> &[AbilityPulse] {
        &self.pulses
    }

    /// Drain due mutation jobs from the sim.
    pub(super) fn drain_mutations(&mut self, battle: &mut Battle) -> &[MutationJob] {
        battle.drain_mutations(&mut self.mutations);
        &self.mutations
    }

    /// Drain survivor plans from the sim.
    pub(super) fn drain_survivors(&mut self, battle: &mut Battle) -> &[SurvivorPlan] {
        battle.drain_survivors(&mut self.survivors);
        &self.survivors
    }

    /// Drain delayed child spawns from the sim.
    pub(super) fn drain_delayed(&mut self, battle: &mut Battle) -> &[DelayedSpawn] {
        battle.drain_delayed_spawns(&mut self.delayed);
        &self.delayed
    }

    /// Resolve crew type index for a survivor plan's ordinary crew slot.
    /// Returned value is rules techno index + 1 (0 = unknown).
    pub(super) fn crew_type_for_plan(&self, plan: &SurvivorPlan) -> u16 {
        self.globals.crew.crew_type_for_side(plan.faction)
    }

    pub(super) fn engineer_type(&self) -> u16 {
        self.globals.crew.engineer
    }

    /// Map a packed crew / mutation type key (index + 1) back to a rules techno.
    pub(super) fn techno_for_type_key<'a>(
        &self,
        rules: &'a Rules,
        type_key: u16,
    ) -> Option<&'a Techno> {
        let idx = type_key.checked_sub(1)?;
        rules.get_by_index(idx)
    }

    /// House-side enum byte for a combatant battle side (crew divisor tables).
    pub(super) fn house_side_for(&self, rules: &Rules, side: u8) -> u8 {
        country_side_for_battle_side(
            rules,
            side,
            self.player_faction,
            self.player_country.as_deref(),
        )
    }

    /// Map a rules type id to the packed PoweredUnit key (0 if unknown).
    pub(super) fn type_key_of(&self, type_id: &str) -> u16 {
        let key = type_id.trim().to_ascii_lowercase();
        self.type_index
            .get(&key)
            .and_then(|idx| self.type_keys.get(idx).copied())
            .unwrap_or(0)
    }

    fn ingest_rules(&mut self, rules: &Rules) {
        self.type_index.clear();
        self.type_keys.clear();
        self.powers_lookup.clear();
        self.next_key = 1;
        for techno in rules.iter() {
            let key = techno.id.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            self.type_index.insert(key.clone(), techno.index);
            let tk = self.next_key;
            self.next_key = self.next_key.saturating_add(1);
            self.type_keys.insert(techno.index, tk);
            if let Some(profile) = rules.abilities(techno.index) {
                let powers = profile.powers_unit.trim().to_ascii_lowercase();
                if !powers.is_empty() {
                    // Building powers this vehicle class name.
                    // Resolve vehicle key later once all types indexed.
                    self.powers_lookup.insert(powers, 0); // filled in second pass
                }
            }
        }
        // Second pass: PowersUnit name → vehicle type_key.
        let mut fill: Vec<(String, u16)> = Vec::new();
        for name in self.powers_lookup.keys() {
            if let Some(&idx) = self.type_index.get(name)
                && let Some(&tk) = self.type_keys.get(&idx)
            {
                fill.push((name.clone(), tk));
            }
        }
        for (name, tk) in fill {
            self.powers_lookup.insert(name, tk);
        }

        self.globals = globals_from_general(&rules.general, rules);
        // Mutation MakeInfantry duration needs art frames; call
        // `battle.set_mutation_animation` from the audio-visual bind path.
    }

    fn make_bind(
        &self,
        rules: &Rules,
        techno: &Techno,
        profile: &AbilityProfile,
        side: u8,
    ) -> UnitAbilityBind {
        let type_key = self.type_keys.get(&techno.index).copied().unwrap_or(0);
        let powers_key = {
            let name = profile.powers_unit.trim().to_ascii_lowercase();
            if name.is_empty() {
                0
            } else {
                self.powers_lookup.get(&name).copied().unwrap_or(0)
            }
        };
        let house_side = country_side_for_battle_side(
            rules,
            side,
            self.player_faction,
            self.player_country.as_deref(),
        );
        let cost = techno.cost;
        let overpower = techno.kind == KIND_BASE && profile.overpowerable;
        let mut bind = UnitAbilityBind {
            cost,
            purchase: rules.soylent_or_cost(techno),
            trainable: profile.trainable,
            veteran_bits: profile.veteran,
            elite_bits: profile.elite,
            self_healing: profile.self_healing,
            cloakable: profile.cloakable,
            needs_submerge: profile.under_water,
            can_disguise: profile.can_disguise,
            disguise_when_still: profile.disguise_when_still,
            perma_disguise: profile.perma_disguise,
            house_side,
            type_key,
            damage_immune: profile.immune,
            type_immune: profile.type_immune,
            powered_unit: profile.powered_unit,
            powers_key,
            unit_repair: profile.unit_repair,
            unit_reload: profile.unit_reload,
            crewed: profile.crewed,
            not_human: profile.not_human,
            construction_yard: techno.construction_yard,
            overpower,
            sensors: profile.sensors,
            sensor_range: profile.sensors_sight,
            detect_disguise: profile.detect_disguise,
            detect_disguise_range: profile.detect_disguise_range,
            radar_invisible: profile.radar_invisible,
            organic: profile.organic,
            explodes: profile.explodes,
            eligible_for_delay_kill: profile.eligible_for_delay_kill,
            no_retaliation: !profile.can_retaliate,
            fearless: profile.fearless,
            crusher: profile.crusher || profile.omni_crusher,
            c4: techno.c4_delay.is_some(),
            guard_area: profile.default_to_guard_area,
            stupid_hunt: profile.stupid_hunt,
            hold_distance: !profile.can_approach_target,
            fixed_approach: !profile.can_recalc_approach_target,
            attack_friendlies: profile.attack_friendlies,
            opportunity_fire: profile.opportunity_fire,
            distributed_fire: profile.distributed_fire,
            berserk_friendly: profile.berserk_friendly,
            special_threat_q16: profile.special_threat_q16,
            dont_score: profile.dont_score,
            insignificant: techno.insignificant,
            initial_level: VeteranLevel::None,
            elite_weapons: None,
        };
        if let Some((primary, secondary, pb, sb)) =
            profile.elite_weapon_pack(techno.primary.as_ref(), techno.secondary.as_ref())
        {
            bind.set_elite_weapons(primary, secondary, pb, sb);
        }
        bind
    }

    /// OpenTopped / Gunner / rider flags — real sim configure entry points.
    fn bind_transport_loadout(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        techno: &Techno,
        profile: &AbilityProfile,
        id: u32,
    ) {
        if techno.kind == KIND_TANK {
            let _ = battle.configure_open_topped(id, techno.open_topped);
        }
        if !profile.passenger_ports.is_empty() {
            battle.configure_passenger_ports(id, &profile.passenger_ports);
        }
        if techno.quarters.building_reports
            && let Some(secondary) = &techno.secondary
            && let Some(&key) = self.type_keys.get(&techno.index)
        {
            battle.configure_shelter_secondary(
                key,
                super::weapon_to_spec(secondary),
                secondary.ballistics,
            );
        }
        if let Some(&(weapon, gun)) = profile.elite_occupant.as_deref()
            && let Some(&key) = self.type_keys.get(&techno.index)
        {
            battle.configure_elite_occupant(key, weapon, gun);
        }
        if profile.gunner && !profile.gunner_modes.is_empty() {
            let modes = |elite| {
                profile.gunner_table(elite).iter().map(|mode| GunnerMode {
                    primary_aim: Some((mode.guided, mode.omni, mode.turret_model)),
                    weapons: [mode.primary, mode.secondary],
                    ballistics: [mode.primary_ballistics, mode.secondary_ballistics],
                })
            };
            battle.configure_gunner_loadout(id, modes(false), modes(true));
        }
        // Rider IFV / open-transport fire (infantry + vehicles that board).
        if techno.kind == KIND_INFANTRY || techno.kind == KIND_TANK {
            let (fire_primary, fire_secondary) = profile.fire_in_transport(&rules.weapons);
            let _ = battle.configure_rider(
                id,
                profile.ifv_mode,
                profile.open_transport_weapon,
                fire_primary,
                fire_secondary,
            );
        }
    }

    fn apply_open_topped_combat(&self, battle: &mut Battle, rules: &Rules) {
        let c = &rules.general.combat;
        battle.set_open_topped_combat(c.open_topped_damage_1000, c.open_topped_range_bonus_cells);
        battle.set_open_topped_warp_distance(c.open_topped_warp_distance_cells);
        battle.set_bunker_combat(
            c.bunker_damage_1000,
            c.bunker_rof_1000,
            c.bunker_range_bonus_cells,
        );
    }

    /// Push CombatDamage knobs into sim status / warhead clocks.
    fn apply_combat_damage(&self, battle: &mut Battle, rules: &Rules) {
        let c = &rules.general.combat;
        battle.set_elevation_model(&c.elevation);
        battle.set_water_impact_count(rules.weapons.water_impact_count());
        let c4 = rules.warhead(&c.c4_warhead);
        battle.set_combat_damage(CombatDamage {
            player_return_fire: c.player_return_fire,
            player_scatter: c.player_scatter,
            mission_responses: c.mission_responses,
            c4_infantry_death: c4.map_or(CombatDamage::default().c4_infantry_death, |wh| {
                wh.infantry_death
            }),
            ivan_timed_delay: c.ivan_timed_delay,
            ivan_damage: c.ivan_damage,
            drain_money_frame_delay: c.drain_money_frame_delay,
            drain_money_amount: c.drain_money_amount,
            parasite_organic_period: CombatDamage::default().parasite_organic_period,
            condition_red_1000: 250,
            condition_yellow_1000: 500,
        });
        if let Some(payload) = rules.charge_payload {
            battle.set_charge_payload(payload);
        }
        // C4 overload verses when the named warhead exists.
        if let Some(wh) = c4 {
            let mut verses = [0i32; 11];
            for (i, v) in wh.verses.iter().take(11).enumerate() {
                verses[i] = *v;
            }
            battle.set_overload_verses(verses);
        }
    }

    pub(super) fn bind_mutation(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        animation: Option<(usize, u32)>,
    ) {
        let bind = animation.and_then(|(slot, ticks)| {
            let name = rules.general.mutation.anim_to_infantry.get(slot)?;
            let techno = rules.get(name)?;
            let packed = techno.index.checked_add(1)?;
            (techno.kind == KIND_INFANTRY && ticks != 0).then_some((packed, ticks))
        });
        (self.mutation_type, self.mutation_duration) = bind.unwrap_or_default();
        battle.set_mutation_animation(self.mutation_type, self.mutation_duration);
    }
}

/// Where the type of an aircraft lets it end a flight.
pub(super) fn landing(rules: &Rules, techno: &Techno, profile: &AbilityProfile) -> Landing {
    if profile.airport_bound || rules.is_pad_aircraft(&techno.id) {
        Landing::Airfield
    } else if profile.landable {
        Landing::Ground
    } else {
        Landing::Never(if profile.fly_by {
            Passing::Always
        } else if profile.fighter {
            Passing::Loaded
        } else {
            Passing::Never
        })
    }
}

fn globals_from_general(g: &General, rules: &Rules) -> AbilityGlobals {
    let [allied, soviet, third] = g.infantry_disguises.each_ref().map(|name| {
        rules
            .get(name)
            .filter(|t| t.kind == KIND_INFANTRY)
            .map_or(0, |t| t.index.saturating_add(1))
    });
    AbilityGlobals {
        veteran: g.veteran.effects,
        threat: g.threat,
        hunt_ticks: Some(g.hunt_ticks),
        repair: repair_from(g.repair),
        cloak_delay_ticks: g.cloak_delay,
        c4_delay_ticks: g.combat.c4_delay_ticks,
        condition_yellow_1000: 500,
        condition_red_1000: 250,
        disguise_blink_ticks: g.infantry_blink_ticks,
        mirage_len: g.mirage_disguises.len() as u32,
        infantry_disguise: [allied, soviet, third, third, third],
        crew: CrewTables {
            escape_1000: g.crew.crew_escape,
            allied_divisor: g.crew.allied_survivor_divisor,
            soviet_divisor: g.crew.soviet_survivor_divisor,
            third_divisor: g.crew.third_survivor_divisor,
            allied_crew: type_index_of(rules, &g.crew.allied_crew),
            soviet_crew: type_index_of(rules, &g.crew.soviet_crew),
            third_crew: type_index_of(rules, &g.crew.third_crew),
            engineer: type_index_of(rules, &g.engineer_type),
            technician: type_index_of(rules, &g.technician_type),
        },
    }
}

fn repair_from(r: RepairGlobals) -> SimRepairGlobals {
    SimRepairGlobals {
        // An explicitly configured sub-frame period fires every frame.
        // The simulation reserves zero for an unbound repair clock.
        self_heal_period: r.repair_ticks.max(1),
        repair_step: r.repair_step,
        repair_percent_1000: r.repair_percent_1000,
        u_repair_period: clamp_u32_u16(r.u_repair_ticks),
        i_repair_period: clamp_u32_u16(r.i_repair_ticks),
        i_repair_step: r.i_repair_step,
        reload_period: clamp_u32_u16(r.u_repair_ticks),
    }
}

fn clamp_u32_u16(v: u32) -> u16 {
    u16::try_from(v.min(u32::from(u16::MAX))).unwrap_or(u16::MAX)
}

fn type_index_of(rules: &Rules, name: &str) -> u16 {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return 0;
    }
    rules
        .get(trimmed)
        .map(|t| t.index.saturating_add(1))
        .unwrap_or(0)
}

fn country_side_for_battle_side(
    rules: &Rules,
    side: u8,
    player_faction: u8,
    player_country: Option<&str>,
) -> u8 {
    // Side 0: explicit country id wins, else player faction → CountrySide.
    if side == 0 {
        if let Some(name) = player_country
            && let Some(country) = rules.country(name)
        {
            return country.side as u8;
        }
        return crate::rules::faction_side(player_faction).unwrap_or(CountrySide::Gdi) as u8;
    }
    // Side 1: classic opposite of player faction (Allied↔Soviet); Yuri player → Allied foe.
    if side == 1 {
        let foe = match player_faction {
            1 => 0u8,
            _ => 1u8,
        };
        return crate::rules::faction_side(foe).unwrap_or(CountrySide::Nod) as u8;
    }
    // Remaining combatants use Third (Yuri) crew tables when present.
    CountrySide::Third as u8
}

#[cfg(test)]
mod tests;
