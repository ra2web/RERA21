//! Build the sixteen owner-colour entries of an indexed unit palette.

use super::{Art, HOUSE_COLORS, Ini, PLAYER_COLORS, Palette};
use rera21_match::battle::{BattleSession, UnitDto};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct Paint(pub(super) usize);

/// Keep gameplay ownership (e.g. an unpowered neutral pump) separate
/// from the palette shared by units of the same campaign house.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Owner {
    pub(super) side: u8,
    campaign: Option<Paint>,
}

impl From<u8> for Owner {
    fn from(side: u8) -> Self {
        Self {
            side,
            campaign: None,
        }
    }
}

impl Owner {
    /// An object that has the same palette for every owner.
    pub(super) fn fixed(side: u8, paint: Paint) -> Self {
        Self {
            side,
            campaign: Some(paint),
        }
    }

    pub(super) fn paint(self, art: &Art) -> Paint {
        self.campaign.unwrap_or_else(|| art.paint(self.side))
    }

    pub(super) fn sprite_key(self) -> usize {
        self.campaign
            .map_or(usize::from(self.side), |p| usize::from(u8::MAX) + 1 + p.0)
    }

    pub(super) fn tag_building(self, key: &mut String) {
        if let Some(p) = self.campaign {
            use std::fmt::Write;
            let _ = write!(key, "|house{}", p.0);
        }
    }
}

/// Colours of a campaign house, by its slot.
#[derive(Clone, Copy)]
pub(super) struct HousePaint {
    paint: Paint,
    /// Colour of beams and links, if the rules give a valid one.
    light: Option<[u8; 3]>,
    /// Unshaded colour for text, if the rules give a valid one.
    text: Option<[u8; 3]>,
}

/// Map-defined colours need not have a matching multiplayer slot.
#[derive(Clone, Copy)]
pub(super) struct LocalHouse {
    pub(super) paint: Paint,
    pub(super) light: [u8; 3],
    text: [u8; 3],
}

/// Resolved once per profile or battle. Seat numbers are also used in saves.
#[derive(Clone, Copy)]
pub(crate) struct SeatPalette(pub(crate) [[u8; 4]; HOUSE_COLORS.len()]);

impl Default for SeatPalette {
    fn default() -> Self {
        Self(PLAYER_COLORS.map(|[r, g, b]| [r, g, b, 255]))
    }
}

pub(super) fn seat_rgb(id: u8) -> [u8; 3] {
    PLAYER_COLORS
        .get(usize::from(id))
        .copied()
        .unwrap_or_else(|| {
            let [r, g, b, _] = crate::seat_color::rgba(id);
            [r, g, b]
        })
}
impl SeatPalette {
    pub(crate) fn color(&self, id: u8) -> [u8; 4] {
        self.0
            .get(usize::from(id))
            .copied()
            .unwrap_or_else(|| crate::seat_color::rgba(id))
    }
    pub(crate) fn message_ink(rules: &Ini, side: u8) -> [u8; 3] {
        let slot = match side {
            0 => 0,
            1 => 1,
            _ => 6,
        };
        rules
            .get("Colors", HOUSE_COLORS[slot])
            .and_then(message_rgb)
            .unwrap_or(PLAYER_COLORS[slot])
    }

    pub(crate) fn resolve(rules: &Ini) -> Self {
        let mut colors = Self::default();
        for (i, name) in HOUSE_COLORS.iter().enumerate() {
            if let Some(shades) = rules.get("Colors", name).and_then(ramp) {
                let [r, g, b] = shades[0];
                colors.0[i] = [r, g, b, 255];
            }
        }
        colors
    }
}

const NEUTRAL: usize = HOUSE_COLORS.len();
const OTHER: usize = NEUTRAL + 1;

impl Art {
    // Preserve the two fixed neutral/other ramps following the classic colors.
    pub(super) fn ensure_seat_palette(&mut self, id: u8) {
        let Some(base) = self.palette.as_ref() else {
            return;
        };
        if id as usize >= rera21_profiles::seats::COLOR_COUNT || (id as usize) < HOUSE_COLORS.len()
        {
            return;
        }
        while self.house_palettes.len() <= id as usize + 2 {
            let mut pal = base.clone();
            let rgb = seat_rgb((self.house_palettes.len() - 2) as u8);
            pal.colors[16..32].copy_from_slice(&fallback_ramp(base, rgb));
            self.house_palettes.push(pal);
        }
    }
    pub(crate) fn bind_campaign_colors(
        &mut self,
        map: &Ini,
        session: &BattleSession,
    ) -> Option<[u8; 4]> {
        self.bind_house_palettes(map, |name| session.campaign_house_slot(name));
        let paint = self.local_house?.paint;
        let [r, g, b] = self.house_palettes[paint.0].colors[16];
        Some([r, g, b, 255])
    }

    pub(super) fn bind_house_palettes(&mut self, map: &Ini, slot: impl Fn(&str) -> Option<u32>) {
        self.campaign_paints.clear();
        self.local_house = None;
        if self.palette.is_none() {
            return;
        }
        let player = map
            .get("Basic", "Player")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let named = map
            .section("Houses")
            .unwrap_or_default()
            .iter()
            .map(|(_, name)| name.trim());
        let extra = map.sections().filter_map(|(name, fields)| {
            fields
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("Country"))
                .then_some(name)
        });
        for name in player.into_iter().chain(named).chain(extra) {
            let local = player.is_some_and(|id| id.eq_ignore_ascii_case(name));
            let slot = slot(name).map(|id| id as usize);
            if slot.is_none() && !local {
                continue;
            }
            if slot.is_some_and(|i| self.campaign_paints.get(i).is_some_and(Option::is_some)) {
                continue;
            }
            let Some((hsv, shades)) = campaign_color(map, &self.rules, name) else {
                continue;
            };
            let (light, text) = (super::house_light(hsv), message_rgb(hsv));
            let Some(paint) = self.shades_paint(&shades) else {
                continue;
            };
            if local && let (Some(light), Some(text)) = (light, text) {
                self.local_house = Some(LocalHouse { paint, light, text });
            }
            let Some(slot) = slot else { continue };
            if self.campaign_paints.len() <= slot {
                self.campaign_paints.resize(slot + 1, None);
            }
            self.campaign_paints[slot] = Some(HousePaint { paint, light, text });
        }
    }

    /// The palette with these owner entries. Equal colours share one.
    fn shades_paint(&mut self, shades: &[[u8; 3]; 16]) -> Option<Paint> {
        let known = self
            .house_palettes
            .iter()
            .position(|p| p.colors[16..32] == *shades);
        if let Some(index) = known {
            return Some(Paint(index));
        }
        let mut palette = self.palette.clone()?;
        palette.colors[16..32].copy_from_slice(shades);
        self.house_palettes.push(palette);
        Some(Paint(self.house_palettes.len() - 1))
    }

    /// The palette for a colour that the rules name for an object. Without a
    /// valid name it is the first one in the list.
    pub(super) fn named_paint(&mut self, name: Option<&str>) -> Option<Paint> {
        let list = self.rules.section("Colors")?;
        let hsv = name
            .and_then(|name| self.rules.get("Colors", name.trim()))
            .or_else(|| list.first().map(|(_, hsv)| hsv.as_str()))?;
        let shades = ramp(hsv)?;
        self.shades_paint(&shades)
    }

    pub(crate) fn owner_for_slot(&self, side: u8, slot: Option<u32>) -> Owner {
        let campaign = slot
            .and_then(|s| self.house_paint(s))
            .map(|house| house.paint);
        Owner { side, campaign }
    }

    fn house_paint(&self, slot: u32) -> Option<HousePaint> {
        self.campaign_paints.get(slot as usize).copied().flatten()
    }

    /// Light of a beam or link in the colour of its owner. Several campaign
    /// houses can share a side, so the side alone does not decide it.
    pub(crate) fn owner_light(&mut self, side: u8, slot: Option<u32>) -> [u8; 3] {
        slot.and_then(|slot| self.house_paint(slot)?.light)
            .unwrap_or_else(|| self.side_light(side))
    }

    /// Text in the colour of one campaign house, whatever side it is on.
    pub(crate) fn house_text(&self, slot: u32) -> Option<[u8; 3]> {
        self.house_paint(slot)?.text
    }

    pub(crate) fn unit_owner(&self, session: Option<&BattleSession>, unit: &UnitDto) -> Owner {
        if self.campaign_paints.is_empty() {
            return unit.side.into();
        }
        let slot = session.and_then(|s| s.campaign_unit_house(unit.id));
        self.owner_for_slot(unit.side, slot)
    }

    /// A global message is addressed to the local viewer, regardless of
    /// who launched the strike. Its ink is the unshaded colour from the rules.
    pub(crate) fn message_color(&self) -> [u8; 3] {
        self.seat_text(0).unwrap_or(PLAYER_COLORS[0])
    }

    /// The same unshaded ink for any side that has a color of its own.
    pub(crate) fn seat_text(&self, side: u8) -> Option<[u8; 3]> {
        let seat = self.seat_colors.get(usize::from(side)).copied().flatten();
        if side == 0
            && seat.is_none()
            && let Some(house) = self.local_house
        {
            return Some(house.text);
        }
        let seat = usize::from(seat.or((side == 0).then_some(self.player_color))?);
        Some(
            HOUSE_COLORS
                .get(seat)
                .and_then(|key| self.rules.get("Colors", key))
                .and_then(message_rgb)
                .unwrap_or_else(|| seat_rgb(seat as u8)),
        )
    }

    /// Selection labels use the same unlit highlight as the owning house.
    pub(crate) fn group_color(
        &self,
        session: Option<&BattleSession>,
        unit: &UnitDto,
    ) -> Option<[u8; 4]> {
        let paint = self.unit_owner(session, unit).paint(self);
        let [r, g, b] = self.house_palettes.get(paint.0)?.colors[16];
        Some([r, g, b, 255])
    }

    pub(crate) fn campaign_dot(&self, session: &BattleSession, unit: &UnitDto) -> Option<[u8; 4]> {
        self.owner_dot(self.unit_owner(Some(session), unit))
    }

    /// Dot of a unit that passes for a member of another campaign house.
    pub(crate) fn house_dot(&self, side: u8, slot: Option<u32>) -> Option<[u8; 4]> {
        self.owner_dot(self.owner_for_slot(side, slot))
    }

    fn owner_dot(&self, owner: Owner) -> Option<[u8; 4]> {
        let [r, g, b] = self.house_palettes.get(owner.campaign?.0)?.colors[16];
        Some([r, g, b, 255])
    }

    pub(super) fn paint(&self, side: u8) -> Paint {
        let seat = self.seat_colors.get(usize::from(side)).copied().flatten();
        if side == 0
            && seat.is_none()
            && let Some(house) = self.local_house
        {
            return house.paint;
        }
        Paint(match seat {
            Some(color) if usize::from(color) >= HOUSE_COLORS.len() => usize::from(color) + 2,
            Some(color) => usize::from(color),
            None => match side {
                0 => usize::from(self.player_color) % HOUSE_COLORS.len(),
                1 => 1,
                3 => NEUTRAL,
                _ => OTHER,
            },
        })
    }
}

/// The scenario rules pass has already applied country overrides. A map
/// house without Country inherits the first registered country, even
/// when the house itself is named after another registered country.
fn campaign_color<'a>(map: &Ini, rules: &'a Ini, house: &str) -> Option<(&'a str, [[u8; 3]; 16])> {
    let lookup = |name: &str| {
        let hsv = rules.get("Colors", name.trim())?;
        Some((hsv, ramp(hsv)?))
    };
    if let Some(shades) = map.get(house, "Color").and_then(lookup) {
        return Some(shades);
    }
    let mut countries = rules
        .section("Countries")?
        .iter()
        .map(|(_, id)| id.trim())
        .filter(|id| !id.is_empty());
    let country = match map
        .get(house, "Country")
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        None => countries.next()?,
        Some(name) => countries.find(|id| {
            id.eq_ignore_ascii_case(name)
                || rules
                    .get(id, "Name")
                    .is_some_and(|alias| alias.trim().eq_ignore_ascii_case(name))
        })?,
    };
    rules.get(country, "Color").and_then(lookup)
}

/// Small-map colour of objects that belong to a country that never plays.
pub(crate) fn civilian_dot(rules: &Ini) -> Option<[u8; 4]> {
    let country = rules
        .section("Countries")?
        .iter()
        .map(|(_, id)| id.trim())
        .find(|id| {
            rules.get(id, "MultiplayPassive").is_some_and(|v| {
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "yes" | "true")
            })
        })?;
    let [r, g, b] = rules
        .get("Colors", rules.get(country, "Color")?.trim())
        .and_then(ramp)?[0];
    Some([r, g, b, 255])
}

fn fallback_ramp(base: &Palette, rgb: [u8; 3]) -> [[u8; 3]; 16] {
    std::array::from_fn(|i| {
        let [r, g, b, _] = base.rgba(16 + i as u8, Some(rgb));
        [r, g, b]
    })
}

/// Index the result of a VPL lookup just like a native SHP texel. Neither
/// the base palette nor the owner ramp needs to change while drawing.
pub(super) fn palettes(base: Option<&Palette>, rules: &Ini, neutral: [u8; 3]) -> Vec<Palette> {
    let Some(base) = base else { return Vec::new() };
    let make = |key: Option<&str>, fallback: [u8; 3]| {
        let mut palette = base.clone();
        let shades = key
            .and_then(|k| rules.get("Colors", k))
            .and_then(ramp)
            .unwrap_or_else(|| fallback_ramp(base, fallback));
        palette.colors[16..32].copy_from_slice(&shades);
        palette
    };
    let mut palettes = Vec::with_capacity(OTHER + 1);
    for (key, fallback) in HOUSE_COLORS.into_iter().zip(PLAYER_COLORS) {
        palettes.push(make(Some(key), fallback));
    }
    palettes.push(make(Some("LightGrey"), neutral));
    palettes.push(make(None, [164, 68, 212]));
    palettes
}

const TURN: usize = 8192;

/// Sample the curve at the nearest angular step, then truncate the component.
fn component(value: u8, phase: usize) -> u8 {
    let angle = std::f64::consts::TAU * phase as f64 / TURN as f64;
    (f64::from(value) * angle.sin()) as u8
}

fn phase(degree_thirds: usize) -> usize {
    (degree_thirds * TURN + 540) / 1080
}

/// The hue circle has six sectors and its endpoints both denote red.
/// Quantize saturation before applying the shade's value.
fn rgb(hue: u8, saturation: u8, value: u8) -> [u8; 3] {
    let hue = u32::from(hue) * 6;
    let sector = (hue / 255) % 6;
    let offset = hue % 255;
    let distance = if sector & 1 == 0 {
        255 - offset
    } else {
        offset
    };
    let scale = |loss: u32| ((255 - loss) * u32::from(value) / 255) as u8;
    let low = scale(u32::from(saturation));
    let middle = scale(distance * u32::from(saturation) / 255);
    match sector {
        0 => [value, middle, low],
        1 => [middle, value, low],
        2 => [low, value, middle],
        3 => [low, middle, value],
        4 => [middle, low, value],
        _ => [value, low, middle],
    }
}

fn components(hsv: &str) -> Option<[u8; 3]> {
    let mut fields = hsv.split(';').next()?.split(',').map(str::trim);
    let triple = [
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
    ];
    fields.next().is_none().then_some(triple)
}

pub(crate) fn message_rgb(hsv: &str) -> Option<[u8; 3]> {
    let [h, s, v] = components(hsv)?;
    Some(rgb(h, s, v))
}

/// Parse one INI `[Colors]` HSV triple. The returned array replaces
/// palette indices 16 through 31, in order from highlight to black.
pub(super) fn ramp(hsv: &str) -> Option<[[u8; 3]; 16]> {
    let [hue, saturation, value] = components(hsv)?;
    Some(std::array::from_fn(|shade| {
        // Saturation follows 50° to 90°. Value follows 70° to 0°,
        // with a brighter first entry at 7/32 of a turn.
        let sat = phase(150 + 8 * shade);
        let val = if shade == 0 {
            7 * TURN / 32
        } else {
            phase(14 * (15 - shade))
        };
        rgb(hue, component(saturation, sat), component(value, val))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_colors_follow_the_registered_country_and_named_house() {
        let rules = Ini::parse(
            b"[Countries]\n0=Americans\n1=Neutral\n[Americans]\nColor=Green\n\
              [Neutral]\nColor=Grey\n[Colors]\nGreen=104,241,195\nGrey=0,0,131\nIce=119,143,255\n",
        )
        .unwrap();
        let map = Ini::parse(
            b"[Houses]\n0=Americans\n1=Neutral\n2=Guest\n3=Other\n4=Custom\n\
              [Americans]\nColor=Green\n[Guest]\nCountry=Neutral\nColor=Unknown\n\
              [Other]\nCountry=Unknown\n[Custom]\nCountry=Neutral\nColor=iCe\n",
        )
        .unwrap();
        assert_eq!(
            campaign_color(&map, &rules, "Neutral").map(|(_, shades)| shades),
            ramp("104,241,195")
        );
        assert_eq!(
            campaign_color(&map, &rules, "Guest").map(|(_, shades)| shades),
            ramp("0,0,131")
        );
        assert_eq!(
            campaign_color(&map, &rules, "Custom").map(|(_, shades)| shades),
            ramp("119,143,255")
        );
        assert_eq!(
            campaign_color(&map, &rules, "Other").map(|(_, shades)| shades),
            None
        );
    }

    #[test]
    fn owners_only_replace_the_remap_band_and_rebind_by_seat() {
        let base = Palette {
            colors: [[24, 28, 32]; 256],
        };
        let rules = Ini::parse(b"[Colors]\nDarkGreen=104,241,195\nLightGrey=0,0,180\n").unwrap();
        let table = palettes(Some(&base), &rules, [240; 3]);
        let mut art = Art::bare_beams_host();
        let mut seats = [None; rera21_profiles::seats::SIDE_SLOTS];
        seats[4] = Some(2);
        art.set_seat_colors(seats);
        let owner = &table[art.paint(4).0];
        assert_eq!(owner.rgba(23, None), [14, 118, 61, 255]);
        assert_eq!(owner.colors[..16], base.colors[..16]);
        assert_eq!(owner.colors[32..], base.colors[32..]);
        assert_eq!(
            table[art.paint(3).0].colors[23],
            ramp("0,0,180").unwrap()[7]
        );
        art.set_player_color(2);
        assert_eq!(art.paint(0), art.paint(4));
        seats[4] = Some(1);
        art.set_seat_colors(seats);
        assert_ne!(art.paint(0), art.paint(4));
        assert_eq!(art.paint(1), art.paint(4));
    }

    #[test]
    fn seat_highlights_use_multiplayer_names_and_respect_rule_overrides() {
        let rules = Ini::parse(b"[Colors]\nGreen=104,241,195\nDarkGreen=81,200,210\nLightBlue=119,143,255\nDarkSky=131,200,230\n").unwrap();
        let base = Palette {
            colors: [[0; 3]; 256],
        };
        let table = palettes(Some(&base), &rules, [0; 3]);
        let seats = SeatPalette::resolve(&rules);
        for (seat, expected) in [(2, "81,200,210"), (6, "131,200,230")] {
            let ink = ramp(expected).unwrap()[0];
            assert_eq!(table[seat].colors[16], ink);
            assert_eq!(seats.0[seat][..3], ink);
        }
        let mut art = Art::bare_beams_host();
        art.rules = rules;
        art.house_palettes = table;
        art.palette = Some(base);
        let map = Ini::parse(
            b"[Basic]\nPlayer=BlueTeam\n[Other]\nColor=DarkGreen\n[BlueTeam]\nColor=Green\n",
        )
        .unwrap();
        art.bind_house_palettes(&map, |_| None);
        let explicit = art.house_palettes[art.paint(0).0].colors[16];
        assert_eq!(explicit, ramp("104,241,195").unwrap()[0]);
        assert_ne!(explicit, seats.0[2][..3]);
        assert_eq!(art.message_color(), rgb(104, 241, 195));
        assert_ne!(explicit, art.message_color());
        art.seat_colors[0] = Some(2);
        assert_eq!(art.message_color(), rgb(81, 200, 210));
        let custom = Ini::parse(b"[Colors]\nDarkGreen=0,0,100\n").unwrap();
        assert_eq!(
            SeatPalette::resolve(&custom).0[2][..3],
            ramp("0,0,100").unwrap()[0]
        );
    }

    #[test]
    fn campaign_preview_uses_the_same_country_as_the_registered_house() {
        let mut art = Art::bare_beams_host();
        art.rules = Ini::parse(b"[Countries]\n0=A\n1=B\n[A]\nColor=DarkBlue\n[B]\nColor=Custom\n[Colors]\nDarkBlue=160,240,200\nCustom=104,241,195 ; test\n").unwrap();
        art.palette = Some(Palette {
            colors: [[0; 3]; 256],
        });
        art.house_palettes = palettes(art.palette.as_ref(), &art.rules, [0; 3]);
        let blue = art.house_palettes[0].colors[16];
        let map = Ini::parse(b"[Basic]\nPlayer=Guest\n[Guest]\nCountry=B\n").unwrap();
        art.bind_house_palettes(&map, |name| (name == "Guest").then_some(3));
        let house = art.owner_for_slot(0, Some(3)).campaign.unwrap();
        assert_eq!(art.house_text(3), message_rgb("104,241,195"));
        assert_eq!(art.house_text(0), None);
        assert_eq!(art.paint(0), house);
        assert_eq!(art.house_palettes[house.0].colors[16], [53, 191, 115]);
        assert_eq!(
            art.owner_light(0, None),
            super::super::house_light("104,241,195").unwrap()
        );
        assert_eq!(art.house_palettes[0].colors[16], blue);
        art.bind_house_palettes(&Ini::default(), |_| None);
        assert_eq!(art.paint(0), Paint(0));
    }

    #[test]
    fn houses_on_one_side_keep_their_own_light_and_named_colors_have_no_owner() {
        let mut art = Art::bare_beams_host();
        art.rules = Ini::parse(
            b"[Colors]\nLightGold=25,255,255\nDarkGreen=104,241,195\nPurple=201,201,189\n",
        )
        .unwrap();
        art.palette = Some(Palette {
            colors: [[0; 3]; 256],
        });
        art.house_palettes = palettes(art.palette.as_ref(), &art.rules, [0; 3]);
        let map = Ini::parse(b"[Houses]\n0=A\n1=B\n[A]\nColor=DarkGreen\n[B]\nColor=Purple\n");
        art.bind_house_palettes(&map.unwrap(), |name| Some(if name == "A" { 1 } else { 2 }));
        let light = |hsv| super::super::house_light(hsv).unwrap();
        assert_eq!(art.owner_light(1, Some(1)), light("104,241,195"));
        assert_eq!(art.owner_light(1, Some(2)), light("201,201,189"));
        // An unknown house falls back to the colour of the side.
        assert_eq!(art.owner_light(1, Some(9)), art.owner_light(1, None));

        let shades = |art: &Art, paint: Paint| art.house_palettes[paint.0].colors[16];
        for (name, hsv) in [
            (Some("Purple"), "201,201,189"),
            (Some("Missing"), "25,255,255"),
            (None, "25,255,255"),
        ] {
            let paint = art.named_paint(name).unwrap();
            assert_eq!(shades(&art, paint), ramp(hsv).unwrap()[0], "{name:?}");
            assert_eq!(Owner::fixed(0, paint).paint(&art), paint);
        }
        let count = art.house_palettes.len();
        art.named_paint(None);
        assert_eq!(art.house_palettes.len(), count);
    }

    #[test]
    fn green_paint_matches_highlight_midtone_and_shadow() {
        let colors = ramp("104, 241, 195 ; green").unwrap();
        assert_eq!(colors[0], [53, 191, 115]);
        assert_eq!(colors[7], [14, 118, 61]);
        assert_eq!(colors[11], [4, 62, 30]);
        assert_eq!(colors[15], [0; 3]);
    }

    #[test]
    fn hue_and_saturation_survive_indexed_lighting() {
        // RGB565 components at light row 25 for palette entries 16 and 27.
        let displayed = |color: [u8; 3]| {
            let [r, g, b] = color.map(|c| (u32::from(c) * (25 * 4096 / 26)) >> 12);
            [r >> 3, g >> 2, b >> 3]
        };
        for (hsv, bright, dark) in [
            ("0,230,255", [30, 18, 9], [9, 2, 1]),
            ("25,230,255", [30, 43, 9], [9, 12, 1]),
            ("43,239,255", [29, 60, 8], [9, 19, 0]),
            ("104,241,195", [6, 45, 13], [0, 14, 3]),
            ("119,143,255", [17, 60, 27], [4, 19, 8]),
            ("201,201,189", [18, 17, 22], [5, 3, 7]),
            ("221,102,255", [30, 41, 28], [9, 11, 8]),
        ] {
            let colors = ramp(hsv).unwrap();
            assert_eq!(displayed(colors[0]), bright, "{hsv}");
            assert_eq!(displayed(colors[11]), dark, "{hsv}");
        }
    }

    #[test]
    fn hue_wraps_and_neutral_shades_have_no_chroma() {
        assert_eq!(ramp("255,230,255"), ramp("0,230,255"));
        for [r, g, b] in ramp("84,0,240").unwrap() {
            assert_eq!([r, g], [b, b]);
        }
        assert_eq!(ramp("45,179,0"), Some([[0; 3]; 16]));
    }

    #[test]
    fn invalid_components_do_not_replace_palette_entries() {
        for input in ["", "100,127", "30,,22", "-1,0,1", "0,256,0", "0,0,1,2"] {
            assert_eq!(ramp(input), None);
        }
    }
}
