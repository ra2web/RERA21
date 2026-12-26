//! Native map → typed [`StartRequest`] → [`BattleSession::start_native`].
//!
//! Loads real map/rules/art INI through [`Library`], builds terrain masks and
//! skirmish/campaign start payloads, then starts the shared match session with
//! playable / ground / facing binds before the first script tick.

mod opening;
mod sites;
mod smudges;
mod gas;
mod skirmish_ai;

use crate::campaign;
use crate::config::{
    Config, RANDOM_COUNTRY, Seat, Setup, country_count_for_profile, faction_for_country,
};
use crate::library::Library;
use crate::terrain::{SURFACE_BLOCKED, SURFACE_LAND, SURFACE_VOID, SURFACE_WATER, Terrain};
use base64::Engine;
use rera21_assets::ini::Ini;
use rera21_assets::map::{Map, Overlay};
use rera21_match::battle::{
    BattleResponse, BattleSession, NativeOpening, OpeningPlan, SkirmishSeat, StartRequest, UnitDto,
};
use rera21_match::mission::Sections;
use rera21_match::rules::InfantryDeployTiming;
use std::collections::{BTreeMap, HashMap, HashSet};

use rera21_match::battle::MAX_MAP_AXIS as MAX_DIM;
const KIND_INFANTRY: u8 = 0;
const KIND_TANK: u8 = 1;
const KIND_BASE: u8 = 2;
const HP_INFANTRY: i32 = 100;
const HP_TANK: i32 = 240;
const HP_BASE: i32 = 800;
const BASE_FOOTPRINT: i32 = 4;
const FORMATION_MIN: i32 = 3;
const FORMATION_MAX: i32 = 5;
const DEPLOY_ANCHOR_OFFSET: i32 = 1;
const ORE_STAGE_CREDITS: u32 = 25;
const GEM_STAGE_CREDITS: u32 = 50;
const SKIRMISH_START_SLOTS: u8 = 8;

/// Faction index 0 allied / 1 soviet / 2 yuri.
struct FactionKit {
    base: &'static str,
    mcv: &'static str,
    /// Kit tank id retained for faction tables (escorts resolve from rules costs).
    #[allow(dead_code)]
    tank: &'static str,
    infantry: &'static str,
}

const FACTION_SKIRMISH: [FactionKit; 3] = [
    FactionKit {
        base: "GACNST",
        mcv: "AMCV",
        tank: "MTNK",
        infantry: "E1",
    },
    FactionKit {
        base: "NACNST",
        mcv: "SMCV",
        tank: "HTNK",
        infantry: "E2",
    },
    FactionKit {
        base: "YACNST",
        mcv: "PCV",
        tank: "LTNK",
        infantry: "INIT",
    },
];

/// Keep the selection policy fixed alongside the merged UI rules for this battle.
pub struct ClientRules {
    pub hud: Ini,
    pub front_types: Vec<String>,
}

/// Loaded session tuple: terrain, match session, start response, map INI, client rules, and
/// map-authored initial facings (final unit id → map facing `0..255`).
pub type LoadedScenario = (
    Terrain,
    BattleSession,
    BattleResponse,
    Ini,
    ClientRules,
    HashMap<u32, u8>,
);

/// Load map + rules, build a typed start request, and dispatch into a new session.
///
/// Local skirmish and campaign both set `StartRequest.shroud` so fog can consume
/// `match::vision` (large maps limited by that carrier). Returns the parsed map
/// [`Ini`] for decor/render. Skirmish reads [`Config::setup`]: player faction
/// follows seat country, starts use seat locations (random fills unused 1..8
/// slots without reuse), and escorts follow match opening budgets from
/// UnitCount + country-owned costs (MCV always separate; still present at 0).
/// Every enabled seat opens as a faction MCV on its map start cell (waypoint is
/// the MCV cell, not yard top-left). Each seat keeps its country kit and raw
/// [`Setup::side_for_row`] owner. Opening funds use `setup.credits` via
/// `starting_credits` (campaign leaves `None`); stock leftovers apply after
/// native start. `short_game` uses [`resolve_short_game`]. Skirmish fills
/// `skirmish_seats` from enabled rows; same-team setups with no hostile opponent
/// are rejected. Campaign paths leave seats empty.
pub fn load(lib: &mut Library, cfg: &mut Config) -> Result<LoadedScenario, String> {
    let profile = normalize_profile(&cfg.profile);
    let map_name = cfg.map.trim();
    if map_name.is_empty() {
        return Err("missing map name".into());
    }

    let map_bytes = lib.read(map_name)?;
    let (map, title) = Map::parse_with_name(&map_bytes).map_err(|e| format!("{map_name}: {e}"))?;
    let map_ini = Ini::parse(&map_bytes).map_err(|e| format!("{map_name}: {e}"))?;
    let mut rules = load_rules_sections(lib, profile)?;
    let map_sections = ini_to_sections(&map_ini);
    let front_types = selection_front_types(&rules, &map_sections);
    rules = apply_map_rules_overlay(rules, &map_sections);
    // Resolve once before simulation, sidebar assets, audio and saves diverge.
    if cfg.campaign && !cfg.faction_pinned
        && let Some(side) = campaign_faction(&map_ini, &rules, profile)
        && side != cfg.faction
    {
        lib.select_side(side)?;
        cfg.faction = side;
    }
    let mut land = Terrain::load(lib, profile, map)?;
    land.scenario_title = title;
    let cliff_back = section_field(Some(&rules), "General", "CliffBackImpassability")
        .and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or_default();
    land.apply_cliff_back(cliff_back);
    let art_sections = load_art_sections_optional(lib, profile);
    let art_ini = art_sections.as_ref().map(Ini::from_sections);
    let infantry_deploy_timing = if let (Some(art), Some(ini)) = (&art_sections, &art_ini) {
        rules = merge_art_foundations(rules, art, |name, gate| {
            crate::art::Art::construction_frames(lib, ini, &land.map.theater, name, gate)
        });
        let timing = merge_weapon_mounts(&mut rules, art);
        merge_deployment_timing(&mut rules, |name| crate::art::Art::deployment_timing(lib, ini, name));
        timing
    } else {
        BTreeMap::new()
    };

    let terrain_objects = terrain_occupation(&map_ini, &rules, &land.map.theater, art_sections.as_ref());
    let (mut width, mut height) = grid_size(&land.map, &[]);
    if width < 1 || height < 1 || width > MAX_DIM || height > MAX_DIM {
        return Err(format!("map size {width}x{height} exceeds session limits"));
    }

    // Skirmish: resolve random countries once from the match seed before faction /
    // MCV / escort / tech ownership so loading and battle share one draw.
    let skirmish_setup = if cfg.campaign {
        None
    } else {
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
        difficulty: if cfg.campaign { cfg.difficulty.key().into() } else { "normal".into() },
        rules: Some(rules),
        infantry_deploy_timing,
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
    let mut opening_plan: Option<OpeningPlan> = None;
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
            &mut req, &mut land, &map_ini, setup, profile, map_name, simulation_seed,
        )?;
        opening_plan = Some(plan);
        req.skirmish_ai = req.rules.is_some();
        req.skirmish_assists = setup.assists;
        bind_skirmish_seats(&mut req, setup)?;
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
    let (ore, gems, variants) = collect_ore_list(&land.map, width, height, req.rules.as_ref());

    let (blocked_bits, water_bits, void_bits, has_water, has_void) =
        encode_surface_masks(width, height, &land);
    req.blocked_bits = blocked_bits;
    if has_water {
        req.water_bits = water_bits;
    }
    if has_void {
        req.void_bits = void_bits;
    }

    if req.units.is_empty() {
        return Err("no valid units for session".into());
    }

    // The sidebar must see the same merged type lists, names and flags as
    // the session. Preserve their order before transferring the request.
    let hud_rules = req.rules.as_ref().map(Ini::from_sections).unwrap_or_default();
    // AI definitions belong to the simulation. Keep them out of the sidebar,
    // art lookup and campaign trigger tables.
    if req.skirmish_ai && !req.campaign {
        if let Some(rules) = req.rules.as_mut() {
            skirmish_ai::attach(lib, profile, &map_ini, rules);
        }
    }
    let mut session = BattleSession::new();
    // Playable / height / facings bind inside start_native after reserve and before
    // mission.advance(0) / tick_teams so opening ForceFacing / scatter see real map
    // yaw (not a post-script overwrite). Pass facings by borrow — no full-table clone.
    // Degree remap of authored map bytes is owned elsewhere — pass facings as-is.
    let levels = collect_ground_levels(&land.map, width, height);
    let playable = collect_playable_mask(&land, width, height);
    let mineral_surface = (!ore.is_empty()).then(|| {
        land.mineral_surface(width, height, &hud_rules, &playable)
    });
    let terrain = collect_terrain_bytes(&land, width, height);
    let overlays = collect_overlay_seed(&land.map, width, height);
    let smudges = smudges::authored(&map_ini, &hud_rules, width, height);
    let response = session.start_native(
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
    );
    if matches!(&response, BattleResponse::Error { .. }) {
        return Err(format!("start rejected: {response:?}"));
    }
    if let Some(plan) = opening_plan.as_ref() {
        session.set_ally_build(cfg.setup.flags[4]);
        session.apply_opening_remainders(plan);
    }
    if let (Some(art), Some(ini)) = (&art_sections, &art_ini) {
        crate::art::Art::bind_damage_fires(&mut session, lib, &hud_rules, ini);
        let animations = |field: &'static str| rera21_match::rules::general_animations(
            field, hud_rules.get("General", field).unwrap_or_default(),
        );
        let clouds: Vec<_> = animations("WeatherConClouds").map(|name| {
            let (count, step, _) = smudges::power_art(lib, ini, name);
            (count, step)
        }).collect();
        let bolts = animations("WeatherConBolts");
        let lift = bolts.clone().next().map_or(0, |name| smudges::power_art(lib, ini, name).2 / 2);
        let (frames, step, _) = animations("DominatorFirstAnim").next()
            .map_or((0, 0, 0), |name| smudges::power_art(lib, ini, name));
        let second = animations("DominatorSecondAnim").next()
            .map_or(0, |name| smudges::animation_ticks(lib, ini, name));
        session.configure_power_art(&clouds, bolts.count(), lift, (frames, step), second);
        let intro = smudges::animation_ticks(lib, ini, "NUKEBALL");
        session.set_warhead_intro_ticks(if intro == 0 { 0 } else { intro + 1 });
        let takeoff = animations("NukeTakeOff").next()
            .map_or(0, |name| smudges::animation_ticks(lib, ini, name));
        session.configure_missile_trailers(takeoff, |image| {
            let Some(name) = ini.get(image, "Trailer").map(str::trim).filter(|s| !s.is_empty()) else {
                return (0, 0, 0);
            };
            let delay = ini.get(image, "SpawnDelay").and_then(|s| s.trim().parse().ok()).unwrap_or(3);
            let (frames, step, _) = smudges::power_art(lib, ini, name);
            (delay, frames, step)
        });
        session.configure_impact_clocks(|name| smudges::animation_clock(lib, ini, name));
        session.configure_death_gas(|combat| gas::bind(lib, &hud_rules, ini, combat));
        // Mutations have their own replacement clock. Other named deaths
        // keep their place in the same animation order as weapon impacts.
        for code in [3, 4, 5, 6, 7, 8, 10] {
            if let Some(name) = crate::art::death_name(&hud_rules, code) {
                let (frames, step, _) = smudges::power_art(lib, ini, name.trim());
                if frames != 0 {
                    session.configure_death_sequence(
                        code, smudges::death_sequence(ini, name.trim(), frames, step),
                    );
                }
            }
        }
        let mutation = crate::art::death_name(&hud_rules, 9).and_then(|name| {
            let slot = ini.get(name, "MakeInfantry")?.trim().parse::<usize>().ok()?;
            let ticks = smudges::animation_ticks(lib, ini, name);
            // One visit admits the animation before its first frame timer.
            (ticks > 0).then_some((slot, ticks.saturating_add(1)))
        });
        let ion_ticks = animations("IonBlast").next()
            .map_or(0, |name| smudges::animation_ticks(lib, ini, name));
        session.configure_mutation(mutation, ion_ticks);
        let requires_muzzle_art = cfg.profile.eq_ignore_ascii_case("yuri");
        session.configure_muzzle_timing(|name| {
            // The expansion loads an animation image only when its art
            // section is present. Classic data can use an implicit SHP.
            if requires_muzzle_art && ini.section(name).is_none() {
                0
            } else {
                smudges::animation_ticks(lib, ini, name)
            }
        });
        if let Some(name) = hud_rules.get("General", "InfantryExplode") {
            session.set_infantry_blast_ticks(smudges::animation_ticks(lib, ini, name));
        }
        if let Some(name) = hud_rules.get("General", "MoveFlash") {
            session.set_local_move_flash_ticks(smudges::animation_ticks(lib, ini, name));
        }
        let bindings = crate::art::LossArt::new(&cfg.profile, &hud_rules, ini);
        let mut durations = HashMap::new();
        session.configure_combat_losses(|id, rules| {
            crate::art::Art::combat_loss_profile(&hud_rules, ini, id, Some(rules), &bindings, |name| {
                *durations.entry(name.to_ascii_uppercase())
                    .or_insert_with(|| smudges::animation_ticks(lib, ini, name))
            })
        });
        session.configure_ground_marks(smudges::configure(lib, &hud_rules, art, &bindings, &land, width, height));
        let bolt_ticks = animations("WeatherConBolts")
            .map(|name| smudges::animation_ticks(lib, ini, name)).collect();
        let explosion = animations("WeatherConBoltExplosion").next().unwrap_or_default();
        let duration = if explosion.is_empty() { 0 } else { smudges::animation_ticks(lib, ini, explosion) };
        session.configure_lightning(bolt_ticks, explosion, duration, |rules| {
            crate::art::Art::metallic_profile(&hud_rules, ini, rules, |name| {
                *durations.entry(name.to_ascii_uppercase())
                    .or_insert_with(|| smudges::animation_ticks(lib, ini, name))
            })
        });
    }
    if !session.set_map_resources(&ore, &gems) {
        return Err("map ore rejected".into());
    }
    if let Some(surface) = mineral_surface
        && !session.configure_minerals(&variants, surface)
    {
        return Err("map mineral surfaces rejected".into());
    }
    // initial_facings returned for the desktop motion tracker (not re-seeded).
    let client = ClientRules { hud: hud_rules, front_types };
    Ok((land, session, response, map_ini, client, initial_facings))
}

/// Resolve the ground slots once, using the rules and art for this scenario.
fn terrain_occupation(ini: &Ini, rules: &Sections, theater: &str, art: Option<&Sections>) -> Vec<rera21_match::battle::TerrainObject> {
    use rera21_match::battle::{TerrainObject, armor_index};
    let Some(entries) = ini.section("Terrain") else { return Vec::new() };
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
        if name.is_empty() { continue; }
        let mask = section_field(Some(rules), name, key)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(7) & 7;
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
        let Ok(packed) = location.trim().parse::<i32>() else { continue };
        if packed <= 0 { continue; }
        let Some(&piece) = by_name.get(&name.trim().to_ascii_uppercase()) else { continue };
        out.push(TerrainObject { x: packed % 1000, y: packed / 1000, ..piece });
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
    let country = map.get(house, "Country").map(str::trim).filter(|v| !v.is_empty()).unwrap_or(house);
    let side = map.get(country, "Side")
        .or_else(|| section_field(Some(rules), country, "Side"))?.trim();
    let faction = ["GDI", "Nod", "ThirdSide"].iter()
        .position(|name| side.eq_ignore_ascii_case(name))? as u8;
    (faction <= crate::config::max_faction_for_profile(profile)).then_some(faction)
}

fn clamp_faction(faction: u8) -> u8 {
    if faction > 2 { 0 } else { faction }
}

/// Local match identity → repeatable seed when no platform gameId is present.
///
/// Non-numeric identifiers use the same CRC32 path as the game PRNG factory.
fn local_simulation_seed(map_name: &str) -> u32 {
    crc32fast::hash(map_name.as_bytes())
}

fn apply_skirmish_switches(rules: &mut Sections, setup: &Setup) {
    let section = "MultiplayerDialogSettings";
    let name = rules.keys().find(|key| key.eq_ignore_ascii_case(section))
        .cloned().unwrap_or_else(|| section.to_owned());
    let settings = rules.entry(name).or_default();
    let switches = [("Crates", setup.flags[2]), ("SuperWeapons", setup.flags[3])];
    settings.retain(|(key, _)| !switches.iter().any(|(name, _)| key.eq_ignore_ascii_case(name)));
    settings.extend(switches.map(|(key, enabled)| {
        (key.to_owned(), if enabled { "yes" } else { "no" }.to_owned())
    }));
}

/// Clone setup and fill `RANDOM_COUNTRY` once from the match seed.
fn resolved_skirmish_setup(cfg: &Config) -> Setup {
    let mut setup = cfg.setup.clone();
    let resolved = setup.resolve_random_countries(
        cfg.match_seed(),
        country_count_for_profile(&cfg.profile),
    );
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
fn active_skirmish_seats(setup: &Setup) -> Result<Vec<(usize, Seat)>, String> {
    let mut seats = Vec::with_capacity(8);
    seats.push((0, setup.rows[0]));
    let mut cpus = 0usize;
    for (row, seat) in setup.rows.iter().enumerate().skip(1) {
        if seat.cpu == 0 {
            continue;
        }
        seats.push((row, *seat));
        cpus = cpus.saturating_add(1);
    }
    if cpus == 0 {
        return Err("skirmish requires at least one computer opponent".into());
    }
    if !has_hostile_skirmish_opponent(&seats) {
        return Err(
            "skirmish needs a hostile opponent (all computer seats share the player's team)".into(),
        );
    }
    Ok(seats)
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
fn bind_skirmish_seats(req: &mut StartRequest, setup: &Setup) -> Result<(), String> {
    let seats = active_skirmish_seats(setup)?;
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
            (entry, (side, crate::menu::loading::COUNTRY_KEYS[country].to_owned()))
        })
        .unzip();
    req.player_country = req.skirmish_countries.first().map(|(_, key)| key.clone());
    Ok(())
}

fn start_waypoint_id(start: u8) -> Option<u32> {
    if (1..=SKIRMISH_START_SLOTS).contains(&start) {
        Some(u32::from(start - 1))
    } else {
        None
    }
}

/// Available multiplayer starts: waypoints 0..7 present on the map.
fn available_start_waypoints(map: &Map) -> Vec<u32> {
    (0..u32::from(SKIRMISH_START_SLOTS))
        .filter(|id| map.waypoints.contains_key(id))
        .collect()
}

/// Honour fixed starts first; fill random / unset from unused ids without reuse.
fn assign_start_origins(map: &Map, seats: &[(usize, Seat)]) -> Result<Vec<(i32, i32)>, String> {
    let available = available_start_waypoints(map);
    if available.is_empty() {
        return Err("skirmish requires start waypoints 0..7".into());
    }

    let mut claimed: HashSet<u32> = HashSet::new();
    let mut assigned: Vec<Option<u32>> = vec![None; seats.len()];

    for (i, (row, seat)) in seats.iter().enumerate() {
        let Some(wp) = start_waypoint_id(seat.start) else {
            continue;
        };
        if !map.waypoints.contains_key(&wp) {
            return Err(format!(
                "skirmish seat {row}: start {} missing waypoint {wp}",
                seat.start
            ));
        }
        if !claimed.insert(wp) {
            return Err(format!(
                "skirmish seat {row}: start {} already taken",
                seat.start
            ));
        }
        assigned[i] = Some(wp);
    }

    let mut free: Vec<u32> = available
        .into_iter()
        .filter(|id| !claimed.contains(id))
        .collect();
    free.sort_unstable();

    // TODO(compat): unset / random starts take the lowest free waypoint id in
    // ascending order. Full replacement needs the recorded random-start shuffle,
    // conflict policy, and whether map player-count trims the candidate pool.
    for (i, (row, _)) in seats.iter().enumerate() {
        if assigned[i].is_some() {
            continue;
        }
        let Some(wp) = free.first().copied() else {
            return Err(format!(
                "skirmish seat {row}: no free start location (need {} distinct starts)",
                seats.len()
            ));
        };
        free.remove(0);
        claimed.insert(wp);
        assigned[i] = Some(wp);
    }

    let mut origins = Vec::with_capacity(seats.len());
    for wp in assigned {
        let id = wp.expect("start assigned");
        let pt = waypoint_at(map, id).ok_or_else(|| format!("skirmish missing waypoint {id}"))?;
        origins.push(pt);
    }
    Ok(origins)
}

fn faction_kit(faction: u8) -> &'static FactionKit {
    &FACTION_SKIRMISH[usize::from(clamp_faction(faction))]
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
            let flags: Vec<_> = rows.iter()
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
        if is_safe_list_key(key) {
            if let Ok(n) = key.trim().parse::<u64>() {
                if n >= next_key {
                    next_key = n.saturating_add(1);
                }
            }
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
        if is_safe_list_key(&key_str) {
            if let Ok(assigned) = key_str.parse::<u64>() {
                if assigned >= next_key {
                    next_key = assigned.saturating_add(1);
                }
            }
        }
        target.push((key_str, name.to_string()));
    }
}

fn merge_section_entries(target: &mut Vec<(String, String)>, overlay: &[(String, String)]) {
    let mut index: HashMap<String, usize> = HashMap::new();
    for (i, (key, _)) in target.iter().enumerate() {
        index.insert(key.to_ascii_lowercase(), i);
    }
    for (key, value) in overlay {
        // A zero-length fire list keeps the previously loaded vector.
        if value.trim().is_empty() && key.eq_ignore_ascii_case("DamageFireTypes") {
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
        entries.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim())
    }
    fn first_slot<'a>(
        previous: &'a [(String, String)], current: &'a [(String, String)],
        weapon: Option<&'a str>,
    ) -> Option<&'a str> {
        let get = |key: &str| field(current, key).or_else(|| field(previous, key));
        let positive = |key| get(key).and_then(|v| v.parse::<i32>().ok()).is_some_and(|n| n > 0);
        if crate::art::flag_yes(get("ClearAllWeapons")) {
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
        let old = find_section_key(base, name).and_then(|key| base.get(key))
            .map(Vec::as_slice).unwrap_or_default();
        let first = first_slot(&[], old, None);
        let Some(weapon) = first_slot(old, changes, first) else { continue };
        if section_field(Some(base), weapon, "Damage")
            .and_then(|v| v.trim().parse::<i32>().ok()).is_some_and(|n| n > 0)
        {
            front.push(name.to_ascii_uppercase());
        }
    }
    front.sort_unstable();
    front
}

/// Merge map INI onto base rules without pulling bulky script sections in.
fn apply_map_rules_overlay(base: Sections, map: &Sections) -> Sections {
    let mut out = base;
    let mut base_index: HashMap<String, String> = HashMap::new();
    for key in out.keys() {
        base_index.insert(key.to_ascii_lowercase(), key.clone());
    }

    let particle_systems = base_index
        .get("particlesystems")
        .and_then(|id| out.get(id))
        .map(|entries| type_names_from_entries(entries))
        .unwrap_or_default();
    let mut new_type_ids: HashSet<String> = HashSet::new();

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
            let track = lower != "countries";
            let before = if track {
                Some(type_names_from_entries(target))
            } else {
                None
            };
            merge_type_list_entries(target, map_entries);
            if let Some(before) = before {
                for name in type_names_from_entries(target) {
                    if !before.contains(&name) {
                        new_type_ids.insert(name);
                    }
                }
            }
        } else {
            // A reloaded system reads its two identifiers from this layer.
            // Numeric parameters still default to the previous values.
            if particle_systems.contains(&lower) {
                target.retain(|(key, _)| {
                    !key.eq_ignore_ascii_case("HoldsWhat")
                        && !key.eq_ignore_ascii_case("BehavesLike")
                });
            }
            merge_section_entries(target, map_entries);
        }
    }

    for (map_key, map_entries) in map {
        let lower = map_key.to_ascii_lowercase();
        if base_index.contains_key(&lower) {
            continue;
        }
        if lower != "specialflags" && !new_type_ids.contains(&lower) {
            continue;
        }
        out.insert(map_key.clone(), map_entries.clone());
        base_index.insert(lower, map_key.clone());
    }

    // Complete game INIs default missing TechLevel to -1. Apply this after
    // map overrides so scenery stays placeable on the map but off the sidebar.
    for list in [
        "buildingtypes",
        "vehicletypes",
        "infantrytypes",
        "aircrafttypes",
    ] {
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
                if !fields.iter().any(|(k, _)| k.eq_ignore_ascii_case("TechLevel")) {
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
                let gate = crate::art::flag_yes(entries.iter().rev()
                    .find(|(k, _)| k.eq_ignore_ascii_case("Gate")).map(|(_, v)| v.as_str()));
                if let Some(frames) = construction_frames(&art_name, gate) {
                    entries.push(("BuildupFrames".into(), frames.to_string()));
                }
            }
            if !entries.iter().any(|(key, _)| key.eq_ignore_ascii_case("Height")) {
                let raw = art_fields.iter().find(|(k, _)| k.eq_ignore_ascii_case("Height"))
                    .map(|(_, value)| value.as_str());
                entries.push(("Height".into(), crate::art::parse_building_height(raw).to_string()));
            }
            for name in ["IsAnimDelayedFire", "DelayedFireDelay", "FireUp", "ToOverlay", "DamageLevels"] {
                if entries.iter().any(|(key, _)| key.eq_ignore_ascii_case(name)) {
                    continue;
                }
                if let Some((_, value)) = art_fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
                    entries.push((name.to_string(), value.clone()));
                }
            }
            let seats = entries.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case("MaxNumberOccupants"))
                .and_then(|(_, v)| v.trim().parse::<u8>().ok()).unwrap_or(0);
            for slot in 0..seats {
                let key = format!("MuzzleFlash{slot}");
                if entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) { continue; }
                if let Some((_, v)) = art_fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(&key)) {
                    entries.push((key, v.clone()));
                }
            }
            let docks = entries.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case("NumberOfDocks"))
                .and_then(|(_, v)| v.trim().parse::<u8>().ok()).unwrap_or(0);
            for slot in 0..docks {
                let key = format!("DockingOffset{slot}");
                if entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(&key)) { continue; }
                if let Some((_, v)) = art_fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(&key)) {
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
fn merge_weapon_mounts(rules: &mut Sections, art: &Sections) -> BTreeMap<String, InfantryDeployTiming> {
    let mut timings = BTreeMap::new();
    let art = index_art_sections(art);
    let types: Vec<_> = ["VehicleTypes", "AircraftTypes", "InfantryTypes", "BuildingTypes"]
        .iter()
        .filter_map(|&name| Some((rules.get(find_section_key(rules, name)?)?, name == "InfantryTypes")))
        .flat_map(|(rows, infantry)| rows.iter().map(move |(_, id)| (id.trim().to_owned(), infantry)))
        .collect();
    for (id, infantry) in types {
        let Some(key) = find_section_key(rules, &id).map(str::to_owned) else { continue };
        let Some(entries) = rules.get_mut(&key) else { continue };
        let image = entries.iter().rev().find(|(k,_)| k.eq_ignore_ascii_case("Image"))
            .map_or(id.as_str(), |(_,v)| v.trim());
        let Some(fields) = art.get(&image.to_ascii_lowercase())
            .or_else(|| art.get(&id.to_ascii_lowercase())) else { continue };
        if infantry {
            // Follow the body image redirect. FireUp on the Sequence is a
            // sprite strip, whereas FireUp on the image is a scalar delay.
            let body = fields.iter().find(|(k, _)| k.eq_ignore_ascii_case("Image"))
                .map(|(_, value)| value.trim().to_ascii_lowercase())
                .filter(|name| !matches!(name.as_str(), "" | "null" | "none"))
                .and_then(|name| art.get(name.trim_end_matches(".shp").trim_end_matches(".vxl")))
                .unwrap_or(fields);
            if !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case("Crawls"))
                && let Some((_, value)) = body.iter().find(|(k, _)| k.eq_ignore_ascii_case("Crawls"))
            {
                entries.push(("Crawls".into(), value.clone()));
            }
            for action in ["FireUp", "FireProne", "SecondaryFire", "SecondaryProne"] {
                if !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(action))
                    && let Some((_, value)) = body.iter().find(|(k, _)| k.eq_ignore_ascii_case(action))
                    && value.trim().parse::<i16>().is_ok()
                {
                    entries.push((action.into(), value.clone()));
                }
            }
            if let Some((_, name)) = body.iter().find(|(k, _)| k.eq_ignore_ascii_case("Sequence"))
                && let Some(sequence) = art.get(&name.trim().to_ascii_lowercase())
            {
                let frames = |action: &str| {
                    let (_, strip) = sequence.iter().find(|(k, _)| k.eq_ignore_ascii_case(action))?;
                    strip.split(',').nth(1)?.trim().parse::<u16>().ok()
                };
                let timing = InfantryDeployTiming {
                    deploy: frames("Deploy").unwrap_or_default(),
                    undeploy: frames("Undeploy").unwrap_or_default(),
                    fire: frames("DeployedFire").filter(|&n| n > 0)
                        .or_else(|| frames("DeployFire")).unwrap_or_default(),
                };
                if timing != InfantryDeployTiming::default() {
                    timings.insert(id, timing);
                }
                for (action, key) in [
                    ("FireFly", "FireFlyFrames"), ("Hover", "HoverFrames"),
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
        // Passenger gun ports are numbered, and may be sparse. Preserve
        // explicit map overrides exactly as for the hull's own weapons.
        for (name, value) in fields {
            if name.get(..12).is_some_and(|prefix| prefix.eq_ignore_ascii_case("AlternateFLH"))
                && name[12..].parse::<u8>().is_ok()
                && !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
            {
                entries.push((name.to_owned(), value.clone()));
            }
        }
        for name in ["PrimaryFireFLH","SecondaryFireFLH","Weapon1FLH","Weapon2FLH","TurretOffset","SecondSpawnOffset"] {
            if !entries.iter().any(|(k,_)| k.eq_ignore_ascii_case(name))
                && let Some((_,value)) = fields.iter().find(|(k,_)| k.eq_ignore_ascii_case(name)) {
                entries.push((name.to_owned(),value.clone()));
            }
        }
    }
    timings
}

/// Bind the visible cel count and period before the simulation creates any
/// units, including units built later. The player data on disk is unchanged.
fn merge_deployment_timing(rules: &mut Sections, mut timing: impl FnMut(&str) -> Option<(u16, u16)>) {
    for entries in rules.values_mut() {
        let field = |name: &str| entries.iter().rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim());
        let Some(name) = field("DeployingAnim") else { continue };
        if !field("DeployToLand").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true")) {
            continue;
        }
        let Some((frames, ticks)) = timing(name) else { continue };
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

/// Map the merged species list to its image groups once. First group wins
/// when multiple species use the same artwork.
fn resolve_ore_unit_prices(rules: Option<&Sections>) -> [Option<u32>; 256] {
    let mut prices = [None; 256];
    let mut ordinary = ORE_STAGE_CREDITS;
    for (i, default) in ["Riparius", "Cruentus", "Vinifera", "Aboreus"].iter().enumerate() {
        let section = section_field(rules, "Tiberiums", &i.to_string()).unwrap_or(default).trim();
        let image = section_field(rules, section, "Image")
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(i as i32 + 1);
        let Some((base, count)) = rera21_match::battle::mineral_image_range(image) else { continue };
        let fallback = if i == 1 { GEM_STAGE_CREDITS } else { ordinary };
        let price = parse_ore_gem_value(section_field(rules, section, "Value").unwrap_or(""), fallback);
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

/// Bounded, deduped, y-then-x ore cells as `[rx, ry, raw data, unit price]`.
///
/// Includes `data == 0` cells (raw frame is the live stock; zero is still a cell).
fn collect_ore_list(
    map: &Map, width: i32, height: i32, rules: Option<&Sections>,
) -> MapMinerals {
    let prices = resolve_ore_unit_prices(rules);
    let mut gems = Vec::new();
    let mut variants = Vec::new();
    // Dedup by cell (first overlay wins); order later by y then x.
    let mut by_cell: HashMap<(i32, i32), [i32; 4]> = HashMap::new();

    for Overlay { rx, ry, id, data } in &map.overlays {
        if *rx < 0 || *ry < 0 || *rx >= width || *ry >= height {
            continue;
        }
        let Some(unit_price) = prices[usize::from(*id)] else {
            continue;
        };
        by_cell.entry((*rx, *ry)).or_insert_with(|| {
            variants.push((*rx, *ry, *id));
            if rera21_match::battle::mineral_base_for_id(*id) == Some(27) {
                gems.push([*rx, *ry]);
            }
            [*rx, *ry, i32::from(*data), unit_price as i32]
        });
    }

    let mut ore: Vec<[i32; 4]> = by_cell.into_values().collect();
    ore.sort_unstable_by_key(|cell| (cell[1], cell[0]));
    (ore, gems, variants)
}

fn cell_key(x: i32, y: i32) -> u64 {
    (u64::from(x as u32) << 32) | u64::from(y as u32)
}

fn cell_land_blocked(land: &Terrain, x: i32, y: i32) -> bool {
    land.surface(x, y) == SURFACE_BLOCKED
}

fn cell_water(land: &Terrain, x: i32, y: i32) -> bool {
    land.surface(x, y) == SURFACE_WATER
}

fn cell_void(land: &Terrain, x: i32, y: i32) -> bool {
    land.surface(x, y) == SURFACE_VOID
}

fn cell_placement_blocked(land: &Terrain, x: i32, y: i32) -> bool {
    match land.surface(x, y) {
        SURFACE_LAND => false,
        SURFACE_VOID | SURFACE_WATER | SURFACE_BLOCKED => true,
        _ => true,
    }
}

fn encode_bits(
    width: i32,
    height: i32,
    mut is_set: impl FnMut(i32, i32) -> bool,
) -> (String, bool) {
    let cells = (width as usize).saturating_mul(height as usize);
    let mut raw = vec![0u8; cells.div_ceil(8)];
    let mut any = false;
    for i in 0..cells {
        let x = (i % width as usize) as i32;
        let y = (i / width as usize) as i32;
        if is_set(x, y) {
            raw[i >> 3] |= 1 << (i & 7);
            any = true;
        }
    }
    (base64::engine::general_purpose::STANDARD.encode(raw), any)
}

fn encode_surface_masks(
    width: i32,
    height: i32,
    land: &Terrain,
) -> (String, String, String, bool, bool) {
    let (blocked, _) = encode_bits(width, height, |x, y| cell_land_blocked(land, x, y));
    let (water, has_water) = encode_bits(width, height, |x, y| cell_water(land, x, y));
    let (void_bits, has_void) = encode_bits(width, height, |x, y| cell_void(land, x, y));
    (blocked, water, void_bits, has_water, has_void)
}

fn waypoint_at(map: &Map, id: u32) -> Option<(i32, i32)> {
    map.waypoints.get(&id).copied()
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

fn chebyshev_to_footprint(x: i32, y: i32, bx: i32, by: i32, fw: i32, fh: i32) -> i32 {
    let dx = if x < bx {
        bx - x
    } else if x >= bx + fw {
        x - (bx + fw - 1)
    } else {
        0
    };
    let dy = if y < by {
        by - y
    } else if y >= by + fh {
        y - (by + fh - 1)
    } else {
        0
    };
    dx.max(dy)
}

/// Integer center of the reserved deploy pad (used for octant bucketing).
fn formation_pad_center(bx: i32, by: i32, fw: i32, fh: i32) -> (i32, i32) {
    (bx.saturating_add(fw / 2), by.saturating_add(fh / 2))
}

/// Local scan window: pad expanded by [`FORMATION_MAX`] and clipped to the board.
fn formation_search_bounds(
    bx: i32,
    by: i32,
    fw: i32,
    fh: i32,
    width: i32,
    height: i32,
) -> (i32, i32, i32, i32) {
    let x0 = bx.saturating_sub(FORMATION_MAX).max(0);
    let y0 = by.saturating_sub(FORMATION_MAX).max(0);
    let x1 = bx
        .saturating_add(fw.saturating_sub(1))
        .saturating_add(FORMATION_MAX)
        .min(width.saturating_sub(1).max(0));
    let y1 = by
        .saturating_add(fh.saturating_sub(1))
        .saturating_add(FORMATION_MAX)
        .min(height.saturating_sub(1).max(0));
    (x0, y0, x1, y1)
}

/// Eight compass wedges from pad center. Equal-length integer approximations
/// of unit vectors keep 45° cones balanced under i64 max-dot (E SE S SW W NW N NE).
fn formation_dir8(dx: i32, dy: i32) -> usize {
    // Length ≈ 1000: cardinals (1000,0); diagonals ≈ 1000/√2 → 707.
    const DIR8: [(i32, i32); 8] = [
        (1000, 0),
        (707, 707),
        (0, 1000),
        (-707, 707),
        (-1000, 0),
        (-707, -707),
        (0, -1000),
        (707, -707),
    ];
    let mut best_i = 0usize;
    let mut best = i64::MIN;
    for (i, &(ux, uy)) in DIR8.iter().enumerate() {
        let dot = i64::from(dx) * i64::from(ux) + i64::from(dy) * i64::from(uy);
        if dot > best {
            best = dot;
            best_i = i;
        }
    }
    best_i
}

/// Disperse `need` slots around the pad: ring [`FORMATION_MIN`]..=[`FORMATION_MAX`],
/// eight-direction round-robin, deterministic within each wedge.
///
/// `size` / `pad` / `footprint` are tuples so the call stays under clippy's
/// argument limit while keeping the uniform eight-wedge formation.
fn select_formation_slots(
    size: (i32, i32),
    pad: (i32, i32),
    occupied: &HashSet<u64>,
    need: usize,
    footprint: (i32, i32),
    mut is_blocked: impl FnMut(i32, i32) -> bool,
) -> Vec<(i32, i32)> {
    let (width, height) = size;
    let (bx, by) = pad;
    let (fw, fh) = footprint;
    if need == 0 || width < 1 || height < 1 || fw < 1 || fh < 1 {
        return Vec::new();
    }

    let (cx, cy) = formation_pad_center(bx, by, fw, fh);
    let (x0, y0, x1, y1) = formation_search_bounds(bx, by, fw, fh, width, height);
    if x1 < x0 || y1 < y0 {
        return Vec::new();
    }

    let mut buckets: [Vec<(i32, i32, i32)>; 8] = [
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    ];
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dist = chebyshev_to_footprint(x, y, bx, by, fw, fh);
            if !(FORMATION_MIN..=FORMATION_MAX).contains(&dist) {
                continue;
            }
            if occupied.contains(&cell_key(x, y)) {
                continue;
            }
            if is_blocked(x, y) {
                continue;
            }
            let dir = formation_dir8(x.saturating_sub(cx), y.saturating_sub(cy));
            buckets[dir].push((x, y, dist));
        }
    }
    for bucket in &mut buckets {
        bucket.sort_by(|a, b| a.2.cmp(&b.2).then(a.1.cmp(&b.1)).then(a.0.cmp(&b.0)));
    }

    let mut heads = [0usize; 8];
    let mut out = Vec::with_capacity(need);
    let mut dir = 0usize;
    while out.len() < need {
        let mut progressed = false;
        for _ in 0..8 {
            if heads[dir] < buckets[dir].len() {
                let (x, y, _) = buckets[dir][heads[dir]];
                heads[dir] += 1;
                out.push((x, y));
                progressed = true;
                dir = (dir + 1) % 8;
                if out.len() >= need {
                    break;
                }
            } else {
                dir = (dir + 1) % 8;
            }
        }
        if !progressed {
            break;
        }
    }
    out
}

/// Register one faction MCV on the authored start cell (MCV position, not yard TL).
fn register_skirmish_mcv(
    units: &mut Vec<UnitDto>,
    types: &mut BTreeMap<String, String>,
    next_id: &mut u32,
    side: u8,
    fac: u8,
    mcv_cell: (i32, i32),
) {
    let kit = faction_kit(fac);
    let base_id = *next_id;
    *next_id = next_id.saturating_add(1);
    units.push(unit_dto(base_id, side, KIND_TANK, mcv_cell.0, mcv_cell.1));
    types.insert(base_id.to_string(), kit.mcv.to_string());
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
    seat_row: usize,
    side: u8,
    origin: (i32, i32),
    fac: u8,
    rules: Option<&Sections>,
) -> Result<(), String> {
    let (ox, oy) = origin;
    // Spawn is the MCV cell; illegal single cell fails — never search/teleport.
    if !skirmish_origin_legal(width, height, origin, |x, y| {
        cell_placement_blocked(land, x, y)
    }) {
        return Err(format!(
            "skirmish seat {seat_row}: start cell {ox},{oy} is not a legal MCV spawn"
        ));
    }
    occupied.insert(cell_key(ox, oy));
    register_skirmish_mcv(units, types, next_id, side, fac, origin);

    // Reserve deploy pad when free so budget escorts and AI deploy stay clear.
    let kit = faction_kit(fac);
    let (fw, fh) = deploy_pad_size(&deploys_into_of(rules, kit.mcv));
    let pad = mcv_pad_top_left(ox, oy);
    let pad_ok = mcv_pad_clear((width, height), pad, (fw, fh), origin, occupied, |x, y| {
        cell_placement_blocked(land, x, y)
    });
    if pad_ok {
        reserve_base_footprint(occupied, pad.0, pad.1, width, height, fw, fh);
    }
    Ok(())
}

fn register_escort(
    units: &mut Vec<UnitDto>,
    types: &mut BTreeMap<String, String>,
    next_id: &mut u32,
    side: u8,
    escort: &opening::PlacedEscort,
) {
    let id = *next_id;
    *next_id = next_id.saturating_add(1);
    // The match scales baseline HP to each type's Strength once at start.
    units.push(unit_dto(id, side, escort.unit.kind, escort.x, escort.y));
    types.insert(id.to_string(), escort.unit.type_id.clone());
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
    let seats = active_skirmish_seats(setup)?;
    let origins = assign_start_origins(&land.map, &seats)?;
    let mut ground = origins.iter().copied().collect();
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
            placements: Some(&mut order),
            owners: Some(&mut req.owners),
            object_tags: None,
        },
    );
    req.map_health.extend(site_health);
    order.finish(req);

    let rules = req.rules.as_ref();
    let mut next_id = req.units.last().map_or(1, |u| u.id.saturating_add(1));
    for (i, (row, seat)) in seats.iter().enumerate() {
        let country = concrete_country(seat.country);
        let fac = faction_for_country(country);
        let side = Setup::side_for_row(*row);
        // Every enabled seat opens as a deployable faction MCV (never a pre-built yard).
        place_skirmish_mcv(
            land,
            width,
            height,
            &mut occupied,
            &mut req.units,
            &mut req.types,
            &mut next_id,
            *row,
            side,
            origins[i],
            fac,
            rules,
        )?;
    }

    let empty_rules = Sections::new();
    let map_last = i32::try_from(land.map.width.saturating_add(land.map.height))
        .unwrap_or(i32::MAX)
        .saturating_sub(1)
        .max(1);
    let land_ref = &*land;
    let (plan, escorts) = opening::plan_seat_placements(
        rules.unwrap_or(&empty_rules),
        setup,
        profile,
        map_id,
        &seats,
        &origins,
        map_last,
        seed,
        |x, y| {
            if x < 0 || y < 0 || x >= width || y >= height {
                return false;
            }
            if !land_ref.in_playable(x, y) || cell_placement_blocked(land_ref, x, y) {
                return false;
            }
            occupied.insert(cell_key(x, y))
        },
    )?;
    for (&(row, _), seat_escorts) in seats.iter().zip(escorts.iter()) {
        let side = Setup::side_for_row(row);
        for escort in seat_escorts {
            register_escort(&mut req.units, &mut req.types, &mut next_id, side, escort);
        }
    }
    Ok((facings, plan))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rera21_assets::map::MapTile;

    #[test]
    fn skirmish_switches_replace_overlays_without_duplicate_settings() {
        let mut sections = Sections::new();
        let id = "multiplayerdialogsettings";
        sections.insert(id.into(), vec![
            ("sUpeRWeapons".into(), "yes".into()), ("SuperWeapons".into(), "no".into()),
            ("CRATES".into(), "yes".into()), ("Money".into(), "5000".into()),
        ]);
        let mut setup = Setup::default();
        for on in [false, true] {
            setup.flags[2] = !on;
            setup.flags[3] = on;
            apply_skirmish_switches(&mut sections, &setup);
            assert_eq!(sections.len(), 1);
            let rows = &sections[id];
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].1, "5000");
            for (key, yes) in [("Crates", !on), ("SuperWeapons", on)] {
                assert_eq!(rows.iter().find(|(k, _)| k == key).unwrap().1, if yes { "yes" } else { "no" });
            }
        }
    }

    fn empty_map() -> Map {
        Map {
            width: 8,
            height: 8,
            theater: "TEMPERATE".into(),
            local: [0, 0, 8, 8],
            tiles: Vec::new(),
            waypoints: BTreeMap::new(),
            overlays: Vec::new(),
        }
    }

    #[test]
    fn grid_size_covers_tiles_and_waypoints() {
        let mut map = empty_map();
        map.tiles.push(MapTile {
            rx: 3,
            ry: 5,
            dx: 0,
            dy: 0,
            index: 0,
            sub: 0,
            z: 0,
        });
        map.waypoints.insert(0, (7, 1));
        assert_eq!(grid_size(&map, &[]), (8, 6));
        assert_eq!(grid_size(&map, &[(9, 10)]), (10, 11));
    }

    #[test]
    fn collect_ground_levels_row_major_tile_z_skips_oob() {
        let mut map = empty_map();
        // In-bounds heights at (0,0) and (1,2); projection pixels must not become z.
        map.tiles.push(MapTile {
            rx: 0,
            ry: 0,
            dx: 99,
            dy: 88,
            index: 0,
            sub: 0,
            z: 2,
        });
        map.tiles.push(MapTile {
            rx: 1,
            ry: 2,
            dx: 77,
            dy: 66,
            index: 0,
            sub: 0,
            z: 4,
        });
        // Out of bounds for an 8×8 grid.
        map.tiles.push(MapTile {
            rx: 8,
            ry: 0,
            dx: 0,
            dy: 0,
            index: 0,
            sub: 0,
            z: 9,
        });
        map.tiles.push(MapTile {
            rx: -1,
            ry: 1,
            dx: 0,
            dy: 0,
            index: 0,
            sub: 0,
            z: 7,
        });
        map.tiles.push(MapTile {
            rx: 0,
            ry: 8,
            dx: 0,
            dy: 0,
            index: 0,
            sub: 0,
            z: 5,
        });

        let levels = collect_ground_levels(&map, 8, 8);
        assert_eq!(levels.len(), 64);
        assert_eq!(levels[0], 2);
        assert_eq!(levels[2 * 8 + 1], 4);
        assert_eq!(levels.iter().filter(|&&z| z != 0).count(), 2);
        assert!(!levels.contains(&99));
        assert!(!levels.contains(&88));
        assert!(!levels.contains(&9));
        assert!(!levels.contains(&7));
        assert!(!levels.contains(&5));
    }

    #[test]
    fn collect_ground_levels_bridge_keeps_single_taller_layer() {
        let mut map = empty_map();
        // Same cell, two packs: only one layer is retained (taller z).
        map.tiles.push(MapTile {
            rx: 3,
            ry: 4,
            dx: 0,
            dy: 0,
            index: 0,
            sub: 0,
            z: 1,
        });
        map.tiles.push(MapTile {
            rx: 3,
            ry: 4,
            dx: 0,
            dy: 0,
            index: 0,
            sub: 0,
            z: 3,
        });
        map.tiles.push(MapTile {
            rx: 3,
            ry: 4,
            dx: 0,
            dy: 0,
            index: 0,
            sub: 0,
            z: 2,
        });
        let levels = collect_ground_levels(&map, 8, 8);
        assert_eq!(levels.len(), 64);
        assert_eq!(levels[4 * 8 + 3], 3);
    }

    #[test]
    fn collect_ground_levels_empty_or_nonpositive_grid() {
        let map = empty_map();
        assert!(collect_ground_levels(&map, 4, 3).iter().all(|&z| z == 0));
        assert_eq!(collect_ground_levels(&map, 4, 3).len(), 12);
        assert!(collect_ground_levels(&map, 0, 5).is_empty());
        assert!(collect_ground_levels(&map, 5, 0).is_empty());
        assert!(collect_ground_levels(&map, -1, 2).is_empty());
    }

    #[test]
    fn encode_bits_sets_first_and_last_cells() {
        let (bits, any) = encode_bits(4, 2, |x, y| (x == 0 && y == 0) || (x == 3 && y == 1));
        assert!(any);
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&bits)
            .expect("base64");
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0] & 1, 1);
        assert_eq!(raw[0] & (1 << 7), 1 << 7);
    }

    #[test]
    fn ore_overlay_ids_and_prices() {
        // Four distinct prices so band membership is asserted via the production path.
        let mut rules = Sections::new();
        for (section, price) in [("Riparius", 11), ("Cruentus", 22), ("Vinifera", 33), ("Aboreus", 44)] {
            rules.insert(section.into(), vec![("Value".into(), price.to_string())]);
        }
        let bands = resolve_ore_unit_prices(Some(&rules));
        assert_eq!(bands[27], Some(22));
        assert_eq!(bands[38], Some(22));
        assert_eq!(bands[39], None);
        assert_eq!(bands[102], Some(11));
        assert_eq!(bands[121], Some(11));
        assert_eq!(bands[122], None);
        assert_eq!(bands[126], None);
        assert_eq!(bands[127], Some(33));
        assert_eq!(bands[128], Some(33));
        assert_eq!(bands[146], Some(33));
        assert_eq!(bands[147], Some(44));
        assert_eq!(bands[166], Some(44));
        assert_eq!(bands[167], None);
        assert_eq!(bands[150], Some(44));
        assert_eq!(bands[10], None);
        assert_eq!(bands[101], None);
        assert_eq!(bands[26], None);
        assert_eq!(parse_ore_gem_value("25", 1), 25);
        assert_eq!(parse_ore_gem_value("0", 25), 25);
        assert_eq!(parse_ore_gem_value("abc", 25), 25);
        assert_eq!(parse_ore_gem_value("65536", 25), 65_536);
        assert_eq!(parse_ore_gem_value("2147483648", 25), 25);
        let prices = resolve_ore_unit_prices(None);
        assert_eq!(prices[102], Some(ORE_STAGE_CREDITS));
        assert_eq!(prices[27], Some(GEM_STAGE_CREDITS));
        assert_eq!(prices[147], Some(ORE_STAGE_CREDITS));
        assert_eq!(prices[127], Some(ORE_STAGE_CREDITS));
        assert_eq!(prices[128], Some(ORE_STAGE_CREDITS));
        assert_eq!(prices[30], Some(GEM_STAGE_CREDITS));
    }

    #[test]
    fn mineral_group_follows_the_ordered_rule_list_and_image() {
        let mut rules = Sections::new();
        rules.insert("Tiberiums".into(), vec![("0".into(), "Rich".into())]);
        rules.insert("Rich".into(), vec![("Image".into(), "3".into()), ("Value".into(), "67".into())]);
        rules.insert("Vinifera".into(), vec![("Value".into(), "20".into())]);
        let prices = resolve_ore_unit_prices(Some(&rules));
        assert_eq!(prices[102], None);
        assert_eq!(prices[127], Some(67));
        assert_eq!(prices[146], Some(67));
    }

    #[test]
    fn collect_ore_keeps_raw_data_and_unit_price() {
        let mut map = empty_map();
        map.overlays.push(Overlay {
            rx: 1,
            ry: 2,
            id: 30, // Cruentus
            data: 3,
        });
        map.overlays.push(Overlay {
            rx: 2,
            ry: 2,
            id: 110, // Riparius
            data: 1,
        });
        let mut rules = Sections::new();
        rules.insert("Riparius".into(), vec![("Value".into(), "10".into())]);
        rules.insert("Cruentus".into(), vec![("Value".into(), "20".into())]);
        let (ore, gems, _) = collect_ore_list(&map, 8, 8, Some(&rules));
        assert_eq!(gems, vec![[1, 2]]);
        assert_eq!(ore, vec![[1, 2, 3, 20], [2, 2, 1, 10]]);
    }

    #[test]
    fn collect_ore_includes_data_zero_skips_oob_dedups_and_orders() {
        let mut map = empty_map();
        // data=0 must remain (raw frame, not data+1 stock).
        map.overlays.push(Overlay {
            rx: 3,
            ry: 1,
            id: 102,
            data: 0,
        });
        // Out of bounds for 8×8.
        map.overlays.push(Overlay {
            rx: 8,
            ry: 0,
            id: 110,
            data: 5,
        });
        map.overlays.push(Overlay {
            rx: -1,
            ry: 1,
            id: 110,
            data: 5,
        });
        // Same cell: first overlay wins (Riparius price 10, data 2).
        map.overlays.push(Overlay {
            rx: 4,
            ry: 1,
            id: 110,
            data: 2,
        });
        map.overlays.push(Overlay {
            rx: 4,
            ry: 1,
            id: 30,
            data: 9,
        });
        // Later y sorts after; same y orders by x.
        map.overlays.push(Overlay {
            rx: 1,
            ry: 2,
            id: 128, // Vinifera
            data: 4,
        });
        map.overlays.push(Overlay {
            rx: 0,
            ry: 2,
            id: 150, // Aboreus
            data: 6,
        });
        let mut rules = Sections::new();
        rules.insert("Riparius".into(), vec![("Value".into(), "10".into())]);
        rules.insert("Cruentus".into(), vec![("Value".into(), "20".into())]);
        // Explicit Vinifera/Aboreus Values must win over the Riparius fallback.
        rules.insert("Vinifera".into(), vec![("Value".into(), "7".into())]);
        rules.insert("Aboreus".into(), vec![("Value".into(), "11".into())]);
        let (ore, gems, _) = collect_ore_list(&map, 8, 8, Some(&rules));
        assert!(gems.is_empty(), "a duplicate overlay cannot change the mineral");
        assert_eq!(
            ore,
            vec![[3, 1, 0, 10], [4, 1, 2, 10], [0, 2, 6, 11], [1, 2, 4, 7],]
        );
    }

    #[test]
    fn collect_ore_vinifera_aboreus_fallback_to_riparius_price() {
        let mut map = empty_map();
        map.overlays.push(Overlay {
            rx: 1,
            ry: 1,
            id: 130,
            data: 2,
        });
        map.overlays.push(Overlay {
            rx: 2,
            ry: 1,
            id: 160,
            data: 3,
        });
        let mut rules = Sections::new();
        rules.insert("Riparius".into(), vec![("Value".into(), "15".into())]);
        // No Vinifera/Aboreus Value → temporary ordinary-ore price.
        let (ore, gems, _) = collect_ore_list(&map, 8, 8, Some(&rules));
        assert!(gems.is_empty());
        assert_eq!(ore, vec![[1, 1, 2, 15], [2, 1, 3, 15]]);
    }

    #[test]
    fn map_system_sections_rebind_identifiers_but_keep_numeric_defaults() {
        let base = ini_to_sections(&Ini::parse(
            b"[ParticleSystems]\n0=Vent\n[Vent]\nHoldsWhat=Puff\nBehavesLike=Smoke\nSpawnFrames=10\n",
        ).unwrap());
        let map = ini_to_sections(&Ini::parse(b"[vent]\nParticleCap=7\n").unwrap());
        let rules = apply_map_rules_overlay(base, &map);
        assert_eq!(section_field(Some(&rules), "Vent", "SpawnFrames"), Some("10"));
        assert_eq!(section_field(Some(&rules), "Vent", "ParticleCap"), Some("7"));
        assert_eq!(section_field(Some(&rules), "Vent", "BehavesLike"), None);
        assert_eq!(section_field(Some(&rules), "Vent", "HoldsWhat"), None);
    }

    #[test]
    fn blank_fire_override_preserves_the_loaded_list_only() {
        let mut entries = vec![
            ("DamageFireTypes".into(), "A,B".into()),
            ("Other".into(), "C".into()),
        ];
        merge_section_entries(&mut entries, &[
            ("damagefiretypes".into(), " ".into()),
            ("Other".into(), "".into()),
        ]);
        assert_eq!(entries[0].1, "A,B");
        assert!(entries[1].1.is_empty());
        merge_section_entries(&mut entries, &[("DamageFireTypes".into(), "D".into())]);
        assert_eq!(entries[0].1, "D");
    }

    #[test]
    fn production_requires_a_declared_tech_level_after_map_overrides() {
        let mut base = Sections::new();
        base.insert(
            "BuildingTypes".into(),
            vec![
                ("0".into(), "Gate".into()),
                ("1".into(), "Tower".into()),
                ("2".into(), "Unlisted".into()),
            ],
        );
        base.insert("GATE".into(), vec![("Strength".into(), "100".into())]);
        base.insert("Tower".into(), vec![("techlevel".into(), "0".into())]);
        let mut overlay = Sections::new();
        let plain = apply_map_rules_overlay(base.clone(), &overlay);
        assert_eq!(plain["GATE"][1], ("TechLevel".into(), "-1".into()));
        assert_eq!(plain["Unlisted"][0], ("TechLevel".into(), "-1".into()));
        assert_eq!(plain["Tower"], base["Tower"]);
        overlay.insert("Gate".into(), vec![("TechLevel".into(), "3".into())]);
        let merged = apply_map_rules_overlay(base, &overlay);
        assert_eq!(merged["GATE"][1], ("TechLevel".into(), "3".into()));
    }

    #[test]
    fn map_can_select_a_color_without_replacing_the_profile_ramp() {
        let mut base = Sections::new();
        base.insert("Colors".into(), vec![("Green".into(), "104,241,195".into())]);
        base.insert("House".into(), vec![("Color".into(), "Gold".into())]);
        let mut map = Sections::new();
        map.insert("COLORS".into(), vec![("Green".into(), "0,0,0".into())]);
        map.insert("House".into(), vec![("Color".into(), "Green".into())]);
        let out = apply_map_rules_overlay(base, &map);
        assert_eq!(out["Colors"][0].1, "104,241,195");
        assert_eq!(out["House"][0].1, "Green");
    }

    #[test]
    fn engineer_capture_does_not_override_the_maps_airport_sight() {
        let mut base = Sections::new();
        base.insert("BuildingTypes".into(), vec![("0".into(), "AIRPORT".into())]);
        base.insert("AIRPORT".into(), vec![
            ("NeedsEngineer".into(), "yes".into()),
            ("Strength".into(), "800".into()),
            ("Sight".into(), "6".into()),
        ]);
        let baseline = rera21_match::rules::Rules::new(&base);
        assert_eq!(baseline.get("AIRPORT").unwrap().sight, 6);
        for sight in [0u16, 2, 13] {
            let mut map = Sections::new();
            map.insert("airport".into(), vec![("sight".into(), sight.to_string())]);
            let merged = apply_map_rules_overlay(base.clone(), &map);
            let rules = rera21_match::rules::Rules::new(&merged);
            let airport = rules.get("AIRPORT").unwrap();
            assert!(airport.needs_engineer);
            assert_eq!(airport.sight, sight);
        }
    }

    #[test]
    fn selection_order_uses_the_current_slot_but_preceding_weapon_pass() {
        let sections = |b: &[u8]| ini_to_sections(&Ini::parse(b).unwrap());
        let base = sections(b"[Tank]\nPrimary=Gun\n[Scout]\nPrimary=Gun\n[Drone]\nPrimary=Gun\n\
            [Engineer]\nPrimary=Repair\n[Plane]\nPrimary=Repair\n[Transport]\nTurretCount=2\n\
            WeaponCount=2\nWeapon1=Gun\n[Gun]\nDamage=10\n[Repair]\nDamage=-8\n");
        assert!(selection_front_types(&base, &Sections::new()).is_empty());
        let map = sections(b"[tank]\nSight=10\n[Gun]\nDamage=0\n[Drone]\nClearAllWeapons=yes\n\
            [Engineer]\nSight=5\n[Plane]\nPrimary=Gun\n[Transport]\nSight=6\n\
            [NewTank]\nPrimary=NewGun\n[NewGun]\nDamage=40\n");
        assert_eq!(selection_front_types(&base, &map), ["PLANE", "TANK", "TRANSPORT"]);
    }

    #[test]
    fn map_rules_overlay_merges_existing_and_new_types() {
        let mut base = Sections::new();
        base.insert("BuildingTypes".into(), vec![("0".into(), "GACNST".into())]);
        base.insert("GACNST".into(), vec![("Strength".into(), "1000".into())]);
        let mut map = Sections::new();
        map.insert(
            "BuildingTypes".into(),
            vec![("0".into(), "GACNST".into()), ("1".into(), "NAWEAP".into())],
        );
        map.insert("GACNST".into(), vec![("Strength".into(), "2000".into())]);
        map.insert("NAWEAP".into(), vec![("Foundation".into(), "5x3".into())]);
        // Unlisted bulky section must stay out.
        map.insert("ScriptTypes".into(), vec![("0".into(), "ignored".into())]);

        let out = apply_map_rules_overlay(base, &map);
        assert_eq!(
            out.get("GACNST")
                .and_then(|e| e.first())
                .map(|p| p.1.as_str()),
            Some("2000")
        );
        let list = out.get("BuildingTypes").expect("list");
        assert!(list.iter().any(|(_, v)| v == "NAWEAP"));
        assert!(out.contains_key("NAWEAP"));
        assert!(!out.contains_key("ScriptTypes"));
    }

    #[test]
    fn airport_slots_resolve_image_offsets_and_aircraft_use_the_authored_flight_rules() {
        let mut rules = Sections::new();
        rules.insert("General".into(), vec![
            ("FlightLevel".into(), "1500".into()), ("ReloadRate".into(), "0.3".into()),
        ]);
        rules.insert("BuildingTypes".into(), vec![("0".into(), "AIRPORT".into())]);
        rules.insert("AircraftTypes".into(), vec![("0".into(), "PLANE".into())]);
        rules.insert("PLANE".into(), vec![
            ("ROT".into(), "3".into()), ("Ammo".into(), "1".into()),
            ("AirportBound".into(), "yes".into()),
        ]);
        rules.insert("AIRPORT".into(), vec![
            ("Image".into(), "PAD".into()), ("Foundation".into(), "3x2".into()),
            ("Helipad".into(), "yes".into()), ("NumberOfDocks".into(), "2".into()),
            ("DockingOffset1".into(), "48, 96, 2".into()),
        ]);
        let mut art = Sections::new();
        art.insert("PAD".into(), vec![
            ("DockingOffset0".into(), "0,-128,0".into()),
            ("DockingOffset1".into(), "0,128,0".into()),
        ]);
        let sections = merge_art_foundations(rules, &art, |_, _| None);
        let rules = rera21_match::rules::Rules::new(&sections);
        let slots = &rules.abilities(rules.get("AIRPORT").unwrap().index).unwrap().docking_offsets;
        assert_eq!(slots.len(), 2);
        let first = slots[0].unwrap();
        let second = slots[1].unwrap();
        assert_eq!((first.x, first.y, first.z), (0, -128, 0));
        assert_eq!((second.x, second.y, second.z), (48, 96, 2));
        let plane = rules.get("PLANE").unwrap();
        let profile = rules.abilities(plane.index).unwrap();
        assert_eq!(rules.flight_level_of(plane), 1500);
        assert!(profile.airport_bound);
        assert_eq!((profile.aircraft_turn_step32, profile.aircraft_reload_ticks), (135, 270));
        assert_eq!((profile.initial_ammo, profile.ammo), (1, 1));
    }

    #[test]
    fn deployment_timing_uses_only_the_effective_landing_animation() {
        let mut rules = Sections::new();
        for (id, flag) in [("PLANE", "no"), ("COPTER", "yes")] {
            rules.insert(id.into(), vec![
                ("DeployToLand".into(), flag.into()),
                ("DeployingAnim".into(), "Old".into()),
                ("DeployingAnim".into(), "Current".into()),
            ]);
        }
        merge_deployment_timing(&mut rules, |name| (name == "Current").then_some((11, 9)));
        let merged = Ini::from_sections(&rules);
        assert_eq!(merged.get("COPTER", "DeployFrames"), Some("11"));
        assert_eq!(merged.get("COPTER", "DeployFrameTicks"), Some("9"));
        assert_eq!(merged.get("PLANE", "DeployFrames"), None);
    }

    #[test]
    fn infantry_deploy_timing_follows_body_sequence_and_survives_start_serialization() {
        let mut rules = Sections::new();
        rules.insert("InfantryTypes".into(), vec![("0".into(), "SENTRY".into())]);
        rules.insert("SENTRY".into(), vec![
            ("Primary".into(), "P".into()), ("Secondary".into(), "S".into()),
            ("Deployer".into(), "yes".into()), ("DeployFire".into(), "yes".into()),
            ("Image".into(), "Uniform".into()),
        ]);
        for id in ["P", "S"] {
            rules.insert(id.into(), vec![
                ("Damage".into(), "15".into()), ("Range".into(), "5".into()), ("ROF".into(), "30".into()),
            ]);
        }
        let mut art = Sections::new();
        art.insert("UNIFORM".into(), vec![("Image".into(), "Body.shp".into())]);
        art.insert("BODY".into(), vec![
            ("Sequence".into(), "Actions".into()), ("FireUp".into(), "2".into()),
        ]);
        art.insert("ACTIONS".into(), vec![
            ("Deploy".into(), "300,15,0".into()), ("Undeploy".into(), "276,2,2".into()),
            ("DeployedFire".into(), "315,6,6".into()),
        ]);
        let original = rules["SENTRY"].clone();
        let infantry_deploy_timing = merge_weapon_mounts(&mut rules, &art);
        let mut expected = original;
        expected.push(("FireUp".into(), "2".into()));
        assert_eq!(rules["SENTRY"], expected);
        let req = StartRequest { infantry_deploy_timing, rules: Some(rules), ..StartRequest::default() };
        let req: StartRequest = serde_json::from_slice(&serde_json::to_vec(&req).unwrap()).unwrap();
        let mut data = rera21_match::rules::Rules::new(req.rules.as_ref().unwrap());
        data.bind_infantry_deploy_timing(&req.infantry_deploy_timing);
        let sentry = data.get("SENTRY").unwrap();
        let timing = sentry.infantry_deploy.unwrap();
        assert_eq!((timing.deploy_frames, timing.pack_frames, timing.fire_frames), (15, 2, 6));
        assert_eq!(sentry.secondary.as_ref().unwrap().ballistics.infantry_discharge[0], 2);
    }

    #[test]
    fn ground_fire_resolves_the_action_before_reading_its_release_stage() {
        let mut rules = Sections::new();
        rules.insert("InfantryTypes".into(), vec![("0".into(), "GUARD".into())]);
        rules.insert("GUARD".into(), vec![
            ("Primary".into(), "P".into()), ("Secondary".into(), "S".into()),
            ("EliteSecondary".into(), "E".into()), ("Image".into(), "BODY".into()),
        ]);
        for id in ["P", "S", "E"] {
            rules.insert(id.into(), vec![("Damage".into(), "20".into()), ("ROF".into(), "30".into())]);
        }
        let mut art = Sections::new();
        art.insert("BODY".into(), vec![
            ("Sequence".into(), "Actions".into()), ("FireUp".into(), "6".into()),
            ("FireProne".into(), "3".into()), ("SecondaryFire".into(), "7".into()),
            ("Crawls".into(), "no".into()),
        ]);
        art.insert("Actions".into(), vec![
            ("FireUp".into(), "116,10,10".into()), ("SecondaryFire".into(), "196,10,10".into()),
            ("SecondaryProne".into(), "276,5,5".into()),
        ]);
        let resolve = |mut sections: Sections, art: &Sections| {
            merge_weapon_mounts(&mut sections, art);
            let data = rera21_match::rules::Rules::new(&sections);
            let unit = data.get("GUARD").unwrap();
            assert!(!data.abilities(unit.index).unwrap().crawls);
            let elite = data.abilities(unit.index).unwrap().elite_secondary_weapon.as_ref().unwrap();
            let primary = unit.primary.as_ref().unwrap().ballistics.infantry_discharge;
            let secondary = unit.secondary.as_ref().unwrap().ballistics.infantry_discharge;
            assert_eq!(secondary, elite.ballistics.infantry_discharge);
            (primary, secondary)
        };
        assert_eq!(resolve(rules.clone(), &art), ([6, 3], [7, 0]));
        rules.get_mut("GUARD").unwrap().push(("secondaryfire".into(), "2".into()));
        assert_eq!(resolve(rules.clone(), &art), ([6, 3], [2, 0]));
        art.get_mut("Actions").unwrap().truncate(1);
        assert_eq!(resolve(rules, &art), ([6, 3], [6, 3]));
    }

    #[test]
    fn flight_infantry_use_body_fire_up_unless_overridden() {
        let mut rules = Sections::new();
        rules.insert("InfantryTypes".into(), vec![("0".into(), "TROOPER".into())]);
        rules.insert("TROOPER".into(), vec![
            ("Locomotor".into(), "Jumpjet".into()), ("Image".into(), "Suit".into()),
        ]);
        let mut art = Sections::new();
        art.insert("SUIT".into(), vec![
            ("Image".into(), "body.shp".into()), ("FireUp".into(), "5".into()),
        ]);
        art.insert("BODY".into(), vec![
            ("Sequence".into(), "Moves".into()), ("FireUp".into(), "2".into()),
        ]);
        art.insert("MOVES".into(), vec![
            ("FireUp".into(), "35,4,4".into()), ("FireFly".into(), "80,7,7".into()),
            ("Hover".into(), "160,5,5".into()),
        ]);
        let timing = |mut sections: Sections, art: &Sections| {
            merge_weapon_mounts(&mut sections, art);
            let rules = rera21_match::rules::Rules::new(&sections);
            let jet = rules.get("TROOPER").unwrap().jumpjet.unwrap();
            (jet.ground_fire_up, jet.fire_frames, jet.hover_frames)
        };
        assert_eq!(timing(rules.clone(), &art), (2, 7, 5));
        let mut overridden = rules.clone();
        overridden.get_mut("TROOPER").unwrap().extend([
            ("fireup".into(), "0".into()), ("hoverframes".into(), "9".into()),
        ]);
        assert_eq!(timing(overridden, &art), (0, 7, 9));
        let mut disabled = rules.clone();
        disabled.get_mut("TROOPER").unwrap().push(("HoverFrames".into(), "0".into()));
        assert_eq!(timing(disabled, &art), (2, 7, 0));
        art.get_mut("BODY").unwrap().pop();
        assert_eq!(timing(rules.clone(), &art), (0, 7, 5));
        art.get_mut("MOVES").unwrap().pop();
        assert_eq!(timing(rules.clone(), &art), (0, 7, 0));
        art.remove("MOVES");
        assert_eq!(timing(rules, &art), (0, 0, 0));
    }

    #[test]
    fn wall_art_contributes_overlay_and_respects_scenario_damage_levels() {
        let mut rules = Sections::new();
        rules.insert("BuildingTypes".into(), vec![("0".into(), "FENCE".into())]);
        rules.insert("FENCE".into(), vec![
            ("Image".into(), "FENCEART".into()), ("Foundation".into(), "1x1".into()),
            ("DamageLevels".into(), "2".into()),
        ]);
        let mut art = Sections::new();
        art.insert("FENCEART".into(), vec![
            ("ToOverlay".into(), "WOOD".into()), ("DamageLevels".into(), "3".into()),
        ]);
        let merged = merge_art_foundations(rules, &art, |_, _| None);
        let entries = &merged["FENCE"];
        assert!(entries.iter().any(|(k, v)| k == "ToOverlay" && v == "WOOD"));
        let levels: Vec<_> = entries.iter().filter(|(k, _)| k == "DamageLevels")
            .map(|(_, v)| v.as_str()).collect();
        assert_eq!(levels, ["2"]);
    }

    #[test]
    fn fire_ports_keep_indices_and_delay_from_the_resolved_building_image() {
        let mut rules = Sections::new();
        rules.insert("BuildingTypes".into(), vec![("0".into(), "POST".into())]);
        rules.insert("POST".into(), vec![
            ("Image".into(), "SHELTER".into()), ("Foundation".into(), "1x1".into()),
            ("CanBeOccupied".into(), "yes".into()), ("MaxNumberOccupants".into(), "3".into()),
            ("MuzzleFlash0".into(), "7,4".into()),
        ]);
        let mut art = Sections::new();
        art.insert("SHELTER".into(), vec![
            ("MuzzleFlash0".into(), "1,1".into()), ("MuzzleFlash2".into(), "-8, 20".into()),
            ("IsAnimDelayedFire".into(), "yes".into()), ("DelayedFireDelay".into(), "17".into()),
        ]);
        let merged = merge_art_foundations(rules, &art, |_, _| None);
        let rules = rera21_match::rules::Rules::new(&merged);
        let post = rules.get("POST").unwrap();
        assert_eq!(post.quarters.delayed_fire, 17);
        let profile = rules.abilities(post.index).unwrap();
        assert_eq!(&*profile.passenger_ports, &[[7, 4, 0], [0, 0, 0], [-8, 20, 0]]);
    }

    #[test]
    fn prism_art_fire_delay_honors_image_and_scenario_overrides() {
        let mut rules = Sections::new();
        rules.insert("General".into(), vec![("PrismType".into(), "TOWER".into())]);
        rules.insert("BuildingTypes".into(), vec![("0".into(), "TOWER".into())]);
        rules.insert("TOWER".into(), vec![
            ("Image".into(), "LENS".into()), ("Foundation".into(), "1x1".into()),
        ]);
        let mut art = Sections::new();
        art.insert("LENS".into(), vec![
            ("IsAnimDelayedFire".into(), "yes".into()), ("DelayedFireDelay".into(), "28".into()),
        ]);
        let delay = |rules| {
            let sections = merge_art_foundations(rules, &art, |_, _| None);
            rera21_match::rules::Rules::new(&sections).general.prism.fire_up
        };
        assert_eq!(delay(rules.clone()), 28);
        rules.get_mut("TOWER").unwrap().push(("DelayedFireDelay".into(), "7".into()));
        assert_eq!(delay(rules), 7);
    }

    #[test]
    fn construction_uses_the_resolved_image_even_with_a_map_foundation() {
        let mut rules = Sections::new();
        rules.insert("BuildingTypes".into(), vec![("0".into(), "SITE".into())]);
        rules.insert("SITE".into(), vec![
            ("Foundation".into(), "2x3".into()),
            ("Gate".into(), "yes".into()),
            ("Image".into(), "FACADE".into()),
        ]);
        let mut art = Sections::new();
        art.insert("FACADE".into(), vec![("Buildup".into(), "GATEUP".into())]);
        let unresolved = merge_art_foundations(rules.clone(), &art, |_, _| None);
        assert_eq!(section_field(Some(&unresolved), "SITE", "BuildupFrames"), None);
        let bound = merge_art_foundations(rules, &art, |id, gate| {
            assert!(id.eq_ignore_ascii_case("FACADE"));
            assert!(gate);
            Some(14)
        });
        assert_eq!(section_field(Some(&bound), "SITE", "BuildupFrames"), Some("14"));
        assert_eq!(section_field(Some(&bound), "SITE", "Foundation"), Some("2x3"));
        assert_eq!(section_field(Some(&bound), "SITE", "Height"), Some("2"));
    }

    #[test]
    fn art_foundation_fills_missing_building_foundation() {
        let mut rules = Sections::new();
        rules.insert("BuildingTypes".into(), vec![("0".into(), "GACNST".into())]);
        rules.insert("GACNST".into(), vec![("Image".into(), "GACNST".into())]);
        let mut art = Sections::new();
        art.insert("GACNST".into(), vec![("Foundation".into(), "4x4".into())]);
        let out = merge_art_foundations(rules, &art, |_, _| None);
        assert!(valid_foundation_from_entries(
            out.get("GACNST").map(Vec::as_slice).unwrap_or(&[])
        ));
    }

    #[test]
    fn deploy_pad_and_chebyshev_edges() {
        assert_eq!(deploy_pad_size("GAWEAP"), (5, 3));
        assert_eq!(deploy_pad_size("GACNST"), (4, 4));
        // Anchor (2,2) size 4x4 covers [2..=5]×[2..=5].
        assert_eq!(chebyshev_to_footprint(0, 0, 2, 2, 4, 4), 2);
        assert_eq!(chebyshev_to_footprint(5, 5, 2, 2, 4, 4), 0);
        assert_eq!(chebyshev_to_footprint(6, 6, 2, 2, 4, 4), 1);
        assert_eq!(chebyshev_to_footprint(3, 3, 2, 2, 4, 4), 0);
    }

    #[test]
    fn faction_kits_and_clamp() {
        assert_eq!(faction_kit(0).mcv, "AMCV");
        assert_eq!(faction_kit(1).base, "NACNST");
        assert_eq!(faction_kit(2).infantry, "INIT");
        assert_eq!(clamp_faction(9), 0);
    }

    #[test]
    fn starting_credits_follow_setup_only_outside_campaign() {
        assert_eq!(resolve_starting_credits(false, 10_000), Some(10_000));
        assert_eq!(resolve_starting_credits(false, 5_000), Some(5_000));
        assert_eq!(resolve_starting_credits(false, 0), Some(0));
        assert_eq!(resolve_starting_credits(false, 100_000), Some(100_000));
        assert_eq!(resolve_starting_credits(true, 10_000), None);
        assert_eq!(resolve_starting_credits(true, 50_000), None);
        // Default StartRequest leaves credits unset until resolve runs.
        let mut req = StartRequest::default();
        assert!(req.starting_credits.is_none());
        req.starting_credits = resolve_starting_credits(false, 15_000);
        assert_eq!(req.starting_credits, Some(15_000));
        req.starting_credits = resolve_starting_credits(true, 15_000);
        assert!(req.starting_credits.is_none());
    }

    #[test]
    fn local_simulation_seed_hashes_map_name_repeatably() {
        // Default StartRequest leaves seed 0 until load fills it from map_name.
        assert_eq!(StartRequest::default().simulation_seed, 0);
        let a = local_simulation_seed("campaign/all01umd.map");
        let b = local_simulation_seed("campaign/all01umd.map");
        let c = local_simulation_seed("campaign/sov01umd.map");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a, crc32fast::hash(b"campaign/all01umd.map"));
        // Load path assigns the helper result onto StartRequest.simulation_seed.
        let req = StartRequest {
            simulation_seed: local_simulation_seed("maps/foo.map"),
            ..StartRequest::default()
        };
        assert_eq!(req.simulation_seed, crc32fast::hash(b"maps/foo.map"));
    }

    #[test]
    fn short_game_follows_flag0_only_outside_campaign() {
        let on = [true, false, false, false, false];
        let off = [false, true, true, true, true];
        assert!(resolve_short_game(false, on));
        assert!(!resolve_short_game(false, off));
        assert!(!resolve_short_game(true, on));
        assert!(!resolve_short_game(true, [true; 5]));
        // Shared load path: resolve_short_game(cfg.campaign, cfg.setup.flags).
        let mut req = StartRequest::default();
        assert!(!req.short_game);
        req.short_game = resolve_short_game(false, on);
        assert!(req.short_game);
        req.short_game = resolve_short_game(false, off);
        assert!(!req.short_game);
        req.short_game = resolve_short_game(true, on);
        assert!(!req.short_game);
    }

    #[test]
    fn mission_house_resolves_country_and_profile_before_start() {
        let rules = ini_to_sections(&Ini::parse(b"[Red]\nSide=Nod\n[Blue]\nSide=GDI\n").unwrap());
        let map = Ini::parse(b"[Basic]\nPlayer=Home\n[Home]\nCountry=Red\n").unwrap();
        assert_eq!(campaign_faction(&map, &rules, "ra2"), Some(1));
        let direct = Ini::parse(b"[Basic]\nPlayer=Blue\n").unwrap();
        assert_eq!(campaign_faction(&direct, &rules, "yuri"), Some(0));
        let custom = Ini::parse(b"[Basic]\nPlayer=Red\n[RED]\nSide=thirdside\n").unwrap();
        assert_eq!(campaign_faction(&custom, &rules, "yuri"), Some(2));
        assert_eq!(campaign_faction(&custom, &rules, "ra2"), None);
        assert_eq!(campaign_faction(&Ini::default(), &rules, "yuri"), None);
    }

    #[test]
    fn country_maps_to_faction_and_player_setup() {
        assert_eq!(faction_for_country(0), 0);
        assert_eq!(faction_for_country(3), 0);
        assert_eq!(faction_for_country(8), 0);
        assert_eq!(faction_for_country(4), 1);
        assert_eq!(faction_for_country(7), 1);
        assert_eq!(faction_for_country(9), 2);
        assert_eq!(concrete_country(9), 9);
        assert_eq!(concrete_country(RANDOM_COUNTRY), 0);
        let mut setup = Setup::default();
        setup.rows[0].country = 4;
        assert_eq!(player_faction_from_setup(&setup), 1);
        setup.rows[0].country = 9;
        assert_eq!(player_faction_from_setup(&setup), 2);
        setup.rows[0].country = RANDOM_COUNTRY;
        assert_eq!(player_faction_from_setup(&setup), 0);
    }

    #[test]
    fn resolved_skirmish_setup_fills_random_from_match_seed() {
        let mut cfg = Config {
            roots: vec![],
            profile: "yuri".into(),
            map: "seeded.map".into(),
            campaign: false,
            difficulty: Default::default(),
            faction_pinned: false,
            faction: 0,
            speed: 6,
            direct: false,
            offscreen: false,
            frames: None,
            snapshot: None,
            script: None,
            setup: Setup::default(),
        };
        cfg.setup.seed = Some(12345);
        cfg.setup.rows[0].country = 0;
        cfg.setup.rows[1].country = RANDOM_COUNTRY;
        cfg.setup.rows[1].cpu = 2;
        let a = resolved_skirmish_setup(&cfg);
        let b = resolved_skirmish_setup(&cfg);
        assert_eq!(a.rows[1].country, b.rows[1].country);
        assert_ne!(a.rows[1].country, RANDOM_COUNTRY);
        assert!(a.rows[1].country < 10);
        assert_eq!(a.rows[0].country, 0);
        let mut req = StartRequest::default();
        bind_skirmish_seats(&mut req, &a).unwrap();
        assert_eq!(req.player_country.as_deref(), Some("Americans"));
        assert_eq!(req.skirmish_countries[1].1, crate::menu::loading::COUNTRY_KEYS[a.rows[1].country as usize]);
        // Explicit seed overrides map hash.
        assert_eq!(cfg.match_seed(), 12345);
        assert_eq!(local_simulation_seed("seeded.map"), crc32fast::hash(b"seeded.map"));
        cfg.setup.seed = None;
        assert_eq!(cfg.match_seed(), local_simulation_seed("seeded.map"));
    }

    #[test]
    fn opening_escort_dto_carries_full_baseline_hp_before_match_scaling() {
        let mut units = Vec::new();
        let mut types = BTreeMap::new();
        let mut next = 1;
        for (kind, type_id) in [(KIND_TANK, "MTNK"), (KIND_INFANTRY, "E1")] {
            let escort = opening::PlacedEscort {
                unit: opening::EscortUnit { type_id: type_id.into(), kind },
                x: 2, y: 3,
            };
            register_escort(&mut units, &mut types, &mut next, 0, &escort);
        }
        assert_eq!(units[0].hp, 240);
        assert_eq!(units[1].hp, 100);
        assert_eq!(types["1"], "MTNK");
        assert_eq!(types["2"], "E1");
    }

    #[test]
    fn opening_budget_replaces_fixed_three_tank_seven_infantry() {
        // Desktop escorts come from match opening cost × UnitCount, not a fixed mix.
        let mut sections = Sections::new();
        sections.insert(
            "Countries".into(),
            vec![
                ("0".into(), "Americans".into()),
                ("1".into(), "Russians".into()),
            ],
        );
        sections.insert(
            "Americans".into(),
            vec![("Multiplay".into(), "yes".into()), ("Side".into(), "GDI".into())],
        );
        sections.insert(
            "Russians".into(),
            vec![("Multiplay".into(), "yes".into()), ("Side".into(), "Nod".into())],
        );
        sections.insert(
            "InfantryTypes".into(),
            vec![("0".into(), "E1".into()), ("1".into(), "E2".into())],
        );
        sections.insert(
            "VehicleTypes".into(),
            vec![
                ("0".into(), "MTNK".into()),
                ("1".into(), "HTNK".into()),
                ("2".into(), "AMCV".into()),
            ],
        );
        sections.insert(
            "General".into(),
            vec![("BaseUnit".into(), "AMCV,SMCV,PCV".into())],
        );
        for (id, cost, owner) in [
            ("E1", "200", "Americans"),
            ("E2", "200", "Russians"),
            ("MTNK", "700", "Americans"),
            ("HTNK", "900", "Russians"),
            ("AMCV", "3000", "Americans"),
        ] {
            sections.insert(
                id.into(),
                vec![
                    ("Cost".into(), cost.into()),
                    ("TechLevel".into(), "1".into()),
                    ("Owner".into(), owner.into()),
                    ("Strength".into(), "100".into()),
                ],
            );
        }
        let mut setup = Setup::default();
        setup.unit_count = 10;
        setup.rows[0].country = 0;
        setup.rows[0].start = 1;
        setup.rows[1].cpu = 2;
        setup.rows[1].country = 4;
        setup.rows[1].team = 2;
        setup.rows[1].start = 2;
        let active = vec![(0, setup.rows[0]), (1, setup.rows[1])];
        let origins = [(10, 10), (30, 30)];
        let mut occupied = HashSet::new();
        occupied.insert(cell_key(10, 10));
        occupied.insert(cell_key(30, 30));
        let (plan, placed) = opening::plan_seat_placements(
            &sections,
            &setup,
            "yuri",
            "map",
            &active,
            &origins,
            80,
            11,
            |x, y| occupied.insert(cell_key(x, y)),
        )
        .expect("budget escorts");
        assert!(plan.stock_economy);
        assert!(setup.unit_count > 0);
        for seat in &placed {
            let tanks = seat.iter().filter(|p| p.unit.kind == KIND_TANK).count();
            let infantry = seat.iter().filter(|p| p.unit.kind == KIND_INFANTRY).count();
            assert!(
                !(tanks == 3 && infantry == 7),
                "fixed 3/7 mix must not return from opening budget"
            );
            assert!(seat.iter().all(|p| p.unit.type_id != "AMCV"));
        }
        // UnitCount 0 → MCV only (no escorts).
        setup.unit_count = 0;
        let mut occupied0 = HashSet::new();
        occupied0.insert(cell_key(10, 10));
        occupied0.insert(cell_key(30, 30));
        let (_plan0, placed0) = opening::plan_seat_placements(
            &sections,
            &setup,
            "yuri",
            "map",
            &active,
            &origins,
            80,
            11,
            |x, y| occupied0.insert(cell_key(x, y)),
        )
        .expect("zero escorts");
        assert!(placed0.iter().all(|s| s.is_empty()));
    }

    #[test]
    fn active_seats_require_cpu_and_keep_every_enabled_row() {
        let mut setup = Setup::default();
        for seat in &mut setup.rows {
            seat.cpu = 0;
        }
        assert!(
            active_skirmish_seats(&setup)
                .unwrap_err()
                .contains("at least one computer")
        );

        setup.rows[1].cpu = 1;
        setup.rows[3].cpu = 2;
        setup.rows[3].country = 9;
        setup.rows[3].start = 4;
        setup.rows[3].team = 2;
        let seats = active_skirmish_seats(&setup).expect("cpus");
        assert_eq!(seats.len(), 3);
        assert_eq!(seats[0].0, 0);
        assert_eq!(seats[1].0, 1);
        assert_eq!(seats[2].0, 3);
        assert_eq!(seats[2].1.country, 9);
        assert_eq!(seats[2].1.team, 2);
    }

    #[test]
    fn empty_seat_skips_side_one_and_maps_extra_cpu_to_side_four() {
        let mut setup = Setup::default();
        setup.rows[0].country = 1;
        setup.rows[1].cpu = 0; // close first computer row
        setup.rows[2].cpu = 1;
        setup.rows[2].country = 4;
        setup.rows[2].team = 0;
        let seats = active_skirmish_seats(&setup).expect("skip empty");
        assert_eq!(seats.len(), 2);
        assert_eq!(seats[0].0, 0);
        assert_eq!(seats[1].0, 2);
        assert_eq!(Setup::side_for_row(seats[0].0), 0);
        assert_eq!(Setup::side_for_row(seats[1].0), 4);

        let mut req = StartRequest::default();
        bind_skirmish_seats(&mut req, &setup).expect("seats");
        assert_eq!(req.skirmish_countries, [(0, String::from("French")), (4, String::from("Russians"))]);
        let list = req.skirmish_seats;
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].side, 0);
        assert_eq!(list[0].cpu, 0);
        assert_eq!(list[1].side, 4);
        assert_eq!(list[1].cpu, 1);
        assert_eq!(list[1].team, 0);
    }

    #[test]
    fn same_team_only_setup_is_rejected_with_clear_message() {
        let mut setup = Setup::default();
        setup.rows[0].team = 1;
        setup.rows[1].cpu = 2;
        setup.rows[1].team = 1;
        let err = active_skirmish_seats(&setup).unwrap_err();
        assert!(err.contains("hostile opponent"), "{err}");
        assert!(err.contains("team"), "{err}");

        // Ally computers plus one independent enemy remain legal.
        setup.rows[2].cpu = 1;
        setup.rows[2].team = 0;
        let seats = active_skirmish_seats(&setup).expect("has enemy");
        assert_eq!(seats.len(), 3);
        let mut req = StartRequest::default();
        bind_skirmish_seats(&mut req, &setup).expect("list");
        let list = req.skirmish_seats;
        assert_eq!(list[0].team, 1);
        assert_eq!(list[1].side, 1);
        assert_eq!(list[1].team, 1);
        assert_eq!(list[2].side, 4);
        assert_eq!(list[2].team, 0);
        assert!(setup.allied_to_player(1));
        assert!(!setup.allied_to_player(4));
    }

    #[test]
    fn skirmish_seat_list_distinguishes_cpu_and_preserves_raw_sides() {
        let mut setup = Setup::default();
        setup.rows[1].cpu = 3;
        setup.rows[1].team = 0;
        setup.rows[4].cpu = 1;
        setup.rows[4].team = 2;
        let mut req = StartRequest::default();
        bind_skirmish_seats(&mut req, &setup).expect("multi");
        let list = req.skirmish_seats;
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].side, 0);
        assert_eq!(list[0].team, 0);
        assert_eq!(list[0].cpu, 0);
        assert_eq!(list[1].side, 1);
        assert_eq!(list[1].team, 0);
        assert_eq!(list[1].cpu, 3);
        assert_eq!(list[2].side, 6); // row 4 → side 6
        assert_eq!(list[2].team, 2);
        assert_eq!(list[2].cpu, 1);
    }

    #[test]
    fn start_origins_honour_fixed_slots_dedup_and_random_fill() {
        let mut map = empty_map();
        for id in 0..4u32 {
            map.waypoints.insert(id, ((id as i32) * 10, 1));
        }
        let seats = [
            (
                0,
                Seat {
                    start: 1,
                    ..Seat::default()
                },
            ),
            (
                1,
                Seat {
                    cpu: 1,
                    start: 0,
                    ..Seat::default()
                },
            ),
            (
                2,
                Seat {
                    cpu: 1,
                    start: 3,
                    ..Seat::default()
                },
            ),
        ];
        let origins = assign_start_origins(&map, &seats).expect("origins");
        assert_eq!(origins[0], (0, 1)); // start 1 → wp0
        assert_eq!(origins[2], (20, 1)); // start 3 → wp2
        // Random seat takes the lowest free waypoint (wp1).
        assert_eq!(origins[1], (10, 1));

        let dup = [
            (
                0,
                Seat {
                    start: 2,
                    ..Seat::default()
                },
            ),
            (
                1,
                Seat {
                    cpu: 1,
                    start: 2,
                    ..Seat::default()
                },
            ),
        ];
        let err = assign_start_origins(&map, &dup).unwrap_err();
        assert!(err.contains("already taken"), "{err}");

        let missing = [
            (
                0,
                Seat {
                    start: 8,
                    ..Seat::default()
                },
            ),
            (
                1,
                Seat {
                    cpu: 1,
                    start: 0,
                    ..Seat::default()
                },
            ),
        ];
        let err = assign_start_origins(&map, &missing).unwrap_err();
        assert!(err.contains("missing waypoint"), "{err}");

        let crowded = [
            (
                0,
                Seat {
                    start: 0,
                    ..Seat::default()
                },
            ),
            (
                1,
                Seat {
                    cpu: 1,
                    start: 0,
                    ..Seat::default()
                },
            ),
            (
                2,
                Seat {
                    cpu: 1,
                    start: 0,
                    ..Seat::default()
                },
            ),
            (
                3,
                Seat {
                    cpu: 1,
                    start: 0,
                    ..Seat::default()
                },
            ),
            (
                4,
                Seat {
                    cpu: 1,
                    start: 0,
                    ..Seat::default()
                },
            ),
        ];
        let err = assign_start_origins(&map, &crowded).unwrap_err();
        assert!(err.contains("no free start"), "{err}");
    }

    #[test]
    #[ignore = "requires standard maps and archives in RERA21_ASSETS"]
    fn mounted_skirmish_preserves_parked_vehicles_across_both_profiles() {
        let root = std::path::PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
        for profile in ["ra2", "yuri"] {
            let lib = Library::open(std::slice::from_ref(&root), profile).unwrap();
            let name = crate::config::default_map_for_profile(profile);
            let bytes = lib.read(name).unwrap();
            let ini = Ini::parse(&bytes).unwrap();
            let mut land = Terrain::load(&lib, profile, Map::parse(&bytes).unwrap()).unwrap();
            let (width, height) = grid_size(&land.map, &[]);
            let rules = apply_map_rules_overlay(load_rules_sections(&lib, profile).unwrap(), &ini_to_sections(&ini));
            let art = load_art_sections_optional(&lib, profile).unwrap();
            let mut req = StartRequest {
                width, height, profile_id: profile.into(),
                rules: Some(merge_art_foundations(rules, &art, |_, _| None)),
                simulation_seed: 3, ..StartRequest::default()
            };
            let mut setup = Setup::default();
            setup.rows[1].country = 1;
            let (facings, _) = skirmish_units_with_sites(
                &mut req, &mut land, &ini, &setup, profile, name, 3,
            ).unwrap();
            bind_skirmish_seats(&mut req, &setup).unwrap();
            let rows = ini.section("Units").unwrap();
            assert!(!rows.is_empty());
            assert_eq!(req.sleeping.len(), rows.len());
            let mut session = BattleSession::new();
            let state = session.start_native(req, NativeOpening {
                playable: collect_playable_mask(&land, width, height),
                ground_levels: collect_ground_levels(&land.map, width, height),
                facings: &facings,
                terrain: collect_terrain_bytes(&land, width, height),
                ramps: land.ramps(),
                terrain_objects: vec![], overlays: vec![], smudges: vec![], bridges: vec![],
            });
            assert!(matches!(state, BattleResponse::State { .. }), "{profile}: {state:?}");
            assert!(session.advance_saved(90, &[]));
            let BattleResponse::State { units, .. } = session.saved_state() else { panic!() };
            let parked: Vec<_> = units.iter().filter(|u| u.side == 3 && u.kind == KIND_TANK).collect();
            assert_eq!(parked.len(), rows.len());
            for (_, row) in rows {
                let fields: Vec<_> = row.split(',').map(str::trim).collect();
                let (x, y) = (fields[3].parse::<i32>().unwrap(), fields[4].parse::<i32>().unwrap());
                let car = parked.iter().find(|u| (u.x, u.y) == (x, y)).expect(row);
                assert_eq!(car.type_id.as_deref(), Some(fields[1]));
                let facing = fields[5].parse::<u8>().unwrap();
                assert_eq!(facings[&car.id], facing);
                assert_eq!(session.body_yaw32(car.id), Some(u16::from(facing.wrapping_neg()) * 45));
                assert!(car.hp > 0 && car.air_height == 0 && car.stride == 0);
            }
        }
    }

    #[test]
    fn skirmish_preserves_free_radar_without_enabling_mission_actions() {
        let ini = Ini::parse(b"[Basic]\nFreeRadar=yes\nPlayer=FORCE\n[Lighting]\nAmbient=1\n[Actions]\nTrigger=0\n").unwrap();
        let meta = skirmish_metadata(&ini_to_sections(&ini)).unwrap();
        assert_eq!(meta.len(), 2);
        assert_eq!(meta["Basic"], [("FreeRadar".into(), "yes".into())]);
        assert_eq!(meta["Lighting"].len(), 1);
        let other = Ini::parse(b"[Basic]\nPlayer=FORCE\n").unwrap();
        assert!(skirmish_metadata(&ini_to_sections(&other)).is_none());
    }

    #[test]
    fn terrain_occupation_uses_registered_types_and_theater_specific_low_bits() {
        let rules = Ini::parse(b"[TerrainTypes]\n0=OAK\n1=PINE\n2=BUSH\n[OAK]\nTemperateOccupationBits=12\nSnowOccupationBits=-2\n[BUSH]\nTemperateOccupationBits=8\nLegalTarget=yes\n").unwrap();
        let map = Ini::parse(b"[Terrain]\n75089=Oak\n77087=PINE\nBAD=OAK\n-2=OAK\n4009=BAD\n5009=BUSH\n").unwrap();
        let rules = ini_to_sections(&rules);
        let cells = |theater| terrain_occupation(&map, &rules, theater, None).into_iter()
            .map(|p| (p.x, p.y, p.mask)).collect::<Vec<_>>();
        assert_eq!(cells("URBAN"), [(89, 75, 4), (87, 77, 7), (9, 5, 0)]);
        let art = ini_to_sections(&Ini::parse(b"[PINE]\nFoundation=2x1\n").unwrap());
        let pine = terrain_occupation(&map, &rules, "URBAN", Some(&art))[1];
        assert_eq!((pine.x, pine.y, pine.width, pine.height, pine.mask), (87, 77, 2, 1, 7));
        assert_eq!((pine.armor, pine.hp, pine.immune), (6, -1, false));
        assert!(!pine.legal_target);
        assert!(terrain_occupation(&map, &rules, "snow", None)[2].legal_target);
        assert_eq!(cells("snow"), [(89, 75, 6), (87, 77, 7), (9, 5, 7)]);
    }

    #[test]
    fn ini_to_sections_keeps_entry_order() {
        let ini = Ini::parse(b"[Alpha]\nB=2\nA=1\n[Beta]\nZ=9\n").expect("ini");
        let sections = ini_to_sections(&ini);
        assert_eq!(
            sections.get("Alpha").map(Vec::as_slice),
            Some([("B".into(), "2".into()), ("A".into(), "1".into())].as_slice())
        );
        assert!(sections.contains_key("Beta"));
    }

    #[test]
    fn formation_search_stays_near_pad_not_whole_map() {
        let (x0, y0, x1, y1) = formation_search_bounds(20, 30, 4, 4, 200, 200);
        assert_eq!((x0, y0), (20 - FORMATION_MAX, 30 - FORMATION_MAX));
        assert_eq!(
            (x1, y1),
            (20 + 4 - 1 + FORMATION_MAX, 30 + 4 - 1 + FORMATION_MAX)
        );
        // Clipped to board edges.
        let (cx0, cy0, cx1, cy1) = formation_search_bounds(0, 0, 4, 4, 8, 8);
        assert_eq!((cx0, cy0), (0, 0));
        assert!(cx1 < 8 && cy1 < 8);
        assert!(cx1 <= 4 - 1 + FORMATION_MAX);
    }

    #[test]
    fn formation_dir8_covers_eight_compass_wedges() {
        assert_eq!(formation_dir8(5, 0), 0); // E
        assert_eq!(formation_dir8(4, 4), 1); // SE
        assert_eq!(formation_dir8(0, 5), 2); // S
        assert_eq!(formation_dir8(-4, 4), 3); // SW
        assert_eq!(formation_dir8(-5, 0), 4); // W
        assert_eq!(formation_dir8(-4, -4), 5); // NW
        assert_eq!(formation_dir8(0, -5), 6); // N
        assert_eq!(formation_dir8(4, -4), 7); // NE
        assert_eq!(formation_pad_center(10, 20, 4, 4), (12, 22));
        assert_eq!(formation_pad_center(10, 20, 5, 3), (12, 21));
    }

    #[test]
    fn formation_slots_disperse_across_directions_not_one_diagonal() {
        let occupied = HashSet::new();
        let open = |_x: i32, _y: i32| false;
        let bx = 16;
        let by = 16;
        let fw = 4;
        let fh = 4;
        let (cx, cy) = formation_pad_center(bx, by, fw, fh);
        let need = 8;
        let spots = select_formation_slots((64, 64), (bx, by), &occupied, need, (fw, fh), open);
        assert_eq!(spots.len(), need);

        let mut dirs = HashSet::new();
        for &(x, y) in &spots {
            let dist = chebyshev_to_footprint(x, y, bx, by, fw, fh);
            assert!(
                (FORMATION_MIN..=FORMATION_MAX).contains(&dist),
                "slot {x},{y} dist {dist} outside ring"
            );
            dirs.insert(formation_dir8(x - cx, y - cy));
        }
        assert_eq!(
            dirs.len(),
            8,
            "prefer eight distinct directions, got {dirs:?}"
        );

        // Old sort-by-(dist,y,x) collapsed onto one diagonal edge; refuse that.
        let d0 = spots[0].0 - spots[0].1;
        let s0 = spots[0].0 + spots[0].1;
        let all_main = spots.iter().all(|&(x, y)| x - y == d0);
        let all_anti = spots.iter().all(|&(x, y)| x + y == s0);
        assert!(
            !all_main && !all_anti,
            "slots must not lie on one straight diagonal: {spots:?}"
        );

        // Classic 2 tanks + 4 infantry: six headcount, first two (vehicles) apart.
        let six = select_formation_slots((64, 64), (bx, by), &occupied, 6, (fw, fh), open);
        assert_eq!(six.len(), 6);
        let tank_a = formation_dir8(six[0].0 - cx, six[0].1 - cy);
        let tank_b = formation_dir8(six[1].0 - cx, six[1].1 - cy);
        assert_ne!(tank_a, tank_b, "starting vehicles share a direction");
        let mut infantry_dirs = HashSet::new();
        for &(x, y) in &six[2..] {
            infantry_dirs.insert(formation_dir8(x - cx, y - cy));
        }
        assert!(
            infantry_dirs.len() >= 3,
            "infantry squad should fan out, got {infantry_dirs:?}"
        );
    }

    #[test]
    fn formation_slots_skip_blocked_occupied_and_stay_deterministic() {
        let mut occupied = HashSet::new();
        // Block the natural east pick at dist 3 from a 4x4 pad at (16,16):
        // pad covers [16..=19]×[16..=19]; east ring starts at x=22.
        occupied.insert(cell_key(22, 17));
        occupied.insert(cell_key(22, 18));
        let blocked_cells: HashSet<(i32, i32)> =
            [(22, 16), (23, 17), (24, 18)].into_iter().collect();
        let is_blocked = |x: i32, y: i32| blocked_cells.contains(&(x, y));

        let a = select_formation_slots((48, 48), (16, 16), &occupied, 6, (4, 4), is_blocked);
        let b = select_formation_slots((48, 48), (16, 16), &occupied, 6, (4, 4), is_blocked);
        assert_eq!(a, b, "deterministic");
        assert_eq!(a.len(), 6);
        for &(x, y) in &a {
            assert!(!occupied.contains(&cell_key(x, y)));
            assert!(!blocked_cells.contains(&(x, y)));
            assert!((0..48).contains(&x) && (0..48).contains(&y));
            let dist = chebyshev_to_footprint(x, y, 16, 16, 4, 4);
            assert!((FORMATION_MIN..=FORMATION_MAX).contains(&dist));
        }

        // Tiny board: never walks off-map; may return fewer than requested.
        let tight =
            select_formation_slots((6, 6), (1, 1), &HashSet::new(), 8, (2, 2), |_x, _y| false);
        assert!(tight.len() <= 8);
        for &(x, y) in &tight {
            assert!((0..6).contains(&x) && (0..6).contains(&y));
        }
    }

    #[test]
    fn formation_slots_zero_need_and_full_block_are_empty() {
        assert!(
            select_formation_slots((32, 32), (8, 8), &HashSet::new(), 0, (4, 4), |_, _| false)
                .is_empty()
        );
        let none =
            select_formation_slots((32, 32), (8, 8), &HashSet::new(), 4, (4, 4), |_, _| true);
        assert!(none.is_empty());
    }

    #[test]
    fn skirmish_opens_as_faction_mcv_for_player_and_extra_seats() {
        // Slider 0: escorts empty via opening budget; each seat still registers a faction MCV.
        assert_eq!(DEPLOY_ANCHOR_OFFSET, 1);

        let mut units = Vec::new();
        let mut types = BTreeMap::new();
        let mut next_id = 1u32;

        // Human (side 0, Allied) + skipped first CPU row + extra seat (side 4, Soviet).
        // Start coords are the MCV cell itself — no +1,+1 shift.
        register_skirmish_mcv(&mut units, &mut types, &mut next_id, 0, 0, (10, 20));
        register_skirmish_mcv(&mut units, &mut types, &mut next_id, 4, 1, (40, 50));
        register_skirmish_mcv(&mut units, &mut types, &mut next_id, 5, 2, (7, 9));

        assert_eq!(units.len(), 3);
        assert_eq!(units[0].side, 0);
        assert_eq!(units[0].kind, KIND_TANK);
        assert_eq!((units[0].x, units[0].y), (10, 20));
        assert_eq!(units[0].hp, HP_TANK);
        assert_eq!(types.get("1").map(String::as_str), Some("AMCV"));

        assert_eq!(units[1].side, 4);
        assert_eq!(units[1].kind, KIND_TANK);
        assert_eq!((units[1].x, units[1].y), (40, 50));
        assert_eq!(types.get("2").map(String::as_str), Some("SMCV"));

        assert_eq!(units[2].side, 5);
        assert_eq!((units[2].x, units[2].y), (7, 9));
        assert_eq!(types.get("3").map(String::as_str), Some("PCV"));

        // Never open as a pre-built construction yard.
        for tid in types.values() {
            assert!(
                matches!(tid.as_str(), "AMCV" | "SMCV" | "PCV"),
                "expected MCV type, got {tid}"
            );
            assert!(!matches!(tid.as_str(), "GACNST" | "NACNST" | "YACNST"));
        }
        for fac in 0..=2u8 {
            let kit = faction_kit(fac);
            assert_ne!(kit.mcv, kit.base);
        }
    }

    #[test]
    fn mcv_pad_top_left_uses_offset_and_stays_in_bounds() {
        assert_eq!(mcv_pad_top_left(10, 20), (9, 19));
        assert_eq!(mcv_pad_top_left(1, 1), (0, 0));
        assert_eq!(mcv_pad_top_left(0, 0), (0, 0));
        assert_eq!(mcv_pad_top_left(0, 5), (0, 4));
    }

    #[test]
    fn legal_origin_allows_start_when_neighbours_blocked() {
        let origin = (5, 5);
        let blocked: HashSet<(i32, i32)> = [
            (4, 4),
            (4, 5),
            (4, 6),
            (5, 4),
            (5, 6),
            (6, 4),
            (6, 5),
            (6, 6),
        ]
        .into_iter()
        .collect();
        let is_blocked = |x: i32, y: i32| blocked.contains(&(x, y));
        assert!(skirmish_origin_legal(32, 32, origin, is_blocked));
        assert!(!skirmish_origin_legal(32, 32, (4, 4), is_blocked));
        assert!(!skirmish_origin_legal(32, 32, (-1, 0), |_, _| false));
        assert!(!skirmish_origin_legal(8, 8, (8, 0), |_, _| false));

        let mut occupied = HashSet::new();
        occupied.insert(cell_key(origin.0, origin.1));
        // Full pad around MCV−1 is blocked → escorts skip; origin itself stays legal.
        assert!(!mcv_pad_clear(
            (32, 32),
            mcv_pad_top_left(origin.0, origin.1),
            (4, 4),
            origin,
            &occupied,
            is_blocked,
        ));
        // Illegal origin must not invent a substitute cell.
        assert!(!skirmish_origin_legal(32, 32, (5, 4), is_blocked));
        assert_eq!(mcv_pad_top_left(5, 4), (4, 3)); // helper only; spawn path rejects
    }

    #[test]
    fn escort_pad_clear_keeps_other_seat_mcv_starts_reserved() {
        let a = (10, 10);
        let b = (12, 11); // inside A's 4x4 pad at (9,9)
        let mut occupied = HashSet::new();
        occupied.insert(cell_key(a.0, a.1));
        occupied.insert(cell_key(b.0, b.1));
        let open = |_x: i32, _y: i32| false;
        assert!(
            !mcv_pad_clear(
                (64, 64),
                mcv_pad_top_left(a.0, a.1),
                (4, 4),
                a,
                &occupied,
                open
            ),
            "other seat MCV start inside pad must block reservation"
        );
        // Isolated seat with free pad still reserves.
        let c = (30, 30);
        occupied.insert(cell_key(c.0, c.1));
        assert!(mcv_pad_clear(
            (64, 64),
            mcv_pad_top_left(c.0, c.1),
            (4, 4),
            c,
            &occupied,
            open
        ));
    }
}
