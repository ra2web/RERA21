//! Map-authored mobile units and campaign scenario data.
//!
//! Both modes resolve unit types, terrain layers and opening missions here.
//! Only a campaign can create combatant houses and bind trigger tags.

use crate::terrain::{SURFACE_BLOCKED, SURFACE_LAND, SURFACE_VOID, SURFACE_WATER, Terrain};
use rera21_assets::ini::Ini;
use rera21_match::battle::{StartRequest, UnitDto};
use rera21_match::mission::{Recruitment, Sections};
use std::collections::{BTreeMap, HashMap, HashSet};

const KIND_INFANTRY: u8 = 0;
const KIND_TANK: u8 = 1;
const KIND_BASE: u8 = 2;
const STRUCTURE_SECTION: u8 = 3;

/// Entity ids follow occupancy priority. Initialization instead follows
/// section order and the original row, including sites admitted in a later pass.
struct MapObject {
    section: u8,
    row: usize,
    placement: Option<(u32, u8)>,
}

pub(crate) struct PlacementOrder(Vec<MapObject>);

impl PlacementOrder {
    pub(crate) fn site(&mut self, row: usize, placement: Option<(u32, u8)>) {
        self.0.push(MapObject {
            section: STRUCTURE_SECTION,
            row,
            placement,
        });
    }

    pub(crate) fn finish(mut self, req: &mut StartRequest) {
        // A site pass can revisit a row. Prefer its successful placement,
        // but keep the creation slot even when there is no simulation entity.
        self.0
            .sort_unstable_by_key(|o| (o.section, o.row, o.placement.is_none()));
        self.0.dedup_by_key(|o| (o.section, o.row));
        req.placement_order.clear();
        req.placement_order.reserve(self.0.len());
        req.unplaced_reports.clear();
        // Both lists follow source order. Invisible rows share the preceding
        // actor's visit and retain their own relative order within that gap.
        let mut hidden = req.hidden_sites.iter_mut().peekable();
        for (slot, object) in self.0.into_iter().enumerate() {
            if object.section == STRUCTURE_SECTION
                && let Some(site) = hidden.next_if(|s| s.source_row == object.row)
            {
                site.visit = req.placement_order.len() as u64;
            }
            if let Some(item) = object.placement {
                req.placement_order.push(item);
            } else {
                req.unplaced_reports.push(slot);
            }
        }
    }
}

const SIDE_PLAYER: u8 = 0;
const SIDE_ENEMY: u8 = 1;
const SIDE_ALLY: u8 = 2;
const SIDE_NEUTRAL: u8 = 3;

const MOBILITY_LAND: u8 = 0;
const MOBILITY_WATER: u8 = 1;
const MOBILITY_FLY: u8 = 2;
const MOBILITY_AMPHIBIOUS: u8 = 3;

/// Fill campaign fields on `req` from a real scenario INI and loaded terrain.
///
/// Uses existing `req.rules`. Sets `campaign`, `scenario` (Pack/Preview/Digest
/// dropped), `units`, `types`, `owners`, `object_tags`, `sleeping`, and known
/// multi-cell `foundations`. Does not touch blocked / water / void masks.
///
/// Returns mobile facings and the pending initialization order. The caller
/// finishes the order after admitting neutral structures.
pub(crate) fn populate(
    req: &mut StartRequest,
    map: &Ini,
    land: &Terrain,
) -> Result<(HashMap<u32, u8>, PlacementOrder), String> {
    let seeds = collect_placement_seeds(map);
    let (width, height) = resolve_dims(req, land, &seeds);
    if width <= 0 || height <= 0 {
        return Err("campaign map has empty grid".into());
    }
    req.width = width;
    req.height = height;
    populate_on_map(req, map, land, Placement::Campaign)
}

enum Placement<'a> {
    Campaign,
    Skirmish(&'a mut HashSet<(i32, i32)>),
}

/// Load neutral mobile rows before buildings and starting forces. Only
/// ground-level footprints compete with the reserved starting locations.
pub(crate) fn populate_neutral(
    req: &mut StartRequest,
    map: &Ini,
    land: &Terrain,
    reserved: &mut HashSet<(i32, i32)>,
) -> Result<(HashMap<u32, u8>, PlacementOrder), String> {
    if ["Units", "Aircraft", "Infantry"]
        .iter()
        .all(|name| map.section(name).is_none())
    {
        return Ok((HashMap::new(), PlacementOrder(Vec::new())));
    }
    populate_on_map(req, map, land, Placement::Skirmish(reserved))
}

fn populate_on_map(
    req: &mut StartRequest,
    map: &Ini,
    land: &Terrain,
    mode: Placement<'_>,
) -> Result<(HashMap<u32, u8>, PlacementOrder), String> {
    let mut decks = HashMap::new();
    for ov in &land.map.overlays {
        if let Some((cells, high)) =
            rera21_match::battle::BridgePiece::map_lanes(ov.rx, ov.ry, u16::from(ov.id), ov.data)
        {
            for cell in cells {
                decks.insert(cell, high);
            }
        }
    }
    populate_layers(
        req,
        map,
        req.width,
        req.height,
        |x, y| land.surface(x, y),
        &decks,
        mode,
    )
}

#[cfg(test)]
fn populate_core<F: FnMut(i32, i32) -> u8>(
    req: &mut StartRequest,
    map: &Ini,
    width: i32,
    height: i32,
    surface: F,
) -> Result<HashMap<u32, u8>, String> {
    let (facings, order) = populate_layers(
        req,
        map,
        width,
        height,
        surface,
        &HashMap::new(),
        Placement::Campaign,
    )?;
    order.finish(req);
    Ok(facings)
}

fn populate_layers<F>(
    req: &mut StartRequest,
    map: &Ini,
    width: i32,
    height: i32,
    mut surface: F,
    decks: &HashMap<(i32, i32), bool>,
    mode: Placement<'_>,
) -> Result<(HashMap<u32, u8>, PlacementOrder), String>
where
    F: FnMut(i32, i32) -> u8,
{
    let campaign = matches!(mode, Placement::Campaign);
    let houses = if campaign {
        let player = section_get(map, "Basic", "Player")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "campaign map missing Basic.Player".to_string())?;
        let keys = resolve_player_keys(map, player);
        let allies = resolve_allies(map, player, &keys);
        Some((keys, allies))
    } else {
        None
    };
    let known_tags = if campaign {
        known_tag_ids(map)
    } else {
        HashSet::new()
    };
    let rules = req.rules.as_ref();
    let fly_types = fly_type_set(rules);
    let rules_kind = rules_kind_index(rules);

    let mut candidates: Vec<Candidate> = Vec::new();

    for value in section_values(map, "Infantry") {
        let fields = split_fields(value);
        if fields.len() <= 8 {
            continue;
        }
        consider(
            &mut candidates,
            None,
            &fields[0],
            KIND_INFANTRY,
            &fields[1],
            parse_i32(&fields[3]),
            parse_i32(&fields[4]),
            fields[2].trim().parse::<i32>().unwrap_or(-1),
            parse_i32(&fields[7]),
            false,
            fields.get(11).is_some_and(|v| parse_i32(v) != 0),
            fields[5].parse::<u8>().ok().filter(|&spot| spot <= 4),
            fields
                .get(9)
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0),
            fields.get(8).map(String::as_str).unwrap_or(""),
            fields.get(6).map(String::as_str).unwrap_or(""),
            recruitment(&fields, 10, 12),
            houses.as_ref(),
            &known_tags,
            &rules_kind,
            rules,
            &fly_types,
        );
    }
    for value in section_values(map, "Units") {
        let fields = split_fields(value);
        if fields.len() <= 11 {
            continue;
        }
        consider(
            &mut candidates,
            None,
            &fields[0],
            KIND_TANK,
            &fields[1],
            parse_i32(&fields[3]),
            parse_i32(&fields[4]),
            fields[2].trim().parse::<i32>().unwrap_or(-1),
            parse_i32(&fields[5]),
            false,
            fields.get(10).is_some_and(|v| parse_i32(v) != 0),
            None,
            fields
                .get(8)
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0),
            fields.get(7).map(String::as_str).unwrap_or(""),
            fields.get(6).map(String::as_str).unwrap_or(""),
            recruitment(&fields, 9, 12),
            houses.as_ref(),
            &known_tags,
            &rules_kind,
            rules,
            &fly_types,
        );
    }
    for value in section_values(map, "Aircraft") {
        let fields = split_fields(value);
        if fields.len() <= 5 {
            continue;
        }
        consider(
            &mut candidates,
            None,
            &fields[0],
            KIND_TANK,
            &fields[1],
            parse_i32(&fields[3]),
            parse_i32(&fields[4]),
            fields[2].trim().parse::<i32>().unwrap_or(-1),
            parse_i32(&fields[5]),
            true,
            false,
            None,
            fields
                .get(8)
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0),
            fields.get(7).map(String::as_str).unwrap_or(""),
            fields.get(6).map(String::as_str).unwrap_or(""),
            recruitment(&fields, 9, 10),
            houses.as_ref(),
            &known_tags,
            &rules_kind,
            rules,
            &fly_types,
        );
    }
    // Count all source rows, including neutral, invalid and rejected ones.
    // The site pass uses the same ordinal even for sparse or unordered keys.
    let structures = map
        .section("Structures")
        .filter(|_| campaign)
        .unwrap_or_default();
    let has_building_table = rules_section(rules, "BuildingTypes").is_some();
    let mut repair_disabled = vec![false; structures.len()];
    for (row, (_, value)) in structures.iter().enumerate() {
        let fields = split_fields(value);
        if fields.len() <= 15 {
            continue;
        }
        // A section with building properties alone does not register a type.
        // Reject it before reserving a footprint or assigning an object ID.
        if has_building_table
            && rules_kind.get(&fields[1].trim().to_ascii_lowercase()) != Some(&KIND_BASE)
        {
            continue;
        }
        // The site pass keeps the initialization slot and construction
        // reservation of hidden structures for every house.
        if crate::scenario::invisible_structure(rules, fields[1].trim()) {
            continue;
        }
        repair_disabled[row] = parse_i32(&fields[15]) == 0;
        consider(
            &mut candidates,
            Some(row),
            &fields[0],
            KIND_BASE,
            &fields[1],
            parse_i32(&fields[3]),
            parse_i32(&fields[4]),
            fields[2].trim().parse::<i32>().unwrap_or(-1),
            parse_i32(&fields[5]) & 0xff,
            true,
            false,
            None,
            0,
            fields.get(6).map(String::as_str).unwrap_or(""),
            "",
            Recruitment::default(),
            houses.as_ref(),
            &known_tags,
            &rules_kind,
            rules,
            &fly_types,
        );
    }

    candidates.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.order.cmp(&b.order)));

    let layer_aware = rules.is_some();
    let mut campaign_cells = HashSet::new();
    let occupied = match mode {
        Placement::Campaign => &mut campaign_cells,
        Placement::Skirmish(cells) => cells,
    };
    // Building footprints conflict with each other across the whole bib.
    // Ground traffic may share only the apron, in either placement order.
    let mut reserved_buildings = HashSet::new();
    let mut occupied_deck = HashSet::new();
    let mut bridge_units = Vec::new();
    let mut map_health = HashMap::new();
    req.map_repair_disabled.clear();
    let mut map_veterancy = Vec::new();
    let mut map_recruitment = Vec::new();
    let mut placements = Vec::with_capacity(candidates.len());
    let mut occupied_air: HashSet<(i32, i32)> = HashSet::new();
    let mut units: Vec<UnitDto> = Vec::new();
    let mut types: BTreeMap<String, String> = BTreeMap::new();
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    let mut object_tags: BTreeMap<String, String> = BTreeMap::new();
    let mut foundations: BTreeMap<String, [i32; 2]> = BTreeMap::new();
    let mut sleeping: Vec<u32> = Vec::new();
    let mut hunting = Vec::new();
    let mut guarding = Vec::new();
    let mut area_guarding = Vec::new();
    let mut sticky = Vec::new();
    let mut harvesting = Vec::new();
    let mut infantry_spots = Vec::new();
    // Spot infantry may share a cell up to INFANTRY_PER_CELL. High-deck
    // traffic is tracked apart from the ground / low-bridge layer.
    let mut ground_groups = HashMap::<(i32, i32), (u8, usize)>::new();
    let mut deck_groups = HashMap::<(i32, i32), (u8, usize)>::new();
    let mut facings: HashMap<u32, u8> = HashMap::new();
    let mut next_id: u32 = 1;

    for c in &candidates {
        let rules_mode = if layer_aware {
            if c.kind == KIND_BASE {
                MOBILITY_LAND
            } else {
                mobility_of_type(rules, &c.type_id, &fly_types)
            }
        } else {
            c.mobility
        };
        let is_air = layer_aware && rules_mode == MOBILITY_FLY && c.kind != KIND_BASE;
        let place_mode = if layer_aware { rules_mode } else { c.mobility };
        let (fw, fh) = if c.kind == KIND_BASE {
            resolve_foundation(rules, &c.type_id)
        } else {
            (1, 1)
        };

        let bib = c.kind == KIND_BASE
            && fw > 1
            && rules_section(rules, &c.type_id).is_some_and(rera21_match::rules::has_factory_bib);
        let anchor = (c.rx, c.ry);
        let mobile = !is_air && c.kind != KIND_BASE;
        let deck = decks
            .get(&anchor)
            .copied()
            .filter(|&high| mobile && place_mode != MOBILITY_WATER && (!high || c.on_bridge));
        let in_bounds = (0..width).contains(&c.rx) && (0..height).contains(&c.ry);
        let high_deck = deck == Some(true);
        let spot_infantry = !is_air
            && c.kind == KIND_INFANTRY
            && c.infantry_spot.is_some()
            && rules.is_some_and(|r| r.contains_key(&c.type_id));
        let groups = if high_deck {
            &deck_groups
        } else {
            &ground_groups
        };
        let shared = spot_infantry
            && groups.get(&anchor).is_some_and(|&(side, count)| {
                side == c.side && count < rera21_match::battle::OpeningBudget::INFANTRY_PER_CELL
            });
        // A skirmish has no scripted reinforcements to relocate. Invalid
        // rows must not materialize next to a start or in an unrelated cell.
        if !campaign && !in_bounds {
            continue;
        }
        // Zero-strength structures still consume a creation slot, but
        // neither reserve a footprint nor acquire a controllable id.
        let cell = if c.kind == KIND_BASE && c.health == 0 {
            None
        } else if shared {
            Some(anchor)
        } else if let Some(upper) = deck {
            let layer = if upper { &occupied_deck } else { &*occupied };
            (in_bounds && surface(c.rx, c.ry) != SURFACE_VOID && !layer.contains(&anchor))
                .then_some(anchor)
        } else if mobile
            && in_bounds
            && !occupied.contains(&anchor)
            && match surface(c.rx, c.ry) {
                SURFACE_LAND | SURFACE_WATER => true,
                SURFACE_BLOCKED if campaign && c.kind == KIND_TANK => {
                    rules_field(rules, &c.type_id, "Locomotor")
                        .is_some_and(rera21_match::rules::hover_locomotor)
                }
                _ => false,
            }
        {
            // A scenario may place a vehicle on a surface it cannot enter
            // by driving. Keep its authored position and lower traffic layer.
            Some(anchor)
        } else if !campaign {
            (is_air && !occupied_air.contains(&anchor) && surface(c.rx, c.ry) != SURFACE_VOID)
                .then_some(anchor)
        } else if c.kind == KIND_BASE {
            place_footprint(
                width,
                height,
                c.rx,
                c.ry,
                fw,
                fh,
                occupied,
                &reserved_buildings,
                bib,
                c.ignore_blocked,
                place_mode,
                &mut surface,
            )
        } else {
            let layer = if is_air { &occupied_air } else { &*occupied };
            place_at(
                width,
                height,
                c.rx,
                c.ry,
                layer,
                c.ignore_blocked,
                place_mode,
                &mut surface,
            )
        };
        let Some((px, py)) = cell else {
            if campaign && rules_kind.get(&c.type_id.to_ascii_lowercase()) == Some(&c.kind) {
                placements.push(MapObject {
                    section: c.section,
                    row: c.order,
                    placement: None,
                });
            }
            continue;
        };

        if deck.is_some() {
            bridge_units.push(next_id);
        }
        if high_deck {
            occupied_deck.insert((px, py));
        } else if is_air {
            occupied_air.insert((px, py));
        } else if c.kind == KIND_BASE {
            claim_cells(&mut reserved_buildings, px, py, fw, fh);
            claim_cells(occupied, px, py, fw - i32::from(bib), fh);
        } else {
            occupied.insert((px, py));
        }
        if spot_infantry {
            let groups = if high_deck {
                &mut deck_groups
            } else {
                &mut ground_groups
            };
            groups.entry((px, py)).or_insert((c.side, 0)).1 += 1;
        }

        let id = next_id;
        next_id = next_id.saturating_add(1);
        units.push(UnitDto {
            id,
            side: c.side,
            kind: c.kind,
            x: px,
            y: py,
            hp: rera21_match::battle::default_map_hp(c.kind, c.health),
            type_id: None,
            max_hp: None,
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        });
        placements.push(MapObject {
            section: c.section,
            row: c.order,
            placement: Some((id, c.facing)),
        });
        if c.kind == KIND_BASE && repair_disabled[c.order] {
            req.map_repair_disabled.push(id);
        }
        if campaign && c.recruitment != Recruitment::default() {
            map_recruitment.push((id, c.recruitment));
        }
        if (campaign && c.kind != KIND_BASE) || c.experience != 0 {
            map_veterancy.push((id, c.experience));
        }
        if c.health < 256 {
            map_health.insert(id, c.health);
        }
        let key = id.to_string();
        if !c.type_id.is_empty() {
            types.insert(key.clone(), c.type_id.clone());
        }
        if !c.owner.is_empty() {
            owners.insert(key.clone(), c.owner.clone());
        }
        if let Some(tag) = &c.tag {
            object_tags.insert(key.clone(), tag.clone());
        }
        if c.kind == KIND_BASE && (fw > 1 || fh > 1) {
            foundations.insert(key, [fw, fh]);
        }
        match c.mission {
            PlacedMission::Sleep => sleeping.push(id),
            PlacedMission::Hunt if matches!(c.side, SIDE_PLAYER | SIDE_ENEMY) => hunting.push(id),
            // Guard includes the idle mission of noncombatants. Hunt is
            // restricted separately because it assigns hostile targets.
            PlacedMission::Guard => guarding.push(id),
            PlacedMission::AreaGuard => area_guarding.push(id),
            PlacedMission::Sticky => sticky.push(id),
            PlacedMission::Harvest => harvesting.push(id),
            _ => {}
        }
        if let Some(spot) = c.infantry_spot {
            infantry_spots.push((id, spot));
        }
        // Only placed non-buildings keep map facing, keyed by final id.
        if c.kind != KIND_BASE {
            facings.insert(id, c.facing);
        }
    }

    if campaign && units.is_empty() {
        return Err("no valid units for campaign".into());
    }

    req.campaign = campaign;
    req.units = units;
    req.types = types;
    req.owners = owners;
    req.object_tags = object_tags;
    req.sleeping = sleeping;
    req.hunting = hunting;
    req.guarding = guarding;
    req.area_guarding = area_guarding;
    req.sticky = sticky;
    req.harvesting = harvesting;
    req.infantry_spots = infantry_spots;
    req.bridge_units = bridge_units;
    req.map_health = map_health;
    req.map_veterancy = map_veterancy;
    req.map_recruitment = map_recruitment;
    req.foundations = foundations;
    if campaign {
        req.skirmish_ai = false;
        if req.difficulty.trim().is_empty() {
            req.difficulty = "normal".into();
        }
        req.scenario = Some(filter_scenario_sections(ini_to_sections(map)));
    }
    Ok((facings, PlacementOrder(placements)))
}

#[derive(Clone)]
struct Candidate {
    side: u8,
    kind: u8,
    rx: i32,
    ry: i32,
    health: u16,
    experience: u32,
    type_id: String,
    owner: String,
    ignore_blocked: bool,
    on_bridge: bool,
    mobility: u8,
    priority: i32,
    section: u8,
    order: usize,
    tag: Option<String>,
    mission: PlacedMission,
    recruitment: Recruitment,
    infantry_spot: Option<u8>,
    /// Map-authored facing in `0..255` (raw field mod 256).
    facing: u8,
}

#[derive(Clone, Copy)]
enum PlacedMission {
    None,
    Sleep,
    Guard,
    AreaGuard,
    Sticky,
    Hunt,
    Harvest,
}

#[allow(clippy::too_many_arguments)]
fn consider(
    out: &mut Vec<Candidate>,
    structure_row: Option<usize>,
    owner: &str,
    kind: u8,
    type_id: &str,
    rx: i32,
    ry: i32,
    health_field: i32,
    facing: i32,
    ignore_blocked: bool,
    on_bridge: bool,
    infantry_spot: Option<u8>,
    experience: u32,
    tag_raw: &str,
    mission_raw: &str,
    recruitment: Recruitment,
    houses: Option<&(HashSet<String>, HashSet<String>)>,
    known_tags: &HashSet<String>,
    rules_kind: &HashMap<String, u8>,
    rules: Option<&Sections>,
    fly_types: &HashSet<String>,
) {
    let house = owner.trim();
    if house.is_empty() {
        return;
    }
    let house_key = house.to_ascii_lowercase();
    let side = if is_skip_house(&house_key) {
        if kind == KIND_BASE {
            return;
        }
        if kind != KIND_INFANTRY && kind != KIND_TANK {
            return;
        }
        let Some(&rk) = rules_kind.get(&type_id.trim().to_ascii_lowercase()) else {
            return;
        };
        if rk != kind {
            return;
        }
        SIDE_NEUTRAL
    } else {
        let Some((player_keys, allies)) = houses else {
            return;
        };
        match side_of_owner(house, player_keys, allies) {
            Some(s) => s,
            None => return,
        }
    };
    if health_field < 0 {
        return;
    }
    // Fly mobility from AircraftTypes / MovementZone=Fly in rules.
    let mobility = mobility_of_type(rules, type_id, fly_types);
    let ignore = ignore_blocked || mobility == MOBILITY_FLY;
    let priority = i32::from(side) * 10
        + if kind == KIND_BASE {
            0
        } else if kind == KIND_TANK {
            1
        } else {
            2
        };
    let seq = structure_row.unwrap_or(out.len());
    out.push(Candidate {
        side,
        kind,
        rx,
        ry,
        health: health_field.min(256) as u16,
        type_id: type_id.trim().to_string(),
        owner: house.to_string(),
        ignore_blocked: ignore,
        on_bridge,
        mobility,
        priority,
        section: match kind {
            KIND_INFANTRY => 2,
            KIND_BASE => STRUCTURE_SECTION,
            _ => u8::from(ignore_blocked),
        },
        order: seq,
        experience,
        tag: resolve_object_tag(tag_raw, known_tags),
        recruitment,
        mission: match mission_raw.trim() {
            v if is_sleep_or_harmless(v) => PlacedMission::Sleep,
            v if v.eq_ignore_ascii_case("hunt") => PlacedMission::Hunt,
            v if v.eq_ignore_ascii_case("guard") => PlacedMission::Guard,
            v if v.eq_ignore_ascii_case("area guard") => PlacedMission::AreaGuard,
            v if v.eq_ignore_ascii_case("sticky") => PlacedMission::Sticky,
            v if v.eq_ignore_ascii_case("harvest") => PlacedMission::Harvest,
            _ => PlacedMission::None,
        },
        facing: facing_byte(facing),
        infantry_spot,
    });
}

fn facing_byte(raw: i32) -> u8 {
    raw.rem_euclid(256) as u8
}

fn resolve_dims(req: &StartRequest, land: &Terrain, seeds: &[(i32, i32)]) -> (i32, i32) {
    if req.width > 0 && req.height > 0 {
        return (req.width, req.height);
    }
    let mut max_rx = 0i32;
    let mut max_ry = 0i32;
    for tile in &land.map.tiles {
        max_rx = max_rx.max(tile.rx);
        max_ry = max_ry.max(tile.ry);
    }
    for &(x, y) in land.map.waypoints.values() {
        max_rx = max_rx.max(x);
        max_ry = max_ry.max(y);
    }
    for &(x, y) in seeds {
        max_rx = max_rx.max(x);
        max_ry = max_ry.max(y);
    }
    if land.map.width > 0 {
        max_rx = max_rx.max((land.map.width as i32).saturating_sub(1));
    }
    if land.map.height > 0 {
        max_ry = max_ry.max((land.map.height as i32).saturating_sub(1));
    }
    (max_rx.saturating_add(1), max_ry.saturating_add(1))
}

fn collect_placement_seeds(map: &Ini) -> Vec<(i32, i32)> {
    let mut seeds = Vec::new();
    for value in section_values(map, "Infantry") {
        let fields = split_fields(value);
        if fields.len() <= 8 {
            continue;
        }
        seeds.push((parse_i32(&fields[3]), parse_i32(&fields[4])));
    }
    for value in section_values(map, "Units") {
        let fields = split_fields(value);
        if fields.len() <= 11 {
            continue;
        }
        seeds.push((parse_i32(&fields[3]), parse_i32(&fields[4])));
    }
    for value in section_values(map, "Aircraft") {
        let fields = split_fields(value);
        if fields.len() <= 5 {
            continue;
        }
        seeds.push((parse_i32(&fields[3]), parse_i32(&fields[4])));
    }
    for value in section_values(map, "Structures") {
        let fields = split_fields(value);
        if fields.len() <= 15 {
            continue;
        }
        seeds.push((parse_i32(&fields[3]), parse_i32(&fields[4])));
    }
    seeds
}

fn ini_to_sections(ini: &Ini) -> Sections {
    let mut out = Sections::new();
    for name in ini.names() {
        if let Some(entries) = ini.section(name) {
            out.insert(name.to_string(), entries.to_vec());
        }
    }
    out
}

fn filter_scenario_sections(sections: Sections) -> Sections {
    sections
        .into_iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            if lower.contains("pack") {
                return false;
            }
            if lower == "preview" || lower == "digest" {
                return false;
            }
            true
        })
        .collect()
}

fn section_get<'a>(ini: &'a Ini, section: &str, key: &str) -> Option<&'a str> {
    ini.get(section, key)
}

fn section_values<'a>(ini: &'a Ini, name: &str) -> Vec<&'a str> {
    match ini.section(name) {
        Some(entries) => entries
            .iter()
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
            .collect(),
        None => Vec::new(),
    }
}

fn section_map_fields(ini: &Ini, name: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(entries) = ini.section(name) {
        for (k, v) in entries {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn rules_section<'a>(rules: Option<&'a Sections>, name: &str) -> Option<&'a [(String, String)]> {
    let rules = rules?;
    if let Some(entries) = rules.get(name) {
        return Some(entries.as_slice());
    }
    let lower = name.to_ascii_lowercase();
    rules
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&lower))
        .map(|(_, v)| v.as_slice())
}

fn rules_field<'a>(rules: Option<&'a Sections>, section: &str, key: &str) -> Option<&'a str> {
    let entries = rules_section(rules, section)?;
    entries
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

fn rules_values(rules: Option<&Sections>, list: &str) -> Vec<String> {
    match rules_section(rules, list) {
        Some(entries) => entries
            .iter()
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect(),
        None => Vec::new(),
    }
}

fn recruitment(fields: &[String], group_col: usize, flags_col: usize) -> Recruitment {
    let allowed = |col: usize| fields.get(col).is_none_or(|raw| parse_i32(raw) != 0);
    Recruitment {
        group: fields.get(group_col).map_or(-1, |raw| parse_i32(raw)),
        scripted: allowed(flags_col),
        automatic: allowed(flags_col + 1),
    }
}

fn split_fields(value: &str) -> Vec<String> {
    value.split(',').map(|s| s.trim().to_string()).collect()
}

fn parse_i32(raw: &str) -> i32 {
    raw.trim().parse::<i32>().unwrap_or(0)
}

fn is_skip_house(key: &str) -> bool {
    key == "neutral" || key == "special" || key == "civilian"
}

fn flag_yes(raw: &str) -> bool {
    let v = raw.trim().to_ascii_lowercase();
    v == "yes" || v == "1" || v == "true" || v == "on"
}

fn eq_ignore(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn is_sleep_or_harmless(raw: &str) -> bool {
    let v = raw.trim().to_ascii_lowercase();
    v == "sleep" || v == "harmless"
}

fn resolve_player_keys(ini: &Ini, player_name: &str) -> HashSet<String> {
    let mut keys = HashSet::new();
    let house = player_name.trim();
    if !house.is_empty() {
        keys.insert(house.to_ascii_lowercase());
    }
    keys.insert("player".into());
    let fields = section_map_fields(ini, player_name);
    if let Some(country) = fields
        .get("Country")
        .or_else(|| fields.get("country"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        keys.insert(country.to_ascii_lowercase());
    }
    keys
}

fn resolve_allies(ini: &Ini, player_name: &str, player_keys: &HashSet<String>) -> HashSet<String> {
    let mut allied = HashSet::new();
    let fields = section_map_fields(ini, player_name);
    let raw = fields
        .get("Allies")
        .or_else(|| fields.get("allies"))
        .map(String::as_str)
        .unwrap_or("");
    for part in raw.split(',') {
        let name = part.trim();
        if name.is_empty() {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if player_keys.contains(&key) {
            continue;
        }
        allied.insert(key);
    }
    allied
}

fn side_of_owner(
    owner: &str,
    player_keys: &HashSet<String>,
    allies: &HashSet<String>,
) -> Option<u8> {
    let name = owner.trim();
    if name.is_empty() {
        return None;
    }
    let key = name.to_ascii_lowercase();
    if is_skip_house(&key) {
        return None;
    }
    if player_keys.contains(&key) {
        return Some(SIDE_PLAYER);
    }
    if allies.contains(&key) {
        return Some(SIDE_ALLY);
    }
    Some(SIDE_ENEMY)
}

pub(crate) fn known_tag_ids(ini: &Ini) -> HashSet<String> {
    let mut known = HashSet::new();
    if let Some(entries) = ini.section("Tags") {
        for (id, _) in entries {
            let id = id.trim();
            if !id.is_empty() {
                known.insert(id.to_ascii_lowercase());
            }
        }
    }
    known
}

pub(crate) fn resolve_object_tag(raw: &str, known: &HashSet<String>) -> Option<String> {
    let tag = raw.trim();
    if tag.is_empty() {
        return None;
    }
    if tag.eq_ignore_ascii_case("none") {
        return None;
    }
    if !known.contains(&tag.to_ascii_lowercase()) {
        return None;
    }
    Some(tag.to_string())
}

fn rules_kind_index(rules: Option<&Sections>) -> HashMap<String, u8> {
    let mut map = HashMap::new();
    let tables = [
        ("InfantryTypes", KIND_INFANTRY),
        ("VehicleTypes", KIND_TANK),
        ("AircraftTypes", KIND_TANK),
        ("BuildingTypes", KIND_BASE),
    ];
    for (list, kind) in tables {
        for value in rules_values(rules, list) {
            let key = value.to_ascii_lowercase();
            if !key.is_empty() {
                map.insert(key, kind);
            }
        }
    }
    map
}

fn fly_type_set(rules: Option<&Sections>) -> HashSet<String> {
    let mut set = HashSet::new();
    for value in rules_values(rules, "AircraftTypes") {
        let key = value.to_ascii_lowercase();
        if !key.is_empty() {
            set.insert(key);
        }
    }
    for list in ["InfantryTypes", "VehicleTypes", "BuildingTypes"] {
        for id in rules_values(rules, list) {
            let key = id.to_ascii_lowercase();
            if key.is_empty() || set.contains(&key) {
                continue;
            }
            let zone = rules_field(rules, &id, "MovementZone").unwrap_or("");
            if eq_ignore(zone.trim(), "Fly") {
                set.insert(key);
            }
        }
    }
    set
}

fn mobility_of_type(rules: Option<&Sections>, type_id: &str, fly_types: &HashSet<String>) -> u8 {
    let id = type_id.trim();
    if id.is_empty() {
        return MOBILITY_LAND;
    }
    let zone = rules_field(rules, id, "MovementZone")
        .unwrap_or("")
        .trim()
        .to_string();
    let speed_type = rules_field(rules, id, "SpeedType")
        .unwrap_or("")
        .trim()
        .to_string();
    let naval = flag_yes(rules_field(rules, id, "Naval").unwrap_or(""));
    let id_lower = id.to_ascii_lowercase();
    if fly_types.contains(&id_lower) {
        return MOBILITY_FLY;
    }
    if eq_ignore(&speed_type, "Hover")
        || eq_ignore(&zone, "Hover")
        || zone.to_ascii_lowercase().starts_with("amphibious")
    {
        return MOBILITY_AMPHIBIOUS;
    }
    if eq_ignore(&zone, "Water") || eq_ignore(&speed_type, "Float") || naval {
        return MOBILITY_WATER;
    }
    MOBILITY_LAND
}

fn resolve_foundation(rules: Option<&Sections>, type_id: &str) -> (i32, i32) {
    if let Some(raw) = rules_field(rules, type_id, "Foundation")
        && let Some(fh) = parse_foundation(raw)
    {
        return fh;
    }
    known_foundation(type_id)
}

fn parse_foundation(raw: &str) -> Option<(i32, i32)> {
    rera21_match::rules::parse_foundation_size(raw)
}

fn known_foundation(type_id: &str) -> (i32, i32) {
    match type_id.trim().to_ascii_uppercase().as_str() {
        "GACNST" | "NACNST" | "YACNST" => (4, 4),
        "GAPOWR" | "YAPOWR" => (2, 2),
        "NAPOWR" => (3, 2),
        "GAPILE" => (3, 2),
        "NAHAND" => (2, 2),
        "YABRCK" => (2, 3),
        "GAREFN" | "NAREFN" => (4, 3),
        "YAREFN" => (2, 2),
        "GAWEAP" | "NAWEAP" | "YAWEAP" => (5, 3),
        "GAYARD" | "NAYARD" | "YAYARD" => (4, 4),
        "GAAIRC" | "AMRADR" => (3, 2),
        "NARADR" => (2, 2),
        "GATECH" | "YATECH" => (3, 2),
        "NATECH" => (3, 3),
        "GADEPT" | "NADEPT" | "YADEPT" => (3, 3),
        "YAPSYT" => (3, 3),
        "NANRCT" => (4, 4),
        "YAGRND" => (3, 3),
        _ => (1, 1),
    }
}

fn claim_cells(occupied: &mut HashSet<(i32, i32)>, x: i32, y: i32, w: i32, h: i32) {
    for dy in 0..h {
        for dx in 0..w {
            occupied.insert((x + dx, y + dy));
        }
    }
}

fn cell_passable<F>(mode: u8, x: i32, y: i32, surface: &mut F) -> bool
where
    F: FnMut(i32, i32) -> u8,
{
    let s = surface(x, y);
    match mode {
        MOBILITY_FLY => s != SURFACE_VOID,
        MOBILITY_WATER => s == SURFACE_WATER,
        MOBILITY_AMPHIBIOUS => s == SURFACE_WATER || (s != SURFACE_VOID && s != SURFACE_BLOCKED),
        _ => s == SURFACE_LAND,
    }
}

#[allow(clippy::too_many_arguments)]
fn place_at<F>(
    width: i32,
    height: i32,
    rx: i32,
    ry: i32,
    occupied: &HashSet<(i32, i32)>,
    ignore_blocked: bool,
    mobility: u8,
    surface: &mut F,
) -> Option<(i32, i32)>
where
    F: FnMut(i32, i32) -> u8,
{
    let skip_terrain = ignore_blocked && mobility != MOBILITY_FLY;
    if (0..width).contains(&rx)
        && (0..height).contains(&ry)
        && !occupied.contains(&(rx, ry))
        && (skip_terrain || cell_passable(mobility, rx, ry, surface))
    {
        return Some((rx, ry));
    }
    collect_near(
        width,
        height,
        rx,
        ry,
        occupied,
        1,
        skip_terrain,
        mobility,
        surface,
    )
    .into_iter()
    .next()
}

#[allow(clippy::too_many_arguments)]
fn place_footprint<F>(
    width: i32,
    height: i32,
    rx: i32,
    ry: i32,
    fw: i32,
    fh: i32,
    occupied: &HashSet<(i32, i32)>,
    reserved_buildings: &HashSet<(i32, i32)>,
    bib: bool,
    ignore_blocked: bool,
    mobility: u8,
    surface: &mut F,
) -> Option<(i32, i32)>
where
    F: FnMut(i32, i32) -> u8,
{
    let skip_terrain = ignore_blocked && mobility != MOBILITY_FLY;
    let fits = |x: i32, y: i32, surface: &mut F| -> bool {
        for dy in 0..fh {
            for dx in 0..fw {
                let cx = x + dx;
                let cy = y + dy;
                if cx < 0 || cy < 0 || cx >= width || cy >= height {
                    return false;
                }
                if reserved_buildings.contains(&(cx, cy))
                    || (!(bib && dx == fw - 1) && occupied.contains(&(cx, cy)))
                {
                    return false;
                }
                if !skip_terrain && !cell_passable(mobility, cx, cy, surface) {
                    return false;
                }
            }
        }
        true
    };
    if fits(rx, ry, surface) {
        return Some((rx, ry));
    }
    let max_r = width.max(height);
    let mut found: Vec<(i32, i32, i32)> = Vec::new();
    for r in 0..=max_r {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx.abs() != r && dy.abs() != r && r != 0 {
                    continue;
                }
                let x = rx + dx;
                let y = ry + dy;
                if !fits(x, y, surface) {
                    continue;
                }
                found.push((x, y, dx.abs() + dy.abs()));
            }
        }
        if !found.is_empty() {
            break;
        }
    }
    found.sort_by(|a, b| a.2.cmp(&b.2).then(a.1.cmp(&b.1)).then(a.0.cmp(&b.0)));
    found.first().map(|&(x, y, _)| (x, y))
}

#[allow(clippy::too_many_arguments)]
fn collect_near<F>(
    width: i32,
    height: i32,
    ox: i32,
    oy: i32,
    occupied: &HashSet<(i32, i32)>,
    need: usize,
    ignore_blocked: bool,
    mobility: u8,
    surface: &mut F,
) -> Vec<(i32, i32)>
where
    F: FnMut(i32, i32) -> u8,
{
    let mut found: Vec<(i32, i32, i32)> = Vec::new();
    let max_r = width.max(height);
    for r in 0..=max_r {
        if found.len() >= need {
            break;
        }
        for dy in -r..=r {
            for dx in -r..=r {
                if dx.abs() != r && dy.abs() != r && r != 0 {
                    continue;
                }
                let x = ox + dx;
                let y = oy + dy;
                if x < 0 || y < 0 || x >= width || y >= height {
                    continue;
                }
                if occupied.contains(&(x, y)) {
                    continue;
                }
                if !ignore_blocked && !cell_passable(mobility, x, y, surface) {
                    continue;
                }
                found.push((x, y, dx.abs() + dy.abs()));
            }
        }
    }
    found.sort_by(|a, b| a.2.cmp(&b.2).then(a.1.cmp(&b.1)).then(a.0.cmp(&b.0)));
    found
        .into_iter()
        .take(need)
        .map(|(x, y, _)| (x, y))
        .collect()
}

#[cfg(test)]
mod tests;
