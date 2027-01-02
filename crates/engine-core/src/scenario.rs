//! Native map → typed [`StartRequest`] → [`BattleSession::start_native`].
//!
//! Loads real map/rules/art INI through [`Library`], builds terrain masks and
//! skirmish/campaign start payloads, then starts the shared match session with
//! playable / ground / facing binds before the first script tick.

mod gas;
pub(crate) mod generated;
mod opening;
mod sites;
mod skirmish_ai;
mod smudges;

mod digest;

use crate::campaign;
use crate::config::{
    Config, RANDOM_COUNTRY, Seat, Setup, country_count_for_profile, faction_for_country,
};
use crate::library::Library;
use crate::menu::loading::COUNTRY_KEYS;
use crate::terrain::{SURFACE_BLOCKED, SURFACE_LAND, SURFACE_VOID, SURFACE_WATER, Terrain};
use base64::Engine;
use rera21_assets::ini::Ini;
use rera21_assets::map::{Map, Overlay};
use rera21_match::battle::{
    BattleResponse, BattleSession, NativeOpening, OpeningPlan, SkirmishSeat, StartRequest, UnitDto,
};
use rera21_match::mission::Sections;
use rera21_match::rules::{InfantryDeployTiming, Rules};
use std::collections::{BTreeMap, HashMap, HashSet};

use rera21_match::battle::MAX_MAP_AXIS as MAX_DIM;
use rera21_profiles::seats::{CLASSIC_MAX_SEATS, ONLINE_INITIAL_SEATS, SOLO_MAX_SEATS};
#[cfg(test)]
const KIND_INFANTRY: u8 = 0;
const KIND_TANK: u8 = 1;
const KIND_BASE: u8 = 2;
const HP_INFANTRY: i32 = 100;
const HP_TANK: i32 = 240;
const HP_BASE: i32 = 800;
const BASE_FOOTPRINT: i32 = 4;
const DEPLOY_ANCHOR_OFFSET: i32 = 1;
const ORE_STAGE_CREDITS: u32 = 25;
const GEM_STAGE_CREDITS: u32 = 50;

/// Keep the selection policy fixed alongside the merged UI rules for this battle.
pub struct ClientRules {
    pub hud: Ini,
    pub front_types: Vec<String>,
}

/// A started battle, and the map and rules that the client draws it with.
pub struct LoadedScenario {
    pub(crate) lan_digest: Option<[u8; 32]>,
    pub land: Terrain,
    pub session: BattleSession,
    /// The first response of the session.
    pub state: BattleResponse,
    pub map: Ini,
    pub client: ClientRules,
    /// Final unit id → facing `0..255` from the map. Empty in a skirmish.
    pub facings: HashMap<u32, u8>,
}

/// Load map + rules, build a typed start request, and dispatch into a new session.
///
/// Local skirmish and campaign both set `StartRequest.shroud` so fog can consume
/// `match::vision` (large maps limited by that carrier). Returns the parsed map
/// [`Ini`] for decor/render. Skirmish reads [`Config::setup`]: player faction
/// follows seat country, starts use seat locations (random fills unused
/// slots without reuse), and escorts follow match opening budgets from
/// UnitCount + country-owned costs (MCV always separate; still present at 0).
/// Capacity can only be extended by a versioned recipe or a validated map
/// export. Ordinary scenarios may have many waypoints reserved for scripts.
pub(crate) fn generated_capacity(profile: &str, name: &str) -> Option<usize> {
    if let Some((seats, _)) = generated::parse(name) {
        return Some(seats);
    }
    if !crate::map_store::is_managed(name) {
        return None;
    }
    let bytes = crate::map_store::read(crate::library::ProfileId::parse(profile)?, name).ok()?;
    rera21_assets::map::exported_seats(&bytes).filter(|&n| n <= SOLO_MAX_SEATS)
}

#[cfg(any(test, not(target_arch = "wasm32")))]
pub(crate) fn generate(lib: &Library, id: &str) -> Result<generated::Generated, String> {
    let profile = lib.profile().name();
    generated::materialize(id, lib, profile, &load_rules_sections(lib, profile)?)
}

/// Every enabled seat opens as a faction MCV on its map start cell (waypoint is
/// the MCV cell, not yard top-left). Each seat keeps its country kit and raw
/// [`Setup::side_for_row`] owner. Opening funds use `setup.credits` via
/// `starting_credits` (campaign leaves `None`); unused allowances enter each ledger at
/// initialization. `short_game` uses [`resolve_short_game`]. Skirmish fills
/// `skirmish_seats` from enabled rows; same-team setups with no hostile opponent
/// are rejected. Campaign paths leave seats empty.
pub fn load(lib: &mut Library, cfg: &mut Config) -> Result<LoadedScenario, String> {
    load_with_roster(lib, cfg, |_| {})
}

#[cfg(test)]
pub(crate) fn load_test_roster(
    lib: &mut Library,
    cfg: &mut Config,
    configure: impl FnOnce(&mut StartRequest),
) -> Result<LoadedScenario, String> {
    load_with_roster(lib, cfg, configure)
}

fn load_with_roster(
    lib: &mut Library,
    cfg: &mut Config,
    configure: impl FnOnce(&mut StartRequest),
) -> Result<LoadedScenario, String> {
    let profile = normalize_profile(&cfg.profile);
    let map_name = cfg.map.trim();
    if map_name.is_empty() {
        return Err("missing map name".into());
    }

    let mut inputs = digest::Inputs::begin(lib, cfg)?;
    let mut rules = load_rules_sections(lib, profile)?;
    let recipe = generated::parse(map_name);
    let (map, title, map_ini) = if let Some((players, seed)) = recipe {
        if cfg.campaign {
            return Err("generated maps are for skirmishes only".into());
        }
        let scene = generated::materialize(map_name, lib, profile, &rules)?;
        let trees = scene
            .terrain
            .into_iter()
            .map(|((x, y), kind)| ((y * 1000 + x).to_string(), kind))
            .collect();
        let mut sections = scene.occupants.placements(&scene.map)?;
        sections.insert("Terrain".into(), trees);
        let ini = Ini::from_sections(&sections);
        (scene.map, Some(format!("Random · {players} · {seed}")), ini)
    } else {
        let bytes = lib.read(map_name)?;
        if let Some(inputs) = &mut inputs {
            inputs.authored(&bytes);
        }
        let (map, title) = Map::parse_with_name(&bytes).map_err(|e| format!("{map_name}: {e}"))?;
        let ini = Ini::parse(&bytes).map_err(|e| format!("{map_name}: {e}"))?;
        (map, title, ini)
    };
    let map_sections = ini_to_sections(&map_ini);
    if recipe.is_some()
        && let Some(inputs) = &mut inputs
    {
        inputs.generated(&map_sections);
    }
    let front_types = selection_front_types(&rules, &map_sections);
    rules = apply_map_rules_overlay(rules, &map_sections);
    // Resolve once before simulation, sidebar assets, audio and saves diverge.
    if cfg.campaign
        && !cfg.faction_pinned
        && let Some(side) = campaign_faction(&map_ini, &rules, profile)
        && side != cfg.faction
    {
        lib.select_side(side)?;
        cfg.faction = side;
    }
    lib.select_theater(&map.theater)?;
    let mut land =
        if recipe.is_some() && rera21_profiles::seats::RandomMap::parse(map_name).is_none() {
            Terrain::load_inland(lib, profile, map)?
        } else {
            Terrain::load(lib, profile, map)?
        };
    if recipe.is_some() {
        generated::validate_land(&land)?;
    }
    land.scenario_title = title;
    let cliff_back = section_field(Some(&rules), "General", "CliffBackImpassability")
        .and_then(|s| s.trim().parse::<u8>().ok())
        .unwrap_or_default();
    land.apply_cliff_back(cliff_back);
    let art_sections = load_art_sections_optional(lib, profile);
    let art_ini = art_sections.as_ref().map(Ini::from_sections);
    let infantry_deploy_timing = if let (Some(art), Some(ini)) = (&art_sections, &art_ini) {
        rules = merge_art_foundations(rules, art, |name, gate| {
            crate::art::Art::construction_frames(lib, ini, &land.map.theater, name, gate)
        });
        let timing = merge_weapon_mounts(&mut rules, art);
        merge_deployment_timing(&mut rules, |name| {
            crate::art::Art::deployment_timing(lib, ini, name)
        });
        timing
    } else {
        BTreeMap::new()
    };

    let terrain_objects =
        terrain_occupation(&map_ini, &rules, &land.map.theater, art_sections.as_ref());
    let (mut width, mut height) = grid_size(&land.map, &[]);
    if width < 1 || height < 1 || width > MAX_DIM || height > MAX_DIM {
        return Err(format!("map size {width}x{height} exceeds session limits"));
    }

    // Skirmish: resolve random countries once from the match seed before faction /
    // MCV / escort / tech ownership so loading and battle share one draw.
    let skirmish_setup = if cfg.campaign {
        None
    } else {
        if !(2..=SOLO_MAX_SEATS).contains(&cfg.setup.rows.len()) {
            return Err("invalid skirmish roster length".into());
        }
        Some(resolved_skirmish_setup(cfg))
    };
    if let Some(setup) = &skirmish_setup {
        apply_skirmish_switches(&mut rules, setup);
    }
    let faction = if cfg.campaign {
        clamp_faction(cfg.faction)
    } else {
        player_faction_from_setup(skirmish_setup.as_ref().unwrap_or(&cfg.setup))
    };
    let simulation_seed = cfg.match_seed();
    let mut req = StartRequest {
        profile_id: profile.to_string(),
        width,
        height,
        blocked: Vec::new(),
        campaign: cfg.campaign,
        difficulty: if cfg.campaign {
            cfg.difficulty.key().into()
        } else {
            "normal".into()
        },
        mission_globals: if cfg.campaign { cfg.mission_globals } else { 0 },
        rules: Some(rules),
        infantry_deploy_timing,
        map_rubble: sites::initial_rubble(&map_ini),
        faction,
        // Skirmish + campaign: shroud on; large maps follow match::vision capacity.
        shroud: true,
        // Offline sessions use --seed or map_name CRC as the match identity.
        simulation_seed,
        ..StartRequest::default()
    };

    // Preserve scene metadata without starting campaign triggers in skirmish.
    if !cfg.campaign {
        req.scenario = skirmish_metadata(&map_sections);
    }
    let initial_facings = if cfg.campaign {
        let (mut facings, mut order) = campaign::populate(&mut req, &map_ini, &land)?;
        width = req.width;
        height = req.height;
        sites::adopt_campaign_sites(&mut req, &mut land, &map_ini, &mut facings, &mut order);
        order.finish(&mut req);
        facings
    } else {
        let setup = skirmish_setup.as_ref().unwrap_or(&cfg.setup);
        let (site_facings, plan) = skirmish_units_with_sites(
            &mut req,
            &mut land,
            &map_ini,
            setup,
            profile,
            map_name,
            simulation_seed,
        )?;
        req.opening_refunds = plan
            .seats
            .iter()
            .zip(plan.remainders)
            .filter_map(|(seat, refund)| (refund != 0).then_some((seat.side, refund)))
            .collect();
        req.skirmish_ai = req.rules.is_some();
        req.skirmish_assists = setup.assists;
        bind_skirmish_seats(&mut req, setup)?;
        configure(&mut req);
        req.mcv_redeploys = Some(setup.flags[1]);
        site_facings
    };
    // Skirmish: player and opponent share setup credits. Campaign: scenario funds.
    req.starting_credits = resolve_starting_credits(cfg.campaign, cfg.setup.credits);
    req.short_game = resolve_short_game(cfg.campaign, cfg.setup.flags);

    // Expand the board so every authored / placed cell stays in-bounds.
    expand_grid_for_units(&mut width, &mut height, &req.units);
    expand_grid_for_map(&mut width, &mut height, &land.map);
    if width < 1 || height < 1 || width > MAX_DIM || height > MAX_DIM {
        return Err(format!("map size {width}x{height} exceeds session limits"));
    }
    req.width = width;
    req.height = height;

    // Keep mineral identity separate from prices, which map rules may override.
    // Generic JSON StartRequest::ore stays the traditional credit-amount ABI elsewhere.
    let prices = resolve_ore_unit_prices(req.rules.as_ref());
    let (ore, gems, variants) = collect_ore_list(&mut land.map, width, height, &prices, profile);

    bind_surface_masks(&mut req, |x, y| land.surface_tile(x, y));

    if req.units.is_empty() {
        return Err("no valid units for session".into());
    }

    // The sidebar must see the same merged type lists, names and flags as
    // the session. Preserve their order before transferring the request.
    let hud_rules = req
        .rules
        .as_ref()
        .map(Ini::from_sections)
        .unwrap_or_default();
    // AI definitions belong to the simulation. Keep them out of the sidebar,
    // art lookup and campaign trigger tables.
    if req.skirmish_ai
        && !req.campaign
        && let Some(rules) = req.rules.as_mut()
    {
        skirmish_ai::attach(lib, profile, &map_ini, rules);
    }
    let mut session = BattleSession::new();
    // Playable / height / facings bind inside start_native after reserve and before
    // mission.advance(0) / tick_teams so opening ForceFacing / scatter see real map
    // yaw (not a post-script overwrite). Pass facings by borrow — no full-table clone.
    // Degree remap of authored map bytes is owned elsewhere — pass facings as-is.
    let levels = collect_ground_levels(&land.map, width, height);
    let playable = collect_playable_mask(&land, width, height);
    let terrain_animations = crate::decor::terrain_animations(
        lib,
        profile,
        &land.map.theater,
        &map_ini,
        &hud_rules,
        art_ini.as_ref(),
    );
    if let Some(inputs) = &mut inputs {
        inputs.bindings(
            lib,
            &land.map.theater,
            req.rules.as_ref().ok_or("Missing LAN rules")?,
            art_sections.as_ref(),
            &terrain_animations,
        )?;
    }
    let mineral_surface = (!ore.is_empty() || !terrain_animations.is_empty())
        .then(|| land.mineral_surface(width, height, &playable));
    let terrain = collect_terrain_bytes(&land, width, height);
    let overlays = collect_overlay_seed(&land.map, width, height);
    let smudges = smudges::authored(&map_ini, &hud_rules, width, height);
    let response = session.start_native_with_spans(
        req,
        NativeOpening {
            playable,
            ground_levels: levels,
            facings: &initial_facings,
            terrain,
            ramps: land.ramps(),
            terrain_objects,
            overlays,
            smudges,
            bridges: Vec::new(),
        },
        land.bridge_spans(),
    );
    if matches!(&response, BattleResponse::Error { .. }) {
        return Err(format!("start rejected: {response:?}"));
    }
    if !cfg.campaign {
        session.set_ally_build(cfg.setup.flags[4]);
    }
    if let (Some(art), Some(ini)) = (&art_sections, &art_ini) {
        crate::art::Art::bind_damage_fires(&mut session, lib, &hud_rules, ini);
        let mut effects = smudges::Timings::new(lib, ini, inputs.as_deref_mut());
        effects.damage_fires(&session);
        let animation_section = lib.profile().animation_section();
        let animations = |field: &'static str| {
            rera21_match::rules::general_animations(
                field,
                hud_rules.get(animation_section, field).unwrap_or_default(),
            )
        };
        let clouds: Vec<_> = animations("WeatherConClouds")
            .map(|name| {
                let (count, step, _) = effects.power_art(name);
                (count, step)
            })
            .collect();
        let bolts = animations("WeatherConBolts");
        let lift = bolts
            .clone()
            .next()
            .map_or(0, |name| effects.power_art(name).2 / 2);
        let (frames, step, _) = animations("DominatorFirstAnim")
            .next()
            .map_or((0, 0, 0), |name| effects.power_art(name));
        let second = animations("DominatorSecondAnim")
            .next()
            .map_or(0, |name| effects.ticks(name));
        if let Some(inputs) = &mut effects.inputs {
            inputs.lightning_lift(lift);
        }
        session.configure_power_art(&clouds, bolts.count(), lift, (frames, step), second);
        let intro = effects.ticks("NUKEBALL");
        session.set_warhead_intro_ticks(if intro == 0 { 0 } else { intro + 1 });
        let takeoff = animations("NukeTakeOff")
            .next()
            .map_or(0, |name| effects.ticks(name));
        session.configure_missile_trailers(takeoff, |image| {
            let Some(name) = ini
                .get(image, "Trailer")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return (0, 0, 0);
            };
            let delay = ini
                .get(image, "SpawnDelay")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(3);
            let (frames, step, _) = effects.power_art(name);
            (delay, frames, step)
        });
        session.configure_impact_clocks(|name| effects.clock(name));
        session.configure_death_gas(|combat| {
            gas::profiles(&hud_rules, ini, combat, animation_section, |name| {
                effects.ticks(name)
            })
        });
        // Mutations have their own replacement clock. Other named deaths
        // keep their place in the same animation order as weapon impacts.
        for code in [3, 4, 5, 6, 7, 8, 10] {
            if let Some(name) = crate::art::death_name(&hud_rules, animation_section, code) {
                let (frames, step, _) = effects.power_art(name.trim());
                if frames != 0 {
                    session.configure_death_sequence(
                        code,
                        smudges::death_sequence(ini, name.trim(), frames, step),
                    );
                }
            }
        }
        let mutation = crate::art::death_name(&hud_rules, animation_section, 9).and_then(|name| {
            let slot = ini
                .get(name, "MakeInfantry")?
                .trim()
                .parse::<usize>()
                .ok()?;
            let ticks = effects.ticks(name);
            // One visit admits the animation before its first frame timer.
            (ticks > 0).then_some((slot, ticks.saturating_add(1)))
        });
        let ion_ticks = animations("IonBlast")
            .next()
            .map_or(0, |name| effects.ticks(name));
        session.configure_mutation(mutation, ion_ticks);
        let requires_muzzle_art = cfg.profile.eq_ignore_ascii_case("yuri");
        session.configure_muzzle_clocks(|name| {
            // The expansion loads an animation image only when its art
            // section is present. Classic data can use an implicit SHP.
            if requires_muzzle_art && ini.section(name).is_none() {
                (0, 0)
            } else {
                effects.clock(name)
            }
        });
        if let Some(name) = hud_rules.get(animation_section, "InfantryExplode") {
            session.set_infantry_blast_ticks(effects.ticks(name));
        }
        if let Some(name) = hud_rules.get(animation_section, "MoveFlash") {
            session.set_local_move_flash_ticks(effects.ticks(name));
        }
        let bindings = crate::art::LossArt::new(&cfg.profile, &hud_rules, ini);
        let mut durations = HashMap::new();
        session.configure_combat_losses(|id, rules| {
            crate::art::Art::combat_loss_profile(
                &hud_rules,
                ini,
                id,
                Some(rules),
                &bindings,
                |name| {
                    *durations
                        .entry(name.to_ascii_uppercase())
                        .or_insert_with(|| effects.ticks(name))
                },
            )
        });
        session.configure_ground_marks(smudges::configure(
            &mut effects,
            &hud_rules,
            art,
            &bindings,
            &land,
            width,
            height,
        ));
        let bolt_ticks = animations("WeatherConBolts")
            .map(|name| effects.ticks(name))
            .collect();
        let explosion = animations("WeatherConBoltExplosion")
            .next()
            .unwrap_or_default();
        let duration = if explosion.is_empty() {
            0
        } else {
            effects.ticks(explosion)
        };
        session.configure_lightning(bolt_ticks, explosion, duration, |rules| {
            crate::art::Art::metallic_profile(&hud_rules, ini, rules, |name| {
                *durations
                    .entry(name.to_ascii_uppercase())
                    .or_insert_with(|| effects.ticks(name))
            })
        });
    }
    if !session.set_map_resources(&ore, &gems) {
        return Err("map ore rejected".into());
    }
    if let Some(surface) = mineral_surface
        && (!session.configure_minerals(&variants, surface)
            || !session.configure_terrain_animations(&terrain_animations, &prices))
    {
        return Err("map mineral surfaces rejected".into());
    }
    // initial_facings returned for the desktop motion tracker (not re-seeded).
    let client = ClientRules {
        hud: hud_rules,
        front_types,
    };
    Ok(LoadedScenario {
        lan_digest: inputs.map(|inputs| inputs.finish()),
        land,
        session,
        state: response,
        map: map_ini,
        client,
        facings: initial_facings,
    })
}

/// Resolve the ground slots once, using the rules and art for this scenario.
fn terrain_occupation(
    ini: &Ini,
    rules: &Sections,
    theater: &str,
    art: Option<&Sections>,
) -> Vec<rera21_match::battle::TerrainObject> {
    use rera21_match::battle::{TerrainObject, armor_index};
    let Some(entries) = ini.section("Terrain") else {
        return Vec::new();
    };
    let Some(types) = find_section_key(rules, "TerrainTypes").and_then(|k| rules.get(k)) else {
        return Vec::new();
    };
    let key = if theater.eq_ignore_ascii_case("snow") {
        "SnowOccupationBits"
    } else {
        "TemperateOccupationBits"
    };
    let mut by_name = HashMap::with_capacity(types.len());
    for (_, name) in types {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let mask = section_field(Some(rules), name, key)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(7)
            & 7;
        let image = section_field(Some(rules), name, "Image").unwrap_or(name);
        let size = section_field(Some(rules), name, "Foundation")
            .or_else(|| section_field(art, image, "Foundation"))
            .and_then(parse_valid_foundation)
            .unwrap_or((1, 1));
        // Terrain has its own footprint table. Its last slot is a
        // four-by-two rectangle despite the building selector's name.
        let size = match size {
            (1, 1 | 2) | (2, 1..=3) | (3, 2 | 3) => size,
            (3, 5) => (4, 2),
            _ => continue,
        };
        let field = |key| section_field(Some(rules), name, key).map(str::trim);
        by_name.insert(
            name.to_ascii_uppercase(),
            TerrainObject {
                x: 0,
                y: 0,
                width: size.0 as u8,
                height: size.1 as u8,
                mask: mask as u8,
                armor: armor_index(field("Armor").unwrap_or("wood")),
                hp: field("Strength").and_then(|v| v.parse().ok()).unwrap_or(-1),
                immune: field("Immune").is_some_and(sites::flag_yes),
                legal_target: field("LegalTarget").is_some_and(sites::flag_yes),
            },
        );
    }
    let mut out = Vec::with_capacity(entries.len());
    for (location, name) in entries {
        let Ok(packed) = location.trim().parse::<i32>() else {
            continue;
        };
        if packed <= 0 {
            continue;
        }
        let Some(&piece) = by_name.get(&name.trim().to_ascii_uppercase()) else {
            continue;
        };
        out.push(TerrainObject {
            x: packed % 1000,
            y: packed / 1000,
            ..piece
        });
    }
    out
}

/// Row-major playable mask from terrain `in_playable` for the final battle grid.
///
/// Length is always `width.saturating_mul(height)` when both axes are positive;
/// non-positive grids yield an empty vec. Does not mutate land or invent void.
fn collect_playable_mask(land: &Terrain, width: i32, height: i32) -> Vec<bool> {
    let cells = if width > 0 && height > 0 {
        (width as usize).saturating_mul(height as usize)
    } else {
        0
    };
    let mut out = Vec::with_capacity(cells);
    if width < 1 || height < 1 {
        return out;
    }
    for y in 0..height {
        for x in 0..width {
            out.push(land.in_playable(x, y));
        }
    }
    out
}

/// Row-major ground height from map tiles for the final battle grid.
///
/// Uses isometric cell coords `(tile.rx, tile.ry)` and height `tile.z` — the same
/// fields terrain keeps in its cell table. Never treats projection pixels
/// (`dx`/`dy`) or world blit offsets as height. Out-of-bounds tiles are skipped;
/// cells with no tile stay `0`. Length is always `width.saturating_mul(height)`.
///
/// Stacked TMP packs on one `(rx, ry)` keep a single ground layer (taller `z`
/// wins). Bridge upper decks are stamped later from overlay seed via
/// `bind_terrain` / `seed_field`, not from tile z.
fn collect_ground_levels(map: &Map, width: i32, height: i32) -> Vec<u8> {
    let cells = if width > 0 && height > 0 {
        (width as usize).saturating_mul(height as usize)
    } else {
        0
    };
    let mut levels = vec![0u8; cells];
    if width < 1 || height < 1 {
        return levels;
    }
    let w = width as usize;
    for tile in &map.tiles {
        if tile.rx < 0 || tile.ry < 0 || tile.rx >= width || tile.ry >= height {
            continue;
        }
        let idx = (tile.ry as usize).saturating_mul(w) + (tile.rx as usize);
        if idx >= levels.len() {
            continue;
        }
        // One height per cell index; prefer the taller pack when stacks collide.
        if tile.z >= levels[idx] {
            levels[idx] = tile.z;
        }
    }
    levels
}

/// Preserve the individual TMP terrain bytes after the cliff-back pass.
fn collect_terrain_bytes(land: &Terrain, width: i32, height: i32) -> Vec<u8> {
    let cells = if width > 0 && height > 0 {
        (width as usize).saturating_mul(height as usize)
    } else {
        0
    };
    let mut out = vec![1u8; cells];
    if width < 1 || height < 1 {
        return Vec::new();
    }
    let w = width as usize;
    for y in 0..height {
        for x in 0..width {
            let idx = (y as usize).saturating_mul(w) + (x as usize);
            out[idx] = land.terrain_byte(x, y);
        }
    }
    out
}

/// Authored overlay seed for match `seed_field` (walls / bridges / marks).
fn collect_overlay_seed(map: &Map, width: i32, height: i32) -> Vec<(i32, i32, u16, u8)> {
    let mut out = Vec::with_capacity(map.overlays.len());
    for Overlay { rx, ry, id, data } in &map.overlays {
        if *rx < 0 || *ry < 0 || *rx >= width || *ry >= height {
            continue;
        }
        out.push((*rx, *ry, u16::from(*id), *data));
    }
    out
}

fn normalize_profile(profile: &str) -> &'static str {
    if profile.eq_ignore_ascii_case("ra2") {
        "ra2"
    } else {
        "yuri"
    }
}

fn campaign_faction(map: &Ini, rules: &Sections, profile: &str) -> Option<u8> {
    let house = map.get("Basic", "Player")?.trim();
    let country = map
        .get(house, "Country")
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(house);
    let side = map
        .get(country, "Side")
        .or_else(|| section_field(Some(rules), country, "Side"))?
        .trim();
    let faction = ["GDI", "Nod", "ThirdSide"]
        .iter()
        .position(|name| side.eq_ignore_ascii_case(name))? as u8;
    (faction <= crate::config::max_faction_for_profile(profile)).then_some(faction)
}

fn clamp_faction(faction: u8) -> u8 {
    if faction > 2 { 0 } else { faction }
}

fn apply_skirmish_switches(rules: &mut Sections, setup: &Setup) {
    let section = "MultiplayerDialogSettings";
    let name = rules
        .keys()
        .find(|key| key.eq_ignore_ascii_case(section))
        .cloned()
        .unwrap_or_else(|| section.to_owned());
    let settings = rules.entry(name).or_default();
    let switches = [("Crates", setup.flags[2]), ("SuperWeapons", setup.flags[3])];
    settings.retain(|(key, _)| {
        !switches
            .iter()
            .any(|(name, _)| key.eq_ignore_ascii_case(name))
    });
    settings.extend(switches.map(|(key, enabled)| {
        (
            key.to_owned(),
            if enabled { "yes" } else { "no" }.to_owned(),
        )
    }));
}

/// Clone setup and fill `RANDOM_COUNTRY` once from the match seed.
fn resolved_skirmish_setup(cfg: &Config) -> Setup {
    let mut setup = cfg.setup.clone();
    let resolved =
        setup.resolve_random_countries(cfg.match_seed(), country_count_for_profile(&cfg.profile));
    setup.apply_countries(&resolved);
    setup
}

/// Skirmish inherits menu credits; campaign keeps `None` for scenario funds.
fn resolve_starting_credits(campaign: bool, setup_credits: u32) -> Option<u32> {
    if campaign { None } else { Some(setup_credits) }
}

/// Skirmish short-game follows `flags[0]`; campaign always stays off.
fn resolve_short_game(campaign: bool, flags: [bool; 5]) -> bool {
    !campaign && flags[0]
}

/// Concrete country index for kits / CSF (sentinel collapses to America).
fn concrete_country(country: u8) -> u8 {
    if country == RANDOM_COUNTRY || country > 9 {
        0
    } else {
        country
    }
}

fn player_faction_from_setup(setup: &Setup) -> u8 {
    faction_for_country(concrete_country(setup.rows[0].country))
}

/// Human on row 0 plus every enabled CPU seat (cpu > 0). Never drops extras.
/// Rejects setups where every computer shares the player's non-zero team.
///
/// A LAN room (`lan_humans != 0`) also seats each marked row as a human and
/// does not need a computer. Players use the first [`ONLINE_INITIAL_SEATS`]
/// rows and computers can use any other row, up to [`SOLO_MAX_SEATS`] in all.
/// Its countries must already be resolved.
fn active_skirmish_seats(setup: &Setup) -> Result<Vec<(usize, Seat)>, String> {
    if !(2..=SOLO_MAX_SEATS).contains(&setup.rows.len()) || setup.rows[0].cpu != 0 {
        return Err("invalid skirmish roster".into());
    }
    let mut seats = Vec::with_capacity(setup.rows.len());
    seats.push((0, setup.rows[0]));
    for (row, seat) in setup.rows.iter().enumerate().skip(1) {
        if lan_human(setup.lan_humans, row) {
            // The mask decides who plays. Ignore a CPU level left on the row.
            seats.push((row, Seat { cpu: 0, ..*seat }));
        } else if seat.cpu != 0 {
            seats.push((row, *seat));
        }
    }
    if setup.lan_humans != 0 {
        validate_lan_seats(setup, &seats)?;
        return Ok(seats);
    }
    if seats.len() == 1 {
        return Err("skirmish requires at least one computer opponent".into());
    }
    if !has_hostile_skirmish_opponent(&seats) {
        return Err(
            "skirmish needs a hostile opponent (all computer seats share the player's team)".into(),
        );
    }
    Ok(seats)
}

/// `mask` holds one bit per lobby row, not per combat side.
fn lan_human(mask: u32, row: usize) -> bool {
    mask.checked_shr(row as u32).is_some_and(|v| v & 1 != 0)
}

/// Fail before loading rather than drop a player or guess a country. Every
/// peer checks the same room snapshot, so all of them reach the same result.
fn validate_lan_seats(setup: &Setup, seats: &[(usize, Seat)]) -> Result<(), String> {
    let outside = setup
        .lan_humans
        .checked_shr(setup.rows.len() as u32)
        .is_some_and(|rest| rest != 0);
    if !lan_human(setup.lan_humans, 0) || outside {
        return Err("invalid LAN roster".into());
    }
    // Only players are bound to the first rows. Computers can fill the rest of
    // the roster, and the map starts limit the total.
    if let Some((row, _)) = seats
        .iter()
        .find(|(row, _)| *row >= ONLINE_INITIAL_SEATS && lan_human(setup.lan_humans, *row))
    {
        return Err(format!(
            "LAN seat {row}: players can only use the first {ONLINE_INITIAL_SEATS} rows"
        ));
    }
    if seats.len() < 2 {
        return Err("LAN game requires another player or a computer".into());
    }
    if let Some((row, _)) = seats
        .iter()
        .find(|(_, seat)| usize::from(seat.country) >= COUNTRY_KEYS.len())
    {
        return Err(format!("LAN seat {row}: unresolved country"));
    }
    if !has_hostile_skirmish_opponent(seats) {
        return Err("LAN game needs a hostile opponent (all seats share one team)".into());
    }
    Ok(())
}

fn teams_allied(a: u8, b: u8) -> bool {
    a != 0 && a == b
}

fn has_hostile_skirmish_opponent(seats: &[(usize, Seat)]) -> bool {
    let player_team = seats
        .iter()
        .find(|(row, _)| *row == 0)
        .map(|(_, seat)| seat.team)
        .unwrap_or(0);
    seats
        .iter()
        .any(|(row, seat)| *row != 0 && !teams_allied(player_team, seat.team))
}

/// Pair each enabled seat with the same resolved country used for its starting units.
/// The request always describes row 0 as side 0. A LAN peer picks its own seat
/// after the start, so every peer opens the same battle.
fn bind_skirmish_seats(req: &mut StartRequest, setup: &Setup) -> Result<(), String> {
    let seats = active_skirmish_seats(setup)?;
    req.online = setup.lan_humans != 0;
    (req.skirmish_seats, req.skirmish_countries) = seats
        .into_iter()
        .map(|(row, seat)| {
            let side = Setup::side_for_row(row);
            let country = concrete_country(seat.country) as usize;
            let entry = SkirmishSeat {
                side,
                team: seat.team,
                cpu: if row == 0 { 0 } else { seat.cpu },
            };
            (entry, (side, COUNTRY_KEYS[country].to_owned()))
        })
        .unzip();
    req.player_country = req.skirmish_countries.first().map(|(_, key)| key.clone());
    Ok(())
}

/// Authored maps can use subsequent waypoints for scripting. Only a
/// validated generated recipe can expose the larger range as player starts.
fn assign_start_origins(
    map: &Map,
    seats: &mut [(usize, Seat)],
    recipe_capacity: Option<usize>,
    first: usize,
) -> Result<Vec<(i32, i32)>, String> {
    let limit = recipe_capacity.unwrap_or(CLASSIC_MAX_SEATS);
    let mut free: Vec<_> = map
        .waypoints
        .range(..limit as u32)
        .map(|(&id, &pt)| (id as u8 + 1, pt))
        .collect();
    if free.is_empty() {
        return Err("skirmish requires start waypoints".into());
    }
    let mut claimed = vec![false; limit];
    let mut origins = vec![(0, 0); seats.len()];
    for (i, (row, seat)) in seats.iter().enumerate() {
        let Some(index) = seat.start.checked_sub(1) else {
            continue;
        };
        let waypoint = u32::from(index);
        let Some(&pt) = map
            .waypoints
            .get(&waypoint)
            .filter(|_| usize::from(index) < limit)
        else {
            return Err(format!(
                "skirmish seat {row}: start {} missing waypoint {waypoint}",
                seat.start
            ));
        };
        if std::mem::replace(&mut claimed[usize::from(index)], true) {
            return Err(format!(
                "skirmish seat {row}: start {} already taken",
                seat.start
            ));
        }
        origins[i] = pt;
    }
    free.retain(|&(start, _)| !claimed[usize::from(start - 1)]);
    // Fixed positions and the generated layout already encode their spawn order.
    // On authored maps draw the first unpinned start, then separate opponents.
    if recipe_capacity.is_none() && claimed.iter().all(|&v| !v) && first < free.len() {
        let coords = free.iter().map(|&(_, pt)| pt).collect::<Vec<_>>();
        let mut order = (1..=free.len() as u8).collect::<Vec<_>>();
        order.swap(0, first);
        rera21_match::battle::reorder_starts_farthest(&mut order, &coords, 0);
        free = order
            .into_iter()
            .map(|n| free[usize::from(n - 1)])
            .collect();
    }
    let mut free = free.into_iter();
    for (i, (row, seat)) in seats.iter_mut().enumerate() {
        if seat.start != 0 {
            continue;
        }
        let Some((start, pt)) = free.next() else {
            return Err(format!(
                "skirmish seat {row}: no free start location (need {} distinct starts)",
                origins.len()
            ));
        };
        seat.start = start;
        origins[i] = pt;
    }
    Ok(origins)
}

fn hp_for(kind: u8) -> i32 {
    match kind {
        KIND_BASE => HP_BASE,
        KIND_TANK => HP_TANK,
        _ => HP_INFANTRY,
    }
}

fn unit_dto(id: u32, side: u8, kind: u8, x: i32, y: i32) -> UnitDto {
    UnitDto {
        id,
        side,
        kind,
        x,
        y,
        hp: hp_for(kind),
        type_id: None,
        max_hp: None,
        sight: None,
        sortie: false,
        stride: 0,
        stride_age: 0,
        air_height: 0,
        shared_control: false,
        flash_until: 0,
    }
}

/// Cover every tile and waypoint cell with `width = max_rx + 1`, `height = max_ry + 1`.
fn grid_size(map: &Map, extra: &[(i32, i32)]) -> (i32, i32) {
    let mut max_rx = 0i32;
    let mut max_ry = 0i32;
    for tile in &map.tiles {
        if tile.rx > max_rx {
            max_rx = tile.rx;
        }
        if tile.ry > max_ry {
            max_ry = tile.ry;
        }
    }
    for pt in map.waypoints.values() {
        if pt.0 > max_rx {
            max_rx = pt.0;
        }
        if pt.1 > max_ry {
            max_ry = pt.1;
        }
    }
    for &(rx, ry) in extra {
        if rx > max_rx {
            max_rx = rx;
        }
        if ry > max_ry {
            max_ry = ry;
        }
    }
    (max_rx.saturating_add(1), max_ry.saturating_add(1))
}

fn expand_grid_for_map(width: &mut i32, height: &mut i32, map: &Map) {
    let (w, h) = grid_size(map, &[]);
    if w > *width {
        *width = w;
    }
    if h > *height {
        *height = h;
    }
}

fn expand_grid_for_units(width: &mut i32, height: &mut i32, units: &[UnitDto]) {
    for u in units {
        let need_w = u.x.saturating_add(1);
        let need_h = u.y.saturating_add(1);
        if need_w > *width {
            *width = need_w;
        }
        if need_h > *height {
            *height = need_h;
        }
    }
}

fn skirmish_metadata(sections: &Sections) -> Option<Sections> {
    let mut out = Sections::new();
    for (key, rows) in sections {
        if key.eq_ignore_ascii_case("Lighting") {
            out.insert(key.clone(), rows.clone());
        } else if key.eq_ignore_ascii_case("Basic") {
            let flags: Vec<_> = rows
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("FreeRadar"))
                .cloned()
                .collect();
            if !flags.is_empty() {
                out.insert(key.clone(), flags);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn ini_to_sections(ini: &Ini) -> Sections {
    let mut out = Sections::new();
    for name in ini.names() {
        if name.is_empty() {
            continue;
        }
        let Some(entries) = ini.section(name) else {
            continue;
        };
        out.insert(name.to_string(), entries.to_vec());
    }
    out
}

fn load_rules_sections(lib: &Library, profile: &str) -> Result<Sections, String> {
    let names: &[&str] = if profile == "ra2" {
        &["rules.ini", "rulesmd.ini"]
    } else {
        &["rulesmd.ini", "rules.ini"]
    };
    let mut failures = Vec::new();
    for name in names {
        match lib.read(name) {
            Ok(bytes) => match Ini::parse(&bytes) {
                Ok(ini) => {
                    let sections = ini_to_sections(&ini);
                    if !sections.is_empty() {
                        return Ok(sections);
                    }
                    failures.push(format!("{name}: ini sections missing"));
                }
                Err(e) => failures.push(format!("{name}: {e}")),
            },
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    Err(format!(
        "missing rules ({}); {}",
        names.join(" or "),
        failures.join("; ")
    ))
}

fn load_art_sections_optional(lib: &Library, profile: &str) -> Option<Sections> {
    let names: &[&str] = if profile == "ra2" {
        &["art.ini", "artmd.ini"]
    } else {
        &["artmd.ini", "art.ini"]
    };
    for name in names {
        let Ok(bytes) = lib.read(name) else {
            continue;
        };
        let Ok(ini) = Ini::parse(&bytes) else {
            continue;
        };
        let sections = ini_to_sections(&ini);
        if !sections.is_empty() {
            return Some(sections);
        }
    }
    None
}

fn is_type_list_section_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "infantrytypes"
            | "vehicletypes"
            | "aircrafttypes"
            | "buildingtypes"
            | "overlaytypes"
            | "terraintypes"
            | "smudgetypes"
            | "voxelanims"
            | "particlesystems"
            | "particles"
            | "animations"
            | "warheads"
            | "superweapontypes"
            | "tiberiums"
            | "projectiles"
    ) || lower.ends_with("types")
}

fn find_section_key<'a>(sections: &'a Sections, name: &str) -> Option<&'a str> {
    if let Some((key, _)) = sections.get_key_value(name) {
        return Some(key.as_str());
    }
    let lower = name.to_ascii_lowercase();
    sections
        .keys()
        .find(|k| k.eq_ignore_ascii_case(&lower))
        .map(String::as_str)
}

fn type_names_from_entries(entries: &[(String, String)]) -> HashSet<String> {
    let mut names = HashSet::new();
    for (_, value) in entries {
        let name = value.trim().to_ascii_lowercase();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

fn is_safe_list_key(key: &str) -> bool {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.parse::<u64>().ok().is_some_and(|n| {
        // Mirror JS Number.isSafeInteger for non-negative list keys.
        n <= 9_007_199_254_740_991 && trimmed == n.to_string()
    })
}

fn merge_type_list_entries(target: &mut Vec<(String, String)>, overlay: &[(String, String)]) {
    let mut used_keys: HashSet<String> = HashSet::new();
    let mut used_names: HashSet<String> = HashSet::new();
    let mut next_key: u64 = 0;

    for (key, value) in target.iter() {
        used_keys.insert(key.clone());
        let name = value.trim().to_ascii_lowercase();
        if !name.is_empty() {
            used_names.insert(name);
        }
        if is_safe_list_key(key)
            && let Ok(n) = key.trim().parse::<u64>()
            && n >= next_key
        {
            next_key = n.saturating_add(1);
        }
    }

    for (map_key, value) in overlay {
        let name = value.trim();
        if name.is_empty() {
            continue;
        }
        let name_lower = name.to_ascii_lowercase();
        if used_names.contains(&name_lower) {
            continue;
        }

        let key_str = if is_safe_list_key(map_key) {
            let n = map_key.trim().parse::<u64>().unwrap_or(0);
            let canon = n.to_string();
            if !used_keys.contains(&canon) {
                Some(canon)
            } else {
                None
            }
        } else {
            None
        };

        let key_str = match key_str {
            Some(k) => k,
            None => {
                while used_keys.contains(&next_key.to_string()) {
                    if next_key == u64::MAX {
                        break;
                    }
                    next_key += 1;
                }
                if used_keys.contains(&next_key.to_string()) {
                    continue;
                }
                next_key.to_string()
            }
        };

        used_keys.insert(key_str.clone());
        used_names.insert(name_lower);
        if is_safe_list_key(&key_str)
            && let Ok(assigned) = key_str.parse::<u64>()
            && assigned >= next_key
        {
            next_key = assigned.saturating_add(1);
        }
        target.push((key_str, name.to_string()));
    }
}

// Typed building references allocate missing types in reader order. Keep
// this separate from integer prerequisite lists and arbitrary section names.
const AI_BUILDING_LISTS: &[&str] = &[
    "BuildConst",
    "BuildPower",
    "BuildRefinery",
    "BuildBarracks",
    "BuildTech",
    "BuildWeapons",
    "AlliedBaseDefenses",
    "SovietBaseDefenses",
    "ThirdBaseDefenses",
    "BuildDefense",
    "BuildPDefense",
    "BuildAA",
    "BuildHelipad",
    "BuildRadar",
    "ConcreteWalls",
    "NSGates",
    "EWGates",
    "BuildNavalYard",
    "BuildDummy",
    "NeutralTechBuildings",
];
const GATE_POINTERS: [&str; 4] = ["GDIGateOne", "GDIGateTwo", "NodGateOne", "NodGateTwo"];

const TECHNO_TYPE_LISTS: [&str; 4] = [
    "buildingtypes",
    "vehicletypes",
    "infantrytypes",
    "aircrafttypes",
];
const THREAT_COEFFICIENTS: [&str; 5] = [
    "MyEffectivenessCoefficient",
    "TargetEffectivenessCoefficient",
    "TargetSpecialThreatCoefficient",
    "TargetStrengthCoefficient",
    "TargetDistanceCoefficient",
];

/// A type takes its defaults when its section is first read. Preserve just
/// the inherited values a later General section would otherwise replace.
fn preserve_threat_defaults(base: &mut Sections, map: &Sections, index: &HashMap<String, String>) {
    let Some(general) = find_section_key(map, "General").and_then(|key| map.get(key)) else {
        return;
    };
    let changed: Vec<_> = THREAT_COEFFICIENTS
        .into_iter()
        .filter_map(|field| {
            let key = format!("{field}Default");
            let (_, new) = general
                .iter()
                .rev()
                .find(|(k, _)| k.eq_ignore_ascii_case(&key))?;
            let old = section_field(Some(base), "General", &key)
                .unwrap_or("0")
                .trim();
            (old != new.trim()).then(|| (field, old.to_owned()))
        })
        .collect();
    if changed.is_empty() {
        return;
    }
    for list in TECHNO_TYPE_LISTS {
        let Some((name, entries)) = index.get(list).and_then(|key| base.remove_entry(key)) else {
            continue;
        };
        for (_, id) in &entries {
            let Some(fields) = index
                .get(&id.trim().to_ascii_lowercase())
                .and_then(|key| base.get_mut(key))
            else {
                continue;
            };
            for (field, old) in &changed {
                if !fields.iter().any(|(k, _)| k.eq_ignore_ascii_case(field)) {
                    fields.push(((*field).to_owned(), old.clone()));
                }
            }
        }
        base.insert(name, entries);
    }
}

fn merge_section_entries(
    section: &str,
    target: &mut Vec<(String, String)>,
    overlay: &[(String, String)],
) {
    rera21_match::rules::discard_cleared_weapons(target);
    // Reloading a type resolves prior zero weights against the active defaults.
    // A zero written by the current section still wins, so do this before merging.
    target.retain(|(key, value)| {
        !THREAT_COEFFICIENTS
            .iter()
            .any(|field| key.eq_ignore_ascii_case(field))
            || value.trim().trim_end_matches('%').trim().parse::<f64>() != Ok(0.0)
    });
    let mut index: HashMap<String, usize> = HashMap::new();
    for (i, (key, _)) in target.iter().enumerate() {
        index.insert(key.to_ascii_lowercase(), i);
    }
    for (key, value) in overlay {
        if rera21_match::rules::MineralGlobals::inherits_scan(key, value) {
            continue;
        }
        // Mission flags inherit on an empty or unrecognized boolean. Scatter
        // also exists as a numeric setting outside the mission sections.
        if (((key.eq_ignore_ascii_case("Scatter") || key.eq_ignore_ascii_case("Retaliate"))
            && rera21_match::rules::CombatGlobals::is_mission_section(section))
            || (section.eq_ignore_ascii_case("CombatDamage")
                && (key.eq_ignore_ascii_case("PlayerScatter")
                    || key.eq_ignore_ascii_case("PlayerReturnFire")))
            || key.eq_ignore_ascii_case("ClearAllWeapons")
            || key.eq_ignore_ascii_case("IsTrain")
            || key.eq_ignore_ascii_case("LeaveRubble")
            || key.eq_ignore_ascii_case("IsRubble"))
            && rera21_match::rules::ini_flag(value).is_none()
        {
            continue;
        }
        // An empty read keeps the inherited condition or object reference.
        if value.trim().is_empty()
            && (key.eq_ignore_ascii_case("ConditionYellow")
                || key.eq_ignore_ascii_case("ConditionRed")
                || key.eq_ignore_ascii_case("DamageFireTypes")
                || key.eq_ignore_ascii_case("OreTwinkle")
                || key.eq_ignore_ascii_case("OreTwinkleChance")
                || AI_BUILDING_LISTS
                    .iter()
                    .chain(&GATE_POINTERS)
                    .any(|name| key.eq_ignore_ascii_case(name)))
        {
            continue;
        }
        let lower = key.to_ascii_lowercase();
        if let Some(&at) = index.get(&lower) {
            target[at].1 = value.clone();
        } else {
            index.insert(lower, target.len());
            target.push((key.clone(), value.clone()));
        }
    }
}

/// Only types reloaded by the scenario can see damage from the earlier
/// weapon pass. At that point the type can already change its weapon slot,
/// but changes to damage in this scenario have not been applied yet.
fn selection_front_types(base: &Sections, map: &Sections) -> Vec<String> {
    fn field<'a>(entries: &'a [(String, String)], key: &str) -> Option<&'a str> {
        entries
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim())
    }
    fn first_slot<'a>(
        previous: &'a [(String, String)],
        current: &'a [(String, String)],
        weapon: Option<&'a str>,
    ) -> Option<&'a str> {
        let get = |key: &str| field(current, key).or_else(|| field(previous, key));
        let positive = |key| {
            get(key)
                .and_then(|v| v.parse::<i32>().ok())
                .is_some_and(|n| n > 0)
        };
        if field(current, "ClearAllWeapons")
            .and_then(rera21_match::rules::ini_flag)
            .or_else(|| field(previous, "ClearAllWeapons").and_then(rera21_match::rules::ini_flag))
            .unwrap_or(false)
        {
            return None;
        }
        if positive("TurretCount") {
            if !positive("WeaponCount") {
                return weapon;
            }
            field(current, "Weapon1").or(weapon)
        } else {
            field(current, "Primary").or(weapon)
        }
    }

    let mut front = Vec::new();
    for (name, changes) in map {
        let old = find_section_key(base, name)
            .and_then(|key| base.get(key))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let first = first_slot(&[], old, None);
        let Some(weapon) = first_slot(old, changes, first) else {
            continue;
        };
        if section_field(Some(base), weapon, "Damage")
            .and_then(|v| v.trim().parse::<i32>().ok())
            .is_some_and(|n| n > 0)
        {
            front.push(name.to_ascii_uppercase());
        }
    }
    front.sort_unstable();
    front
}

/// Each typed reference looks up a building type, creating it if needed. Each
/// rules layer reads the AI lists before the four individual gate pointers.
/// Overriding a pointer later does not unregister the original building.
fn building_references(layer: &Sections) -> impl Iterator<Item = &str> {
    let lists = AI_BUILDING_LISTS
        .iter()
        .filter_map(move |key| section_field(Some(layer), "AI", key))
        .flat_map(|list| list.split(','));
    let pointers = GATE_POINTERS
        .into_iter()
        .filter_map(move |key| section_field(Some(layer), "General", key));
    lists.chain(pointers).map(str::trim).filter(|id| {
        !id.is_empty() && !id.eq_ignore_ascii_case("none") && !id.eq_ignore_ascii_case("<none>")
    })
}

/// Merge map INI onto base rules without pulling bulky script sections in.
fn apply_map_rules_overlay(base: Sections, map: &Sections) -> Sections {
    let mut out = base;
    let mut base_index: HashMap<String, String> = HashMap::new();
    for key in out.keys() {
        base_index.insert(key.to_ascii_lowercase(), key.clone());
    }

    preserve_threat_defaults(&mut out, map, &base_index);
    let vehicles = base_index
        .get("vehicletypes")
        .and_then(|id| out.get(id))
        .map(|entries| type_names_from_entries(entries))
        .unwrap_or_default();
    let particle_systems = base_index
        .get("particlesystems")
        .and_then(|id| out.get(id))
        .map(|entries| type_names_from_entries(entries))
        .unwrap_or_default();
    // Names that differ only in case share one section here, such as a soldier
    // and the warhead of its rifle. Only the spelling tells which one a map means.
    let warheads: HashSet<String> = base_index
        .get("warheads")
        .and_then(|id| out.get(id))
        .into_iter()
        .flatten()
        .map(|(_, name)| name.trim().to_owned())
        .collect();
    let mut new_type_ids: HashSet<String> = HashSet::new();
    // Keep map-only definitions through the section filter below. Unresolved
    // references in the stock rules have no building data to import.
    let mut referenced_buildings = Vec::new();
    for id in building_references(&out).chain(building_references(map)) {
        let lower = id.to_ascii_lowercase();
        if !base_index.contains_key(&lower) && find_section_key(map, id).is_none() {
            continue;
        }
        if new_type_ids.insert(lower) {
            referenced_buildings.push((String::new(), id.to_owned()));
        }
    }
    if !referenced_buildings.is_empty() && !base_index.contains_key("buildingtypes") {
        out.insert("BuildingTypes".into(), Vec::new());
        base_index.insert("buildingtypes".into(), "BuildingTypes".into());
    }

    for (map_key, map_entries) in map {
        let lower = map_key.to_ascii_lowercase();
        // A map can select a house's Color, but the named HSV ramps have
        // already been loaded from the rules for this game profile.
        if lower == "colors" {
            continue;
        }
        let Some(base_key) = base_index.get(&lower).cloned() else {
            continue;
        };
        let Some(target) = out.get_mut(&base_key) else {
            continue;
        };
        if lower == "countries" || is_type_list_section_name(&base_key) {
            // List merging appends unique identifiers and keeps existing slots.
            // Include each new definition so house rules see the map's country side.
            let start = target.len();
            merge_type_list_entries(target, map_entries);
            new_type_ids.extend(
                target[start..]
                    .iter()
                    .map(|(_, id)| id.to_ascii_lowercase()),
            );
        } else {
            // A second rules pass inherits the vehicle's resolved SpeedType.
            // Changing Crusher alone must not recompute its running gear.
            if vehicles.contains(&lower)
                && map_entries
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("Crusher"))
                && !target
                    .iter()
                    .chain(map_entries)
                    .any(|(k, _)| k.eq_ignore_ascii_case("SpeedType"))
                && let Some(speed) = rera21_match::rules::inherited_drive_speed(target)
            {
                target.push(("SpeedType".into(), speed.into()));
            }
            // A reloaded system reads its two identifiers from this layer.
            // Numeric parameters still default to the previous values.
            if particle_systems.contains(&lower) {
                target.retain(|(key, _)| {
                    !key.eq_ignore_ascii_case("HoldsWhat")
                        && !key.eq_ignore_ascii_case("BehavesLike")
                });
            }
            // Reloading a warhead starts its armor multipliers at full
            // strength. Flags still inherit, as do wholly absent sections.
            if warheads.contains(map_key)
                && !map_entries
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("Verses"))
                && let Some((_, verses)) = target
                    .iter_mut()
                    .find(|(k, _)| k.eq_ignore_ascii_case("Verses"))
            {
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%".clone_into(verses);
            }
            merge_section_entries(&base_key, target, map_entries);
        }
    }

    // Reserve explicit map slots first. An empty key asks the list merger
    // for the next free number and preserves an already registered type.
    if !referenced_buildings.is_empty()
        && let Some(buildings) = base_index.get("buildingtypes").and_then(|k| out.get_mut(k))
    {
        merge_type_list_entries(buildings, &referenced_buildings);
    }

    for (map_key, map_entries) in map {
        let lower = map_key.to_ascii_lowercase();
        if base_index.contains_key(&lower) {
            continue;
        }
        if !matches!(
            lower.as_str(),
            "specialflags" | "audiovisual" | "combatdamage"
        ) && !rera21_match::rules::CombatGlobals::is_mission_section(&lower)
            && !new_type_ids.contains(&lower)
        {
            continue;
        }
        out.insert(map_key.clone(), map_entries.clone());
        base_index.insert(lower, map_key.clone());
    }

    // Complete game INIs default missing TechLevel to -1. Apply this after
    // map overrides so scenery stays placeable on the map but off the sidebar.
    for list in TECHNO_TYPE_LISTS {
        let Some(list_key) = base_index.get(list) else {
            continue;
        };
        let Some((name, entries)) = out.remove_entry(list_key) else {
            continue;
        };
        for (_, id) in &entries {
            let id = id.trim();
            if id.is_empty() {
                continue;
            }
            let lower = id.to_ascii_lowercase();
            let Some(key) = base_index.get(&lower) else {
                // A name can occupy a numeric list slot without a definition.
                // Keep the slot for map indices and make it unavailable to factories.
                out.insert(id.to_owned(), vec![("TechLevel".into(), "-1".into())]);
                base_index.insert(lower, id.to_owned());
                continue;
            };
            if let Some(fields) = out.get_mut(key) {
                rera21_match::rules::discard_cleared_weapons(fields);
                if !fields
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("TechLevel"))
                {
                    fields.push(("TechLevel".into(), "-1".into()));
                }
            }
        }
        out.insert(name, entries);
    }

    out
}

fn parse_valid_foundation(text: &str) -> Option<(i32, i32)> {
    rera21_match::rules::parse_foundation_size(text)
}

fn valid_foundation_from_entries(entries: &[(String, String)]) -> bool {
    entries
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("foundation") && parse_valid_foundation(v).is_some())
}

fn set_foundation_entry(entries: &mut Vec<(String, String)>, text: &str) {
    for (key, value) in entries.iter_mut() {
        if key.eq_ignore_ascii_case("foundation") {
            *key = "Foundation".into();
            *value = text.to_string();
            return;
        }
    }
    entries.push(("Foundation".into(), text.to_string()));
}

fn entries_field_map(entries: &[(String, String)]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in entries {
        out.insert(k.clone(), v.clone());
    }
    out
}

fn index_art_sections(art: &Sections) -> HashMap<String, HashMap<String, String>> {
    let mut map = HashMap::new();
    for (key, entries) in art {
        let lower = key.to_ascii_lowercase();
        if map.contains_key(&lower) {
            continue;
        }
        map.insert(lower, entries_field_map(entries));
    }
    map
}

fn resolve_art_section_name(
    art_index: &HashMap<String, HashMap<String, String>>,
    type_name: &str,
    rules_image: Option<&str>,
) -> Option<String> {
    if art_index.is_empty() {
        return None;
    }
    let mut queued = HashSet::new();
    let mut candidates = Vec::new();
    let mut push = |name: &str| {
        let n = name.trim();
        if n.is_empty() || n.eq_ignore_ascii_case("none") || n.eq_ignore_ascii_case("null") {
            return;
        }
        let lower = n.to_ascii_lowercase();
        if queued.insert(lower) {
            candidates.push(n.to_string());
        }
    };
    if let Some(img) = rules_image {
        push(img);
    }
    push(type_name);

    let mut chosen = None;
    for name in &candidates {
        if art_index.contains_key(&name.to_ascii_lowercase()) {
            chosen = Some(name.clone());
            break;
        }
    }
    let mut current = chosen?;
    let mut seen = HashSet::new();
    seen.insert(current.to_ascii_lowercase());
    while let Some(art) = art_index.get(&current.to_ascii_lowercase()) {
        let next = art
            .get("Image")
            .or_else(|| art.get("image"))
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        if next.is_empty() || next.eq_ignore_ascii_case("none") || next.eq_ignore_ascii_case("null")
        {
            break;
        }
        let lower = next.to_ascii_lowercase();
        if seen.contains(&lower) || !art_index.contains_key(&lower) {
            break;
        }
        seen.insert(lower);
        current = next.to_string();
    }
    Some(current)
}

fn merge_art_foundations(
    mut rules: Sections,
    art: &Sections,
    mut construction_frames: impl FnMut(&str, bool) -> Option<u16>,
) -> Sections {
    let art_index = index_art_sections(art);
    if art_index.is_empty() {
        return rules;
    }
    let Some(list_key) = find_section_key(&rules, "BuildingTypes").map(str::to_string) else {
        return rules;
    };
    let building_list = rules.get(&list_key).cloned().unwrap_or_default();
    if building_list.is_empty() {
        return rules;
    }

    let mut writes: Vec<(String, String)> = Vec::new();
    let mut seen_types = HashSet::new();
    for (_, type_id_raw) in &building_list {
        let type_id = type_id_raw.trim();
        if type_id.is_empty() {
            continue;
        }
        let type_lower = type_id.to_ascii_lowercase();
        if !seen_types.insert(type_lower) {
            continue;
        }
        let section_key = find_section_key(&rules, type_id).map(str::to_string);
        let entries = section_key
            .as_ref()
            .and_then(|k| rules.get(k))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let has_foundation = valid_foundation_from_entries(entries);
        let fields = entries_field_map(entries);
        let rules_image = fields
            .get("Image")
            .or_else(|| fields.get("image"))
            .map(String::as_str);
        let Some(art_name) = resolve_art_section_name(&art_index, type_id, rules_image) else {
            continue;
        };
        let Some(art_fields) = art_index.get(&art_name.to_ascii_lowercase()) else {
            continue;
        };
        // Keep timing from the same Image section as the animated building.
        // Explicit scenario values win even when the foundation was supplied.
        if let Some(entries) = section_key.as_ref().and_then(|k| rules.get_mut(k)) {
            if art_fields.keys().any(|k| k.eq_ignore_ascii_case("Buildup")) {
                let gate = crate::art::flag_yes(
                    entries
                        .iter()
                        .rev()
                        .find(|(k, _)| k.eq_ignore_ascii_case("Gate"))
                        .map(|(_, v)| v.as_str()),
                );
                if let Some(frames) = construction_frames(&art_name, gate) {
                    entries.push(("BuildupFrames".into(), frames.to_string()));
                }
            }
            if !entries
                .iter()
                .any(|(key, _)| key.eq_ignore_ascii_case("Height"))
            {
                let raw = art_fields
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("Height"))
                    .map(|(_, value)| value.as_str());
                entries.push((
                    "Height".into(),
                    crate::art::parse_building_height(raw).to_string(),
                ));
            }
            for name in [
                "IsAnimDelayedFire",
                "DelayedFireDelay",
                "FireUp",
                "ToOverlay",
                "DamageLevels",
            ] {
                if entries
                    .iter()
                    .any(|(key, _)| key.eq_ignore_ascii_case(name))
                {
                    continue;
                }
                if let Some((_, value)) = art_fields
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                {
                    entries.push((name.to_string(), value.clone()));
                }
            }
            let seats = entries
                .iter()
                .rev()
                .find(|(k, _)| k.eq_ignore_ascii_case("MaxNumberOccupants"))
                .and_then(|(_, v)| v.trim().parse::<u8>().ok())
                .unwrap_or(0);
            for slot in 0..seats {
                let key = format!("MuzzleFlash{slot}");
                if entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) {
                    continue;
                }
                if let Some((_, v)) = art_fields
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&key))
                {
                    entries.push((key, v.clone()));
                }
            }
            let docks = entries
                .iter()
                .rev()
                .find(|(k, _)| k.eq_ignore_ascii_case("NumberOfDocks"))
                .and_then(|(_, v)| v.trim().parse::<u8>().ok())
                .unwrap_or(0);
            for slot in 0..docks {
                let key = format!("DockingOffset{slot}");
                if entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) {
                    continue;
                }
                if let Some((_, v)) = art_fields
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&key))
                {
                    entries.push((key, v.clone()));
                }
            }
        }
        if has_foundation {
            continue;
        }
        let foundation_text = art_fields
            .get("Foundation")
            .or_else(|| art_fields.get("foundation"))
            .map(String::as_str)
            .unwrap_or("");
        let Some((w, h)) = parse_valid_foundation(foundation_text) else {
            continue;
        };
        writes.push((type_id.to_string(), format!("{w}x{h}")));
    }

    if writes.is_empty() {
        return rules;
    }

    let mut out = rules;
    for (type_id, text) in writes {
        let key = match find_section_key(&out, &type_id).map(str::to_string) {
            Some(k) => k,
            None => {
                out.insert(type_id.clone(), Vec::new());
                type_id.clone()
            }
        };
        let Some(entries) = out.get_mut(&key) else {
            continue;
        };
        if valid_foundation_from_entries(entries) {
            continue;
        }
        set_foundation_entry(entries, &text);
    }
    out
}

/// Bind weapon sockets and infantry action timing once per map.
/// Preserve explicit scenario overrides.
fn merge_weapon_mounts(
    rules: &mut Sections,
    art: &Sections,
) -> BTreeMap<String, InfantryDeployTiming> {
    let mut timings = BTreeMap::new();
    // Vertical voxel rounds use the mount-to-target bearing to initialise
    // their speed. Resolve that property along with sockets, before play.
    for (id, entries) in rules.iter_mut() {
        if !entries
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("Vertical"))
            || entries.iter().any(|(k, _)| k.eq_ignore_ascii_case("Voxel"))
        {
            continue;
        }
        let image = entries
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case("Image"))
            .map_or(id.as_str(), |(_, v)| v.trim());
        if let Some(value) = section_field(Some(art), image, "Voxel") {
            entries.push(("Voxel".into(), value.to_owned()));
        }
    }
    // Index section names only. Keep field order and duplicate precedence
    // intact without copying every key and value in the art file.
    let mut sections = HashMap::with_capacity(art.len());
    for (name, rows) in art {
        sections
            .entry(name.to_ascii_lowercase())
            .or_insert(rows.as_slice());
    }
    let types: Vec<_> = [
        "VehicleTypes",
        "AircraftTypes",
        "InfantryTypes",
        "BuildingTypes",
    ]
    .iter()
    .filter_map(|&name| {
        Some((
            rules.get(find_section_key(rules, name)?)?,
            name == "InfantryTypes",
        ))
    })
    .flat_map(|(rows, infantry)| {
        rows.iter()
            .map(move |(_, id)| (id.trim().to_owned(), infantry))
    })
    .collect();
    for (id, infantry) in types {
        let Some(key) = find_section_key(rules, &id).map(str::to_owned) else {
            continue;
        };
        let Some(entries) = rules.get_mut(&key) else {
            continue;
        };
        let image = entries
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case("Image"))
            .map_or(id.as_str(), |(_, v)| v.trim());
        let Some(&fields) = sections
            .get(&image.to_ascii_lowercase())
            .or_else(|| sections.get(&id.to_ascii_lowercase()))
        else {
            continue;
        };
        if infantry {
            // Follow the body image redirect. FireUp on the Sequence is a
            // sprite strip, whereas FireUp on the image is a scalar delay.
            let body = fields
                .iter()
                .rev()
                .find(|(k, _)| k.eq_ignore_ascii_case("Image"))
                .map(|(_, value)| value.trim().to_ascii_lowercase())
                .filter(|name| !matches!(name.as_str(), "" | "null" | "none"))
                .and_then(|name| {
                    sections.get(name.trim_end_matches(".shp").trim_end_matches(".vxl"))
                })
                .copied()
                .unwrap_or(fields);
            if !entries
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("Crawls"))
                && let Some((_, value)) = body
                    .iter()
                    .rev()
                    .find(|(k, _)| k.eq_ignore_ascii_case("Crawls"))
            {
                entries.push(("Crawls".into(), value.clone()));
            }
            for action in ["FireUp", "FireProne", "SecondaryFire", "SecondaryProne"] {
                if !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(action))
                    && let Some((_, value)) = body
                        .iter()
                        .rev()
                        .find(|(k, _)| k.eq_ignore_ascii_case(action))
                    && value.trim().parse::<i16>().is_ok()
                {
                    entries.push((action.into(), value.clone()));
                }
            }
            if let Some((_, name)) = body
                .iter()
                .rev()
                .find(|(k, _)| k.eq_ignore_ascii_case("Sequence"))
                && let Some(sequence) = sections.get(&name.trim().to_ascii_lowercase())
            {
                let frames = |action: &str| {
                    let (_, strip) = sequence
                        .iter()
                        .rev()
                        .find(|(k, _)| k.eq_ignore_ascii_case(action))?;
                    strip.split(',').nth(1)?.trim().parse::<u16>().ok()
                };
                let first = frames("Die1").unwrap_or_default();
                let second = frames("Die2").unwrap_or_default();
                let timing = InfantryDeployTiming {
                    death: [
                        first,
                        second,
                        frames("WetDie1").unwrap_or(first),
                        frames("WetDie2").unwrap_or(second),
                    ],
                    deploy: frames("Deploy").unwrap_or_default(),
                    undeploy: frames("Undeploy").unwrap_or_default(),
                    fire: frames("DeployedFire")
                        .filter(|&n| n > 0)
                        .or_else(|| frames("DeployFire"))
                        .unwrap_or_default(),
                };
                if timing != InfantryDeployTiming::default() {
                    timings.insert(id, timing);
                }
                for (action, key) in [
                    ("FireFly", "FireFlyFrames"),
                    ("Hover", "HoverFrames"),
                    ("SecondaryFire", "SecondaryFireFrames"),
                    ("SecondaryProne", "SecondaryProneFrames"),
                ] {
                    if !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(key))
                        && let Some(frames) = frames(action)
                    {
                        entries.push((key.into(), frames.to_string()));
                    }
                }
            }
        }
        // Passenger gun ports and exchangeable armaments are numbered, and may
        // be sparse. Preserve explicit map overrides exactly as for the hull's
        // own weapons.
        // Last definition wins, including case variants. Restore source order
        // only for the newly inherited fields, leaving map entries untouched.
        let inherited = entries.len();
        for (name, value) in fields.iter().rev() {
            if is_numbered_socket(name)
                && !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
            {
                entries.push((name.to_owned(), value.clone()));
            }
        }
        entries[inherited..].reverse();
        for name in [
            "PrimaryFireFLH",
            "PrimaryFirePixelOffset",
            "PrimaryFireDualOffset",
            "SecondaryFireFLH",
            "ElitePrimaryFireFLH",
            "EliteSecondaryFireFLH",
            "TurretOffset",
            "SecondSpawnOffset",
        ] {
            if !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
                && let Some((_, value)) = fields
                    .iter()
                    .rev()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
            {
                entries.push((name.to_owned(), value.clone()));
            }
        }
    }
    timings
}

/// `AlternateFLH0`, `Weapon1FLH` and `EliteWeapon1FLH`, for any number.
fn is_numbered_socket(name: &str) -> bool {
    [
        ("AlternateFLH", ""),
        ("Weapon", "FLH"),
        ("EliteWeapon", "FLH"),
    ]
    .into_iter()
    .any(|(head, tail)| {
        name.len() > head.len() + tail.len()
            && name
                .get(..head.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(head))
            && name
                .get(name.len() - tail.len()..)
                .is_some_and(|s| s.eq_ignore_ascii_case(tail))
            && name[head.len()..name.len() - tail.len()]
                .parse::<u8>()
                .is_ok()
    })
}

/// Bind the visible cel count and period before the simulation creates any
/// units, including units built later. The player data on disk is unchanged.
fn merge_deployment_timing(
    rules: &mut Sections,
    mut timing: impl FnMut(&str) -> Option<(u16, u16)>,
) {
    for entries in rules.values_mut() {
        let field = |name: &str| {
            entries
                .iter()
                .rev()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.trim())
        };
        let Some(name) = field("DeployingAnim") else {
            continue;
        };
        if !field("DeployToLand").is_some_and(|v| {
            v == "1" || v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true")
        }) {
            continue;
        }
        let Some((frames, ticks)) = timing(name) else {
            continue;
        };
        entries.push(("DeployFrames".into(), frames.to_string()));
        entries.push(("DeployFrameTicks".into(), ticks.to_string()));
    }
}

fn section_field<'a>(
    sections: Option<&'a Sections>,
    section: &str,
    field: &str,
) -> Option<&'a str> {
    let sections = sections?;
    let key = find_section_key(sections, section)?;
    let entries = sections.get(key)?;
    entries
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(field))
        .map(|(_, v)| v.as_str())
}

/// A hidden map building owns only a construction reservation and any light
/// sources. The house passes must not turn it into a tactical object.
pub(crate) fn invisible_structure(rules: Option<&Sections>, type_id: &str) -> bool {
    section_field(rules, type_id, "InvisibleInGame").is_some_and(sites::flag_yes)
}

fn parse_ore_gem_value(raw: &str, fallback: u32) -> u32 {
    let value = raw.trim();
    if value.is_empty() {
        return fallback;
    }
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return fallback;
    }
    match value.parse::<u32>() {
        Ok(n) if (1..=i32::MAX as u32).contains(&n) => n,
        _ => fallback,
    }
}

fn mineral_image(rules: Option<&Sections>, i: usize) -> (&str, i32) {
    let names = ["Riparius", "Cruentus", "Vinifera", "Aboreus"];
    let section = section_field(rules, "Tiberiums", &i.to_string())
        .unwrap_or(names[i])
        .trim();
    let image = section_field(rules, section, "Image")
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(i as i32 + 1);
    (section, image)
}

/// Map the merged species list to its image groups once. First group wins
/// when multiple species use the same artwork.
fn resolve_ore_unit_prices(rules: Option<&Sections>) -> [Option<u32>; 256] {
    let mut prices = [None; 256];
    let mut ordinary = ORE_STAGE_CREDITS;
    for i in 0..4 {
        let (section, image) = mineral_image(rules, i);
        let Some((base, count)) = rera21_match::battle::mineral_image_range(image) else {
            continue;
        };
        let fallback = if i == 1 { GEM_STAGE_CREDITS } else { ordinary };
        let price = parse_ore_gem_value(
            section_field(rules, section, "Value").unwrap_or(""),
            fallback,
        );
        if i == 0 {
            ordinary = price;
        }
        for id in base..base + count {
            prices[usize::from(id)].get_or_insert(price);
        }
    }
    prices
}

type MapMinerals = (Vec<[i32; 4]>, Vec<[i32; 2]>, Vec<(i32, i32, u8)>);

/// Resolve opening ore stages before either the field or the renderer reads them.
/// A zero stage is still a mineral cell. Later growth and cuts own their own stages.
fn collect_ore_list(
    map: &mut Map,
    width: i32,
    height: i32,
    prices: &[Option<u32>; 256],
    profile: &str,
) -> MapMinerals {
    let mut gems = Vec::new();
    let mut variants = Vec::new();
    // Keep the first overlay per cell. Variants of one mineral share a base,
    // including slopes, even when two different minerals have the same price.
    let mut by_cell = HashMap::new();
    for (index, overlay) in map.overlays.iter().enumerate() {
        let (x, y, id) = (overlay.rx, overlay.ry, overlay.id);
        if x < 0 || y < 0 || x >= width || y >= height {
            continue;
        }
        let Some(price) = prices[usize::from(id)] else {
            continue;
        };
        let Some(base) = rera21_match::battle::mineral_base_for_id(id) else {
            continue;
        };
        by_cell.entry((x, y)).or_insert_with(|| {
            variants.push((x, y, id));
            if base == 27 {
                gems.push([x, y]);
            }
            (index, base, price)
        });
    }

    let mut ore = Vec::with_capacity(by_cell.len());
    for (&(x, y), &(index, base, price)) in &by_cell {
        let data = &mut map.overlays[index].data;
        if profile == "ra2" {
            // Classic maps derive the stage from the fraction of eight neighbors
            // of the same species, rounded to the nearest of twelve stages.
            let mut neighbors = 0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if (dx != 0 || dy != 0)
                        && by_cell
                            .get(&(x + dx, y + dy))
                            .is_some_and(|&(_, b, _)| b == base)
                    {
                        neighbors += 1;
                    }
                }
            }
            *data = (neighbors * 11 + 4) / 8;
        }
        ore.push([x, y, i32::from(*data), price as i32]);
    }
    ore.sort_unstable_by_key(|cell| (cell[1], cell[0]));
    (ore, gems, variants)
}

fn cell_key(x: i32, y: i32) -> u64 {
    (u64::from(x as u32) << 32) | u64::from(y as u32)
}

fn cell_placement_blocked(land: &Terrain, x: i32, y: i32) -> bool {
    match land.surface(x, y) {
        SURFACE_LAND => false,
        SURFACE_VOID | SURFACE_WATER | SURFACE_BLOCKED => true,
        _ => true,
    }
}

/// Resolve the four map planes with one tile lookup per cell. A missing
/// open-water plane means the caller has only supplied movement surfaces.
fn bind_surface_masks(req: &mut StartRequest, tile: impl Fn(i32, i32) -> (u8, bool)) {
    let width = req.width as usize;
    let bytes = (width * req.height as usize).div_ceil(8);
    let mut blocked = vec![0; bytes];
    let mut water = vec![0; bytes];
    let mut voids = vec![0; bytes];
    let mut open = vec![0; bytes];
    for y in 0..req.height {
        for x in 0..req.width {
            let (surface, open_water) = tile(x, y);
            let i = y as usize * width + x as usize;
            let bit = 1u8 << (i % 8);
            match surface {
                SURFACE_VOID => voids[i / 8] |= bit,
                SURFACE_WATER => water[i / 8] |= bit,
                SURFACE_BLOCKED => blocked[i / 8] |= bit,
                _ => {}
            }
            if open_water {
                open[i / 8] |= bit;
            }
        }
    }
    let codec = base64::engine::general_purpose::STANDARD;
    req.blocked_bits = codec.encode(blocked);
    if open != water {
        req.open_water_bits = codec.encode(open);
    }
    if water.iter().any(|&v| v != 0) {
        req.water_bits = codec.encode(water);
    }
    if voids.iter().any(|&v| v != 0) {
        req.void_bits = codec.encode(voids);
    }
}

fn deploys_into_of(rules: Option<&Sections>, type_id: &str) -> String {
    section_field(rules, type_id, "DeploysInto")
        .unwrap_or("")
        .trim()
        .to_string()
}

fn deploy_pad_size(deploys_into: &str) -> (i32, i32) {
    let id = deploys_into.trim().to_ascii_uppercase();
    if matches!(id.as_str(), "GAWEAP" | "NAWEAP" | "YAWEAP") {
        (5, 3)
    } else {
        (BASE_FOOTPRINT, BASE_FOOTPRINT)
    }
}

fn reserve_base_footprint(
    occupied: &mut HashSet<u64>,
    bx: i32,
    by: i32,
    width: i32,
    height: i32,
    fw: i32,
    fh: i32,
) {
    for dy in 0..fh {
        for dx in 0..fw {
            let x = bx + dx;
            let y = by + dy;
            if x < 0 || y < 0 || x >= width || y >= height {
                continue;
            }
            occupied.insert(cell_key(x, y));
        }
    }
}

/// Map start cells point at the MCV itself; escort pads use MCV − offset as
/// top-left, clamped so a border spawn does not invent a negative anchor.
fn mcv_pad_top_left(mcv_x: i32, mcv_y: i32) -> (i32, i32) {
    (
        mcv_x.saturating_sub(DEPLOY_ANCHOR_OFFSET).max(0),
        mcv_y.saturating_sub(DEPLOY_ANCHOR_OFFSET).max(0),
    )
}

/// True when the authored start cell itself is in-bounds and walkable.
fn skirmish_origin_legal(
    width: i32,
    height: i32,
    origin: (i32, i32),
    mut is_blocked: impl FnMut(i32, i32) -> bool,
) -> bool {
    let (x, y) = origin;
    x >= 0 && y >= 0 && x < width && y < height && !is_blocked(x, y)
}

/// Deploy-pad clear check that tolerates the seat's own MCV cell already marked.
fn mcv_pad_clear(
    size: (i32, i32),
    pad: (i32, i32),
    footprint: (i32, i32),
    mcv: (i32, i32),
    occupied: &HashSet<u64>,
    mut is_blocked: impl FnMut(i32, i32) -> bool,
) -> bool {
    let (width, height) = size;
    let (bx, by) = pad;
    let (fw, fh) = footprint;
    if fw < 1 || fh < 1 {
        return false;
    }
    for dy in 0..fh {
        for dx in 0..fw {
            let x = bx + dx;
            let y = by + dy;
            if x < 0 || y < 0 || x >= width || y >= height {
                return false;
            }
            if (x, y) != mcv && occupied.contains(&cell_key(x, y)) {
                return false;
            }
            if is_blocked(x, y) {
                return false;
            }
        }
    }
    true
}

/// Register one faction MCV on the authored start cell (MCV position, not yard TL).
fn register_skirmish_mcv(
    units: &mut Vec<UnitDto>,
    types: &mut BTreeMap<String, String>,
    next_id: &mut u32,
    side: u8,
    base: &str,
    mcv_cell: (i32, i32),
) {
    let base_id = *next_id;
    *next_id = next_id.saturating_add(1);
    units.push(unit_dto(base_id, side, KIND_TANK, mcv_cell.0, mcv_cell.1));
    types.insert(base_id.to_string(), base.to_string());
}

#[allow(clippy::too_many_arguments)]
fn place_skirmish_mcv(
    land: &Terrain,
    width: i32,
    height: i32,
    occupied: &mut HashSet<u64>,
    units: &mut Vec<UnitDto>,
    types: &mut BTreeMap<String, String>,
    next_id: &mut u32,
    side: u8,
    origin: (i32, i32),
    base: &str,
    rules: Option<&Sections>,
) {
    let (ox, oy) = origin;
    occupied.insert(cell_key(ox, oy));
    register_skirmish_mcv(units, types, next_id, side, base, origin);

    // Reserve deploy pad when free so budget escorts and AI deploy stay clear.
    let (fw, fh) = deploy_pad_size(&deploys_into_of(rules, base));
    let pad = mcv_pad_top_left(ox, oy);
    let pad_ok = mcv_pad_clear((width, height), pad, (fw, fh), origin, occupied, |x, y| {
        cell_placement_blocked(land, x, y)
    });
    if pad_ok {
        reserve_base_footprint(occupied, pad.0, pad.1, width, height, fw, fh);
    }
}

fn register_escort(
    units: &mut Vec<UnitDto>,
    types: &mut BTreeMap<String, String>,
    spots: &mut Vec<(u32, u8)>,
    next_id: &mut u32,
    side: u8,
    escort: rera21_match::battle::Escort<'_>,
) {
    let id = *next_id;
    *next_id = next_id.saturating_add(1);
    units.push(unit_dto(id, side, escort.kind, escort.x, escort.y));
    types.insert(id.to_string(), escort.type_id.to_owned());
    if let Some(spot) = escort.spot {
        spots.push((id, spot));
    }
}

/// Map placements reserve cells before seat MCVs and cost-budgeted escorts.
fn skirmish_units_with_sites(
    req: &mut StartRequest,
    land: &mut Terrain,
    map_ini: &Ini,
    setup: &Setup,
    profile: &str,
    map_id: &str,
    seed: u32,
) -> Result<(HashMap<u32, u8>, OpeningPlan), String> {
    let mut seats = active_skirmish_seats(setup)?;
    let capacity = generated_capacity(profile, map_id);
    let mut ground = HashSet::new();
    let (mut facings, mut order) = campaign::populate_neutral(req, map_ini, land, &mut ground)?;
    let mut occupied = ground.into_iter().map(|(x, y)| cell_key(x, y)).collect();
    let (width, height) = (req.width, req.height);
    let site_health = sites::adopt_neutral_sites(
        land,
        map_ini,
        req.rules.as_ref(),
        width,
        height,
        &mut sites::SiteOut {
            occupied: &mut occupied,
            units: &mut req.units,
            types: &mut req.types,
            foundations: &mut req.foundations,
            facings: &mut facings,
            sites: Some(&mut req.hidden_sites),
            hidden: Some(&mut req.hidden_cells),
            markers: None,
            placements: Some(&mut order),
            owners: Some(&mut req.owners),
            object_tags: None,
        },
    );
    req.map_health.extend(site_health);
    order.finish(req);

    let sections = req.rules.as_ref().ok_or("missing skirmish rules")?;
    let base_game = profile.eq_ignore_ascii_case("ra2");
    let rules = Rules::skirmish(sections, base_game);
    let choices = if capacity.is_some() || seats.iter().any(|(_, seat)| seat.start != 0) {
        0
    } else {
        land.map.waypoints.range(..CLASSIC_MAX_SEATS as u32).count() as u8
    };
    let (stream, first) = rera21_match::battle::OpeningSequence::load_map(
        seed,
        base_game,
        seats.len(),
        choices,
        &req.placement_order,
        &req.unplaced_reports,
        |id| {
            req.types
                .get(&id.to_string())
                .and_then(|name| rules.get(name))
        },
    );
    let origins = assign_start_origins(&land.map, &mut seats, capacity, first)?;
    let first_mobile = req.units.len();
    let mut plan = opening::plan_opening(&rules, setup, map_id, &seats)?;
    let countries = opening::resolved_country_ids(&seats);
    let mut forces = plan.starting_forces(&rules, &countries, stream);
    let last = i32::try_from(land.map.width.saturating_add(land.map.height))
        .unwrap_or(i32::MAX)
        .saturating_sub(1);
    let mut next_id = req.units.last().map_or(1, |u| u.id.saturating_add(1));
    // Keep future anchors clear, including those in the generated layouts.
    let mut reserved: HashSet<_> = origins.iter().map(|&(x, y)| cell_key(x, y)).collect();
    for (i, (row, _)) in seats.iter().enumerate() {
        let side = Setup::side_for_row(*row);
        let base = forces
            .base_unit(&rules, i)
            .ok_or_else(|| format!("no eligible BaseUnit for {}", countries[i]))?;
        reserved.remove(&cell_key(origins[i].0, origins[i].1));
        let base_cell = forces
            .place_base(origins[i], last, |x, y| {
                let key = cell_key(x, y);
                !reserved.contains(&key)
                    && !occupied.contains(&key)
                    && skirmish_origin_legal(width, height, (x, y), |x, y| {
                        !land.in_playable(x, y) || cell_placement_blocked(land, x, y)
                    })
            })
            .ok_or_else(|| format!("skirmish seat {row}: no legal base cell"))?;
        place_skirmish_mcv(
            land,
            width,
            height,
            &mut occupied,
            &mut req.units,
            &mut req.types,
            &mut next_id,
            side,
            base_cell,
            base,
            Some(sections),
        );
        let refund = forces.deploy(
            i,
            origins[i],
            last,
            |unit, x, y| {
                if x < 0 || y < 0 || x >= width || y >= height || !land.in_playable(x, y) {
                    return false;
                }
                let allowed = match land.surface(x, y) {
                    SURFACE_LAND => unit.mobility != 1,
                    SURFACE_WATER => matches!(unit.mobility, 1..=3),
                    _ => false,
                };
                allowed && !reserved.contains(&cell_key(x, y)) && occupied.insert(cell_key(x, y))
            },
            |escort| {
                req.opening_escorts.push(next_id);
                register_escort(
                    &mut req.units,
                    &mut req.types,
                    &mut req.infantry_spots,
                    &mut next_id,
                    side,
                    escort,
                )
            },
        );
        plan.remainders.push(refund);
    }
    req.opening_state = Some(forces.finish(req.units[first_mobile..].iter().map(|u| u.id))?);
    Ok((facings, plan))
}

#[cfg(test)]
mod tests;
