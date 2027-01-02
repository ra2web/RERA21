//! Resource library for native directories and browser-selected files.
//!
//! Each layer checks loose files before its own archive hits. MIX indexes use
//! [`rera21_assets::archive::Archive`] with bounded header reads only — packages
//! are never loaded whole into memory.

#[cfg(any(target_arch = "wasm32", test))]
mod browser;
mod classify;
mod layers;
mod player;

#[cfg(target_arch = "wasm32")]
use browser::BrowserReader as File;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{BrowserReader, read_file_range};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use classify::asset_name;
pub(crate) use classify::is_setting;
use rera21_assets::archive::Archive;
use rera21_assets::ini::Ini;
use rera21_profiles::classic::is_md_pack;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;

const HEADER_PREFIX: usize = 787_000;
pub(crate) const MAX_BYTES: usize = 1 << 30;
pub(crate) const MAX_LOGICAL_PATH: usize = 2048;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_DEPTH: usize = 6;
pub(crate) const MAX_ENTRIES: usize = 10_000;
pub(crate) const MAX_READ: usize = 64 * 1024 * 1024;
const MAX_CAMPAIGN_JSON: usize = 1024 * 1024;
const MAX_CAMPAIGN_ENTRIES: usize = 4096;

const LOOSE_EXT: &[&str] = &[
    "map", "mpr", "yrm", "ini", "pal", "shp", "sha", "vxl", "hva", "tem", "sno", "urb", "ubn",
    "lun", "des", "tmp", "pcx", "csf", "fnt", "idx", "bag", "wav", "pkt", "bik",
];

const RA2_NESTED: &[&str] = &[
    "audio.mix",
    "speech.mix",
    "cache.mix",
    "load.mix",
    "local.mix",
    "neutral.mix",
    "conquer.mix",
    "generic.mix",
    "isogen.mix",
    "cameo.mix",
];

// Unlike tile sets, the short theater archives can contain the same
// unqualified sprite names in every theater.
const THEATER_SPRITES: &[(&str, &str)] = &[
    ("temperate", "tem.mix"),
    ("snow", "sno.mix"),
    ("urban", "urb.mix"),
    ("newurban", "ubn.mix"),
    ("desert", "des.mix"),
    ("lunar", "lun.mix"),
];

const TERRAIN_NESTED_RA2: &[&str] = &[
    "isotemp.mix",
    "temperat.mix",
    "isosnow.mix",
    "snow.mix",
    "isourb.mix",
    "urban.mix",
];

const TERRAIN_NESTED_YURI: &[&str] = &[
    "isotemmd.mix",
    "isosnomd.mix",
    "snowmd.mix",
    "isourbmd.mix",
    "isoubnmd.mix",
    "isoubn.mix",
    "urbann.mix",
    "isodesmd.mix",
    "isodes.mix",
    "desert.mix",
    "isolunmd.mix",
    "isolun.mix",
    "lunar.mix",
    "isotemp.mix",
    "temperat.mix",
    "isosnow.mix",
    "snow.mix",
    "isourb.mix",
    "urban.mix",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ProfileId {
    Ra2,
    Yuri,
}

impl ProfileId {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "ra2" => Some(Self::Ra2),
            "yuri" => Some(Self::Yuri),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Ra2 => "ra2",
            Self::Yuri => "yuri",
        }
    }

    pub(crate) fn animation_section(self) -> &'static str {
        rera21_match::rules::animation_section(self == Self::Ra2)
    }

    pub(crate) fn required(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => rera21_profiles::classic::RA2.module.required_local_archives,
            Self::Yuri => {
                rera21_profiles::classic::YURI
                    .module
                    .required_local_archives
            }
        }
    }

    /// Only archives with readable indexes in the selected installation
    /// count as a complete set. Loose add-ons cannot satisfy a dependency.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn complete_in(self, root: &Path) -> bool {
        use rera21_assets::install;
        let names = self.required();
        install::layout(root, names)
            .and_then(|(game, _)| install::check_directory(&game, names))
            .is_ok()
    }

    pub(crate) fn campaign_archives(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &["maps01.mix", "maps02.mix"],
            Self::Yuri => &["mapsmd03.mix"],
        }
    }

    pub(crate) const MOVIE_PACKS: &'static [&'static str] = rera21_profiles::classic::MOVIE_PACKS;

    fn subtitle_file(self) -> &'static str {
        match self {
            Self::Ra2 => "subtitle.txt",
            Self::Yuri => "subtitlemd.txt",
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn optional_import_files(self, include_base: bool) -> Vec<&'static str> {
        const YURI_PATCH: &str = "expandmd01.mix";
        let base = if include_base { self.base() } else { &[] };
        base.iter()
            .chain(self.campaign_archives())
            .chain(Self::MOVIE_PACKS.iter().filter(|name| match self {
                Self::Ra2 => !is_md_pack(name),
                Self::Yuri => include_base || is_md_pack(name),
            }))
            .copied()
            .chain((self == Self::Yuri).then_some(YURI_PATCH))
            .chain(std::iter::once(self.subtitle_file()))
            .chain((!base.is_empty()).then_some(Self::Ra2.subtitle_file()))
            .collect()
    }

    fn prefer(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &[],
            Self::Yuri => rera21_profiles::classic::YURI.module.prefer_local_archives,
        }
    }

    fn nested_prefer(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &[],
            Self::Yuri => &["localmd.mix", "loadmd.mix"],
        }
    }

    pub(crate) fn base(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &[],
            Self::Yuri => Self::Ra2.required(),
        }
    }

    pub(crate) fn runtime_archives(self) -> Vec<&'static str> {
        self.required().iter().chain(self.base()).copied().collect()
    }

    fn extras(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &[],
            Self::Yuri => &[
                "ui.mix",
                "ini.mix",
                "build-gen.mix",
                "anims.mix",
                "vxl.mix",
                "strings.mix",
                "cameo.mix",
                "isotemmd.mix",
                "isotemp.mix",
                "temperat.mix",
                "tem.mix",
            ],
        }
    }

    fn terrain_nested(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => TERRAIN_NESTED_RA2,
            Self::Yuri => TERRAIN_NESTED_YURI,
        }
    }

    fn nested_for(self, pack: &str) -> &'static [&'static str] {
        match (self, pack) {
            (Self::Ra2, "language.mix" | "ra2.mix") => RA2_NESTED,
            (Self::Yuri, "langmd.mix") => &["audiomd.mix", "speecmd.mix", "speechmd.mix"],
            (Self::Yuri, "ra2md.mix") => &[
                "cachemd.mix",
                "ntrlmd.mix",
                "conqmd.mix",
                "genermd.mix",
                "isogenmd.mix",
                "cameomd.mix",
            ],
            (Self::Yuri, "language.mix" | "ra2.mix") => RA2_NESTED,
            _ => &[],
        }
    }

    fn allow_md(self) -> bool {
        matches!(self, Self::Yuri)
    }

    fn map_exts(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &["map", "mpr"],
            Self::Yuri => &["map", "mpr", "yrm"],
        }
    }

    /// Base-pack skirmish catalog: one pkt per profile (never cross-read).
    fn missions_pkt(self) -> &'static str {
        match self {
            Self::Ra2 => "missions.pkt",
            Self::Yuri => "missionsmd.pkt",
        }
    }

    /// Catalog INIs for `maps()`: mpmaps(md)/multimd per card, plus mission* for campaign.
    fn map_catalog_inis(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &["mpmaps.ini", "multimd.ini", "mission.ini"],
            Self::Yuri => &[
                "mpmapsmd.ini",
                "mpmaps.ini",
                "multimd.ini",
                "missionmd.ini",
                "mission.ini",
            ],
        }
    }

    /// Rules INI load order: RA2 prefers classic, Yuri prefers md; missing falls through.
    fn rules_ini_names(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &["rules.ini", "rulesmd.ini"],
            Self::Yuri => &["rulesmd.ini", "rules.ini"],
        }
    }

    /// Art INI load order: same classic/md priority as rules.
    fn art_ini_names(self) -> &'static [&'static str] {
        match self {
            Self::Ra2 => &["art.ini", "artmd.ini"],
            Self::Yuri => &["artmd.ini", "art.ini"],
        }
    }

    /// Cue 55 / radar-event edition follows the open profile, not which INI files exist.
    fn uses_yuri_radar_events(self) -> bool {
        matches!(self, Self::Yuri)
    }
}

/// Authorized campaign map metadata from `campaign.json` (CRC checked on read).
#[derive(Clone, Debug)]
struct CampaignMeta {
    size: u64,
    crc32: u32,
}

#[derive(Debug)]
struct DiskFile {
    path: PathBuf,
    size: u64,
}

#[derive(Debug)]
struct Source {
    path: PathBuf,
}

/// Each layer owns its archive IDs. A hit in one layer never resolves to a
/// different layer's source, even when both supply the same MIX filename.
#[derive(Debug)]
pub struct Library {
    pub(crate) movie_audio: Option<crate::audio::MoviePort>,
    subtitles: std::sync::OnceLock<Option<String>>,
    player_name: std::sync::OnceLock<String>,
    #[cfg(not(target_arch = "wasm32"))]
    digest: std::sync::OnceLock<[u8; 32]>,
    base: Layer,
    overlays: Vec<Layer>,
}

#[derive(Debug)]
struct Layer {
    archive: Archive,
    sources: Vec<Source>,
    aliases: HashMap<String, String>,
    by_name: HashMap<String, DiskFile>,
    mounted: HashSet<String>,
    profile: ProfileId,
    supplies_audio_bank: bool,
    /// Logical path → expected size/crc/archive for authorized campaign maps.
    campaign_meta: HashMap<String, CampaignMeta>,
    /// Full logical paths from player-authorized `campaign.json`.
    campaign_maps: Vec<String>,
}

fn action_lines_enabled(options: &Ini) -> bool {
    let raw = options
        .get("Options", "UnitActionLines")
        .unwrap_or("")
        .trim();
    !(raw.eq_ignore_ascii_case("no") || raw.eq_ignore_ascii_case("false") || raw == "0")
}

#[test]
fn hidden_markers_distinguish_missing_settings_from_explicit_opt_out() {
    for (value, expected) in [
        ("", None),
        ("invalid", None),
        ("0", Some(false)),
        ("No", Some(false)),
        ("Off", Some(false)),
        ("false", Some(false)),
        ("1", Some(true)),
        ("YES", Some(true)),
    ] {
        let text = format!("[Options]\nShowHidden={value}\n");
        let ini = Ini::parse(text.as_bytes()).unwrap();
        assert_eq!(Library::show_hidden_setting(&ini), expected);
    }
    let other = Ini::parse(b"[Options]\nScrollRate=3\n[Other]\nShowHidden=no").unwrap();
    assert_eq!(Library::show_hidden_setting(&other), None);
}

#[test]
fn unit_action_lines_default_to_visible_and_accept_profile_overrides() {
    for (value, visible) in [
        ("No", false),
        ("FALSE", false),
        ("0", false),
        ("Yes", true),
        ("", true),
        ("unknown", true),
    ] {
        let text = format!("[Options]\nUnitActionLines={value}\n");
        assert_eq!(
            action_lines_enabled(&Ini::parse(text.as_bytes()).unwrap()),
            visible
        );
    }
    assert!(action_lines_enabled(
        &Ini::parse(b"[Other]\nUnitActionLines=no\n").unwrap()
    ));
}

impl Library {
    /// Unmounted shell used only while choosing data. No filesystem access.
    pub(crate) fn empty(profile: ProfileId) -> Self {
        Self {
            movie_audio: None,
            subtitles: Default::default(),
            player_name: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            digest: Default::default(),
            base: Layer::empty(profile),
            overlays: Vec::new(),
        }
    }

    /// Validate and mount the selected game independently of any add-ons.
    pub fn open(roots: &[PathBuf], profile: &str) -> Result<Self, String> {
        let profile =
            ProfileId::parse(profile).ok_or_else(|| format!("unknown profile: {profile}"))?;
        Ok(Self {
            base: Layer::open_base(roots, profile)?,
            ..Self::empty(profile)
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_with_mod(
        roots: &[PathBuf],
        profile: &str,
        mod_root: &Path,
    ) -> Result<Self, String> {
        let canonical_mod = fs::canonicalize(mod_root).map_err(|e| e.to_string())?;
        for root in roots {
            let base = fs::canonicalize(root).map_err(|e| e.to_string())?;
            if base.starts_with(&canonical_mod) || canonical_mod.starts_with(base) {
                return Err("请为 MOD 和基础资源选择独立目录。 / Use separate folders for the mod and base game.".into());
            }
        }
        let mut lib = Self::open(roots, profile)?;
        lib.overlays.push(Layer::open_mod(mod_root, lib.profile())?);
        Ok(lib)
    }

    fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.overlays.iter().chain(std::iter::once(&self.base))
    }

    pub fn select_theater(&mut self, theater: &str) -> Result<(), String> {
        let selected = THEATER_SPRITES
            .iter()
            .find_map(|&(key, file)| key.eq_ignore_ascii_case(theater.trim()).then_some(file));
        for layer in self
            .overlays
            .iter_mut()
            .chain(std::iter::once(&mut self.base))
        {
            layer.set_sprite_archive(selected)?;
        }
        Ok(())
    }

    /// Reuse existing indexes, preserving the layer order across side changes.
    pub fn select_side(&mut self, faction: u8) -> Result<(), String> {
        self.base.select_base_side(faction)?;
        for layer in &mut self.overlays {
            layer.select_mod_side(faction)?;
        }
        Ok(())
    }

    /// Rules INI priority for this library's profile (RA2: classic first; Yuri: md first).
    pub fn rules_ini_names(&self) -> &'static [&'static str] {
        self.base.profile.rules_ini_names()
    }

    /// Art INI priority for this library's profile (RA2: classic first; Yuri: md first).
    pub fn art_ini_names(&self) -> &'static [&'static str] {
        self.base.profile.art_ini_names()
    }

    pub(crate) fn profile(&self) -> ProfileId {
        self.base.profile
    }

    pub(crate) fn uses_building_drop_for_unfold(&self) -> bool {
        self.base.profile == ProfileId::Ra2
    }

    /// Whether HUD radar cues use Yuri zero-based Action 55 indexing.
    ///
    /// Bound to the open profile only — presence of `rulesmd.ini` must not decide this.
    pub fn uses_yuri_radar_events(&self) -> bool {
        self.base.profile.uses_yuri_radar_events()
    }

    #[cfg(target_arch = "wasm32")]
    fn settings_directory() -> std::io::Result<PathBuf> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn settings_directory() -> std::io::Result<PathBuf> {
        crate::settings::directory().ok_or_else(|| std::io::Error::other("Missing settings folder"))
    }

    // Store per-profile overrides outside the mounted game data. A missing
    // override inherits the player's existing [Options] ShowHidden setting.
    fn hidden_path(&self) -> std::io::Result<PathBuf> {
        Ok(Self::settings_directory()?.join(match self.base.profile {
            ProfileId::Ra2 => "show-hidden.ini",
            ProfileId::Yuri => "show-hidden-md.ini",
        }))
    }

    pub(crate) fn hidden_preference(&self) -> Option<bool> {
        let data = std::fs::read(self.hidden_path().ok()?).ok()?;
        let ini = Ini::parse(&data).ok()?;
        Self::show_hidden_setting(&ini)
    }

    pub(crate) fn show_hidden_setting(ini: &Ini) -> Option<bool> {
        match ini
            .get("Options", "ShowHidden")?
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "yes" | "true" | "on" | "1" => Some(true),
            "no" | "false" | "off" | "0" => Some(false),
            _ => None,
        }
    }

    pub(crate) fn save_hidden_preference(&self, enabled: bool) -> std::io::Result<()> {
        let path = self.hidden_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let value = if enabled { "yes" } else { "no" };
        std::fs::write(&temp, format!("[Options]\nShowHidden={value}\n"))?;
        std::fs::rename(temp, path)
    }

    pub(crate) fn keyboard_file(&self) -> &'static str {
        match self.base.profile {
            ProfileId::Ra2 => "keyboard.ini",
            ProfileId::Yuri => "keyboardmd.ini",
        }
    }

    fn settings_file(&self) -> &'static str {
        match self.base.profile {
            ProfileId::Ra2 => "ra2.ini",
            ProfileId::Yuri => "ra2md.ini",
        }
    }

    /// The active profile determines the settings file, even in mixed asset roots.
    pub(crate) fn profile_settings(&self) -> Option<Ini> {
        self.read(self.settings_file())
            .ok()
            .and_then(|data| Ini::parse(&data).ok())
    }

    pub(crate) fn unit_action_lines(&self) -> bool {
        self.profile_settings()
            .is_none_or(|ini| action_lines_enabled(&ini))
    }

    /// Resolve one asset across all layers. A found but unreadable override
    /// must fail the read rather than quietly substituting the stock asset.
    pub fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        #[cfg(not(target_arch = "wasm32"))]
        if crate::map_store::is_managed(name) {
            return crate::map_store::read(self.profile(), name);
        }
        let key =
            normalize_logical_path(name).ok_or_else(|| format!("invalid asset name: {name}"))?;
        let hit = self
            .resolve(&key)
            .ok_or_else(|| format!("asset not found: {name}"))?;
        let bytes = read_file_range(hit.path, hit.offset, hit.len)?;
        if let Some(expected) = hit.campaign {
            if bytes.len() as u64 != expected.size {
                return Err(format!(
                    "campaign map size mismatch: {key} declared {} got {}",
                    expected.size,
                    bytes.len()
                ));
            }
            let actual = crc32_ieee(&bytes);
            if actual != expected.crc32 {
                return Err(format!(
                    "campaign map crc32 mismatch: {key} declared {} got {actual}",
                    expected.crc32
                ));
            }
        }
        Ok(bytes)
    }

    /// Read just the fixed prefix of a sprite and the size of its source entry.
    pub(crate) fn sprite_header(&self, name: &str) -> Option<([u8; 8], usize)> {
        let key = normalize_logical_path(name)?;
        let hit = self.resolve(&key)?;
        if hit.campaign.is_some() {
            let bytes = self.read(name).ok()?;
            return Some((bytes.get(..8)?.try_into().ok()?, bytes.len()));
        }
        let len = usize::try_from(hit.len).ok()?;
        if !(8..=MAX_READ.min(MAX_BYTES)).contains(&len) {
            return None;
        }
        let bytes = read_file_range(hit.path, hit.offset, 8).ok()?;
        Some((bytes.try_into().ok()?, len))
    }

    /// A direct sample in an overlay, even in a MIX, beats a base sound bank.
    pub(crate) fn loose_sample(&self, normalized: &str) -> bool {
        for layer in &self.overlays {
            if layer.file(normalized).is_some()
                || layer
                    .archive
                    .region(rera21_assets::mix::hash_filename(normalized))
                    .is_some()
            {
                return true;
            }
            if layer.supplies_audio_bank {
                return false;
            }
        }
        self.base.by_name.contains_key(normalized)
    }

    /// Both campaigns reuse film names. Resolve one table per library, never
    /// a different game's section when a translation is incomplete.
    pub(crate) fn movie_subtitles(&self) -> Option<&str> {
        self.subtitles
            .get_or_init(|| {
                let bytes = self.read_subtitle_table()?;
                let data = bytes.strip_prefix(&[0xff, 0xfe])?;
                let (units, tail) = data.as_chunks::<2>();
                if !tail.is_empty() {
                    return None;
                }
                Some(
                    char::decode_utf16(units.iter().copied().map(u16::from_le_bytes))
                        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect(),
                )
            })
            .as_deref()
    }

    fn read_subtitle_table(&self) -> Option<Vec<u8>> {
        use rera21_assets::mix::MAX_SUBTITLE_BYTES;
        if let Some(hit) = self.resolve(self.profile().subtitle_file()) {
            if hit.len > MAX_SUBTITLE_BYTES {
                return None;
            }
            return read_file_range(hit.path, hit.offset, hit.len).ok();
        }
        if self.profile() != ProfileId::Ra2 {
            return None;
        }
        // Some combined translations put the base game's table in the
        // expansion language archive. Expose just that record, never mount it.
        let pack = self.base.file("langmd.mix")?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            rera21_assets::install::read_ra2_subtitles(&pack.path)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let prefix =
                read_file_range(&pack.path, 0, pack.size.min(HEADER_PREFIX as u64)).ok()?;
            let entry = rera21_assets::mix::ra2_subtitle_entry(&prefix, pack.size as usize)?;
            read_file_range(&pack.path, entry.offset as u64, entry.len as u64).ok()
        }
    }

    pub(crate) fn movie_region(&self, name: &str) -> Result<MovieRegion, String> {
        let key = normalize_logical_path(name).ok_or("invalid movie name")?;
        let hit = self
            .resolve(&key)
            .ok_or_else(|| format!("missing movie {name}"))?;
        // A shared install can expose base discs through generic asset reads.
        // They cannot stand in for an absent expansion cutscene.
        if self.profile() == ProfileId::Yuri
            && ProfileId::MOVIE_PACKS.iter().any(|pack| {
                !is_md_pack(pack) && self.base.file(pack).is_some_and(|f| f.path == hit.path)
            })
        {
            return Err(format!("missing expansion movie {name}"));
        }
        if hit.campaign.is_some() || hit.len > MAX_BYTES as u64 {
            return Err("invalid movie entry".into());
        }
        Ok(MovieRegion {
            path: hit.path.to_owned(),
            offset: hit.offset,
            len: hit.len,
        })
    }

    pub(crate) fn audio_region(&self, name: &str) -> Option<(PathBuf, u64, u64)> {
        let key = normalize_logical_path(name)?;
        let hit = self.resolve(&key)?;
        Some((hit.path.to_owned(), hit.offset, hit.len))
    }

    pub(crate) fn mod_active(&self) -> bool {
        !self.overlays.is_empty()
    }

    pub fn has(&self, name: &str) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if crate::map_store::is_managed(name) {
            return crate::map_store::directory(self.profile())
                .is_ok_and(|dir| dir.join(name).is_file());
        }
        normalize_logical_path(name).is_some_and(|key| self.resolve(&key).is_some())
    }

    /// Loose maps plus catalog enumeration with existence checks.
    ///
    /// Catalogs: profile `missions*.pkt` [MultiMaps], then mpmaps/mission INIs,
    /// plus authorized `campaign.json` full logical paths.
    pub fn maps(&self) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        let exts = self.base.profile.map_exts();

        for layer in self.layers() {
            for name in layer.by_name.keys() {
                if is_map_name(name, exts) {
                    out.insert(name.clone());
                }
            }
            out.extend(layer.campaign_maps.iter().cloned());
        }

        self.collect_maps_from_ini(self.base.profile.missions_pkt(), exts, &mut out);

        for ini_name in self.base.profile.map_catalog_inis() {
            self.collect_maps_from_ini(ini_name, exts, &mut out);
        }

        out.into_iter().collect()
    }

    fn collect_maps_from_ini(&self, ini_name: &str, exts: &[&str], out: &mut BTreeSet<String>) {
        if !self.has(ini_name) {
            return;
        }
        let Ok(bytes) = self.read(ini_name) else {
            return;
        };
        let Ok(ini) = Ini::parse(&bytes) else {
            return;
        };

        if let Some(pairs) = ini.section("MultiMaps") {
            for (key, value) in pairs {
                if !key.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let stem = value.trim();
                if !is_valid_multimap_stem(stem) {
                    continue;
                }
                if let Some(path) = resolve_map_stem(self, stem, exts) {
                    out.insert(path);
                }
            }
        }

        for section in ini.names() {
            let sec = section.to_ascii_lowercase();
            if is_map_name(&sec, exts) && self.has(&sec) {
                out.insert(sec);
            }
            if let Some(pairs) = ini.section(section) {
                for (key, value) in pairs {
                    let candidates = map_value_candidates(key, value);
                    for raw in candidates {
                        if let Some(path) = normalize_map_candidate(self, raw, exts) {
                            out.insert(path);
                        }
                    }
                }
            }
        }
    }
}

impl Layer {
    fn empty(profile: ProfileId) -> Self {
        Self {
            profile,
            supplies_audio_bank: false,
            archive: Archive::default(),
            sources: Vec::new(),
            aliases: HashMap::new(),
            by_name: HashMap::new(),
            mounted: HashSet::new(),
            campaign_meta: HashMap::new(),
            campaign_maps: Vec::new(),
        }
    }

    fn open_base(roots: &[PathBuf], profile: ProfileId) -> Result<Self, String> {
        if roots.is_empty() {
            return Err("no resource roots".into());
        }
        let mut lib = Self::empty(profile);
        #[cfg(target_arch = "wasm32")]
        {
            lib.by_name = browser::index(roots, crate::host_files()?)?;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mut limits = WalkLimits::default();
        #[cfg(not(target_arch = "wasm32"))]
        for (index, root) in roots.iter().enumerate() {
            let paired = index == 1
                && profile == ProfileId::Yuri
                && has_packs(&lib.by_name, profile.required())
                && (!has_packs(&lib.by_name, profile.base())
                    || !ProfileId::Ra2.complete_in(&roots[0]));
            if paired {
                // A partial or broken copy beside the expansion must not override pieces
                // of the complete base game selected as its second root.
                let mut base = HashMap::new();
                walk_root(root, profile, profile.base(), &mut base, &mut limits)?;
                if has_packs(&base, profile.base()) {
                    for &name in profile.base() {
                        lib.by_name.remove(name);
                    }
                }
                for (name, file) in base {
                    lib.by_name.entry(name).or_insert(file);
                }
            } else {
                walk_root(
                    root,
                    profile,
                    profile.required(),
                    &mut lib.by_name,
                    &mut limits,
                )?;
            }
        }
        let missing: Vec<_> = profile
            .runtime_archives()
            .into_iter()
            .filter(|name| !lib.by_name.contains_key(*name))
            .collect();
        if !missing.is_empty() {
            return Err(format!("missing required pack: {}", missing.join(", ")));
        }
        for name in profile.prefer() {
            lib.mount_top(name)?;
        }
        lib.mount_required(profile.required())?;
        lib.mount_nested(profile.nested_prefer())?;
        lib.mount_required(profile.base())?;
        for name in profile.extras() {
            let _ = lib.mount_top(name)?;
        }

        // Remaining top-level MIX (not side chrome) in a stable order. Both games
        // use the same names for different films, so an expansion's own packs
        // come before the ones it shares with the base game.
        let mut pending: Vec<String> = lib
            .by_name
            .keys()
            .filter(|k| k.ends_with(".mix"))
            .cloned()
            .collect();
        pending.sort_by_cached_key(|key| (!is_md_pack(key), key.clone()));
        for key in pending {
            if lib.mounted.contains(&key) {
                continue;
            }
            if is_side_mix(&key) {
                continue;
            }
            if (!profile.allow_md() && is_md_pack(&key))
                || (profile == ProfileId::Yuri
                    && ProfileId::Ra2.campaign_archives().contains(&key.as_str()))
            {
                continue;
            }
            let _ = lib.mount_top(&key)?;
        }

        if !profile.terrain_nested().is_empty() {
            lib.mount_nested(profile.terrain_nested())?;
        }

        // Default side = 0 → sidec01 (Allied) when faction is unset/0.
        lib.mount_named("sidec01.mix")?;

        let prefer_mounted: Vec<&str> = profile
            .prefer()
            .iter()
            .copied()
            .filter(|n| lib.mounted.contains(&n.to_ascii_lowercase()))
            .collect();
        if !prefer_mounted.is_empty() {
            lib.archive.promote(&prefer_mounted);
        }

        lib.set_sprite_archive(None)?;
        lib.load_campaign_maps()?;

        Ok(lib)
    }

    fn set_sprite_archive(&mut self, selected: Option<&str>) -> Result<(), String> {
        if let Some(file) = selected {
            self.mount_named(file)?;
        }
        for &(_, file) in THEATER_SPRITES {
            self.archive.set_active(file, selected == Some(file));
        }
        Ok(())
    }

    fn select_base_side(&mut self, faction: u8) -> Result<(), String> {
        match faction {
            0 => {
                self.mount_named("sidec01.mix")?;
            }
            1 => {
                self.mount_named("sidec02.mix")?;
            }
            2 => {
                // Yuri: sidec02md first (radar chrome), then sidec02.
                self.mount_named("sidec02md.mix")?;
                self.mount_named("sidec02.mix")?;
            }
            _ => return Err(format!("unknown faction: {faction}")),
        }

        let mut promote: Vec<&str> = self
            .profile
            .prefer()
            .iter()
            .copied()
            .filter(|n| self.mounted.contains(&n.to_ascii_lowercase()))
            .collect();
        match faction {
            2 => {
                if self.mounted.contains("sidec02md.mix") {
                    promote.push("sidec02md.mix");
                }
                if self.mounted.contains("sidec02.mix") {
                    promote.push("sidec02.mix");
                }
            }
            1 => {
                if self.mounted.contains("sidec02.mix") {
                    promote.push("sidec02.mix");
                }
            }
            0 => {
                if self.mounted.contains("sidec01.mix") {
                    promote.push("sidec01.mix");
                }
            }
            _ => unreachable!(),
        }
        if !promote.is_empty() {
            self.archive.promote(&promote);
        }
        Ok(())
    }

    fn mount_required(&mut self, packs: &[&str]) -> Result<(), String> {
        for &name in packs {
            if !self.mount_top(name)? {
                return Err(format!("missing required pack: {name}"));
            }
            self.mount_nested(self.profile.nested_for(name))?;
        }
        Ok(())
    }

    fn mount_top(&mut self, name: &str) -> Result<bool, String> {
        let key = name.to_ascii_lowercase();
        if self.mounted.contains(&key) {
            return Ok(true);
        }
        if !self.profile.allow_md() && is_md_pack(&key) {
            return Ok(false);
        }
        let Some(file) = self.file(&key) else {
            return Ok(false);
        };
        if file.size as usize > MAX_BYTES {
            return Err(format!("archive exceeds size limit: {key}"));
        }
        let total_len = file.size as usize;
        let prefix = read_file_range(&file.path, 0, file.size.min(HEADER_PREFIX as u64))?;
        let source = self.sources.len() as u32;
        let path = file.path.clone();
        self.sources.push(Source { path });
        self.archive
            .mount(source, 0, &key, &prefix, total_len)
            .map_err(|e| format!("failed to mount {key}: {e}"))?;
        self.mounted.insert(key);
        Ok(true)
    }

    fn mount_nested(&mut self, names: &[&str]) -> Result<(), String> {
        for name in names {
            let key = name.to_ascii_lowercase();
            if self.mounted.contains(&key) {
                continue;
            }
            if !self.profile.allow_md() && is_md_pack(&key) {
                continue;
            }
            let Some(loc) = self.archive.locate(&key) else {
                continue;
            };
            if loc.len > MAX_BYTES {
                return Err(format!("archive exceeds size limit: {key}"));
            }
            let source = self
                .sources
                .get(loc.source as usize)
                .ok_or_else(|| format!("nested source missing: {key}"))?;
            let take = (loc.len as u64).min(HEADER_PREFIX as u64);
            let prefix = read_file_range(&source.path, loc.offset as u64, take)?;
            self.archive
                .mount(loc.source, loc.offset, &key, &prefix, loc.len)
                .map_err(|e| format!("failed to mount {key}: {e}"))?;
            self.mounted.insert(key);
        }
        Ok(())
    }

    fn mount_named(&mut self, name: &str) -> Result<(), String> {
        let _ = self.mount_top(name)?;
        self.mount_nested(&[name])
    }

    /// Load player-authorized `campaign.json` from the archive only (never a
    /// neighboring loose file). Validates size/crc/package ownership up front;
    /// map body CRC is checked on demand in [`Self::read`].
    fn load_campaign_maps(&mut self) -> Result<(), String> {
        let Some(loc) = self.archive.locate("campaign.json") else {
            return Ok(());
        };
        if loc.len > MAX_CAMPAIGN_JSON {
            return Err(format!("campaign.json exceeds {MAX_CAMPAIGN_JSON} bytes"));
        }
        let source = self
            .sources
            .get(loc.source as usize)
            .ok_or_else(|| "campaign.json source missing".to_string())?;
        let raw = read_file_range(&source.path, loc.offset as u64, loc.len as u64)?;
        let doc: Value =
            serde_json::from_slice(&raw).map_err(|e| format!("campaign.json invalid JSON: {e}"))?;
        let obj = doc
            .as_object()
            .ok_or_else(|| "campaign.json unknown type".to_string())?;
        match obj.get("kind").and_then(Value::as_str) {
            Some("base") => {}
            Some(other) => {
                return Err(format!("campaign.json unknown kind: {other}"));
            }
            None => {
                return Err(format!(
                    "campaign.json unknown kind: {}",
                    obj.get("kind")
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "null".into())
                ));
            }
        }
        let entries = obj
            .get("entries")
            .and_then(Value::as_array)
            .ok_or_else(|| "campaign.json entries must be an array".to_string())?;
        if entries.len() > MAX_CAMPAIGN_ENTRIES {
            return Err(format!(
                "campaign.json entry count exceeds {MAX_CAMPAIGN_ENTRIES}"
            ));
        }

        let expect_archive = loc.archive.clone();
        let expect_source = loc.source;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut meta = HashMap::new();

        for entry in entries {
            let entry = entry
                .as_object()
                .ok_or_else(|| "campaign.json entry invalid".to_string())?;
            let Some(path_raw) = entry.get("path").and_then(Value::as_str) else {
                continue;
            };
            let Some(path) = normalize_logical_path(path_raw) else {
                continue;
            };
            if !is_campaign_map_path(&path) {
                continue;
            }
            if !seen.insert(path.clone()) {
                return Err(format!("campaign.json duplicate path: {path}"));
            }
            let size = json_nonneg_int(entry.get("size"))
                .ok_or_else(|| format!("campaign.json size invalid: {path}"))?;
            let expect_crc = json_crc32(entry.get("crc32"))
                .ok_or_else(|| format!("campaign.json crc32 invalid: {path}"))?;

            // Archive-only locate by full logical path — never basename / loose.
            let map_loc = self
                .archive
                .locate(&path)
                .ok_or_else(|| format!("campaign map missing: {path}"))?;
            if map_loc.archive != expect_archive {
                return Err(format!(
                    "campaign map source mismatch: {path} in {}, expected {expect_archive}",
                    map_loc.archive
                ));
            }
            if map_loc.source != expect_source {
                return Err(format!("campaign map source mismatch: {path}"));
            }
            if map_loc.len as u64 != size {
                return Err(format!(
                    "campaign map size mismatch: {path} declared {size} got {}",
                    map_loc.len
                ));
            }

            meta.insert(
                path.clone(),
                CampaignMeta {
                    size,
                    crc32: expect_crc,
                },
            );
            out.push(path);
        }

        self.campaign_meta = meta;
        self.campaign_maps = out;
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct WalkLimits {
    entries_seen: usize,
}

#[cfg(not(target_arch = "wasm32"))]
fn has_packs(files: &HashMap<String, DiskFile>, names: &[&str]) -> bool {
    names.iter().all(|&name| files.contains_key(name))
}

#[cfg(not(target_arch = "wasm32"))]
fn walk_root(
    root: &Path,
    profile: ProfileId,
    required: &[&str],
    by_name: &mut HashMap<String, DiskFile>,
    limits: &mut WalkLimits,
) -> Result<(), String> {
    // Explicit root may be a directory symlink: canonicalize once, then scan
    // the real directory. Internal symlinks are still skipped in walk_dir.
    let root = resolve_root(root)?;
    let (game, maps) =
        rera21_assets::install::layout(&root, required).map_err(|e| e.to_string())?;
    if game != root
        && let Some(maps) = maps
    {
        // Split bundles expose only the game and maps, not sibling backups or mods.
        walk_dir(&game, 0, by_name, limits, None)?;
        walk_dir(&maps, 0, by_name, limits, Some(profile))
    } else {
        walk_dir(&root, 0, by_name, limits, None)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_root(root: &Path) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(root)
        .map_err(|_| format!("resource root not a directory: {}", root.display()))?;
    if meta.file_type().is_symlink() {
        let canon = fs::canonicalize(root).map_err(|e| {
            format!(
                "resource root symlink resolve failed: {}: {e}",
                root.display()
            )
        })?;
        if !is_scannable_dir(&canon) {
            return Err(format!("resource root not a directory: {}", root.display()));
        }
        return Ok(canon);
    }
    if !meta.is_dir() {
        return Err(format!("resource root not a directory: {}", root.display()));
    }
    Ok(root.to_path_buf())
}

#[cfg(not(target_arch = "wasm32"))]
fn walk_dir(
    dir: &Path,
    depth: usize,
    by_name: &mut HashMap<String, DiskFile>,
    limits: &mut WalkLimits,
    maps_only: Option<ProfileId>,
) -> Result<(), String> {
    if depth > MAX_DEPTH || limits.entries_seen >= MAX_ENTRIES {
        return Ok(());
    }

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
    };
    let mut names: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    names.sort_by_key(|e| e.file_name());

    for entry in names {
        if limits.entries_seen >= MAX_ENTRIES {
            break;
        }
        limits.entries_seen += 1;

        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }

        let path = entry.path();
        // Refuse path escape relative to the walk (symlinks already skipped).
        if path_has_traversal_component(&path) {
            continue;
        }

        if file_type.is_dir() && maps_only.is_none() {
            walk_dir(&path, depth + 1, by_name, limits, None)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        let basename = match entry.file_name().into_string() {
            Ok(s) => s,
            Err(_) => continue,
        };
        let key = basename.to_ascii_lowercase();
        if let Some(profile) = maps_only
            && !key.ends_with(".map")
            && !profile.campaign_archives().contains(&key.as_str())
        {
            continue;
        }
        if !is_game_data_name(&key) {
            continue;
        }

        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let size = meta.len();
        if size as usize > MAX_BYTES {
            continue;
        }
        // Trimmed installs keep zero-byte placeholders such as maps01.mix. They
        // hold no index and must not hide a real pack found in a later root.
        if size == 0 && file_extension(&key) == Some("mix") {
            continue;
        }

        // First root / first discovery wins (case-insensitive).
        if by_name.contains_key(&key) {
            continue;
        }
        by_name.insert(key, DiskFile { path, size });
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn is_scannable_dir(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.is_dir() && !meta.file_type().is_symlink(),
        Err(_) => false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn path_has_traversal_component(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

pub(crate) fn is_game_data_name(name: &str) -> bool {
    let Some(ext) = file_extension(name) else {
        return false;
    };
    ext == "mix" || is_loose_asset(name)
}

fn is_loose_asset(name: &str) -> bool {
    if matches!(name, "subtitle.txt" | "subtitlemd.txt") {
        return true;
    }
    let Some(ext) = file_extension(name) else {
        return false;
    };
    ext != "mix" && LOOSE_EXT.contains(&ext)
}

fn is_map_name(name: &str, exts: &[&str]) -> bool {
    let Some(ext) = file_extension(name) else {
        return false;
    };
    exts.contains(&ext)
}

fn file_extension(name: &str) -> Option<&str> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (_, ext) = base.rsplit_once('.')?;
    if ext.is_empty() {
        return None;
    }
    Some(ext)
}

fn is_side_mix(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("sidec") && lower.ends_with(".mix")
}

fn is_valid_multimap_stem(stem: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    if stem.contains(['/', '\\', '.']) || stem.contains("..") {
        return false;
    }
    stem.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn resolve_map_stem(lib: &Library, stem: &str, exts: &[&str]) -> Option<String> {
    let lower = stem.to_ascii_lowercase();
    for ext in exts {
        let path = format!("{lower}.{ext}");
        if lib.has(&path) {
            return Some(path);
        }
    }
    // Support extensionless catalog hits when the logical name exists as-is.
    if lib.has(&lower) {
        return Some(lower);
    }
    None
}

fn map_value_candidates<'a>(key: &str, value: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    if key.eq_ignore_ascii_case("scenario") || key.eq_ignore_ascii_case("map") {
        out.push(value.trim());
    } else {
        let trimmed = value.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.ends_with(".map") || lower.ends_with(".mpr") || lower.ends_with(".yrm") {
            out.push(trimmed);
        }
    }
    out
}

fn normalize_map_candidate(lib: &Library, raw: &str, exts: &[&str]) -> Option<String> {
    let key = normalize_logical_path(raw)?;
    let base = basename_key(&key);
    if !is_map_name(&base, exts) {
        // Campaign-style stem without extension is not accepted here; MultiMaps handles stems.
        return None;
    }
    // Prefer full normalized logical path (keeps campaign/all01umd.map intact).
    if key.contains('/') {
        if lib.has(&key) {
            return Some(key);
        }
        // Non-campaign only: basename fallback after full-path miss.
        if !key.starts_with("campaign/") && lib.has(&base) {
            return Some(base);
        }
        return None;
    }
    if lib.has(&base) { Some(base) } else { None }
}

fn is_campaign_map_path(path: &str) -> bool {
    if !path.starts_with("campaign/") {
        return false;
    }
    matches!(file_extension(path), Some("map" | "mpr" | "yrm"))
}

fn json_nonneg_int(value: Option<&Value>) -> Option<u64> {
    let n = value?.as_u64()?;
    Some(n)
}

fn json_crc32(value: Option<&Value>) -> Option<u32> {
    let n = value?.as_u64()?;
    if n > u64::from(u32::MAX) {
        return None;
    }
    Some(n as u32)
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

pub(crate) fn normalize_logical_path(name: &str) -> Option<String> {
    if name.is_empty() || name.len() > MAX_LOGICAL_PATH || name.contains('\0') {
        return None;
    }
    if name.contains("://") {
        return None;
    }
    if name.len() >= 2 && name.as_bytes()[1] == b':' && name.as_bytes()[0].is_ascii_alphabetic() {
        // Drive-letter or scheme-like prefix (http:, file:, …).
        if name.as_bytes().get(2) == Some(&b'/')
            || name.as_bytes().get(2) == Some(&b'\\')
            || name[2..].contains(':')
        {
            return None;
        }
        // `C:foo` style
        return None;
    }
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/') || normalized.starts_with("//") {
        return None;
    }
    let parts: Vec<&str> = normalized.split('/').collect();
    if parts.is_empty() {
        return None;
    }
    for part in &parts {
        if part.is_empty() || *part == "." || *part == ".." {
            return None;
        }
    }
    Some(
        parts
            .into_iter()
            .map(|p| p.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

fn basename_key(key: &str) -> String {
    key.rsplit('/').next().unwrap_or(key).to_string()
}

/// Stream one resolved entry without loading a complete movie or exposing the
/// neighbouring data in the same MIX file. Offsets are relative to the movie.
pub(crate) struct MovieRegion {
    path: PathBuf,
    offset: u64,
    pub len: u64,
}

impl MovieRegion {
    pub fn open(&self) -> Result<MovieStream, String> {
        #[cfg(not(target_arch = "wasm32"))]
        let file = open_range(&self.path, self.offset, self.len)?;
        #[cfg(target_arch = "wasm32")]
        let file = BrowserReader::open(self.path.clone().into(), self.offset, self.len)?;
        Ok(MovieStream {
            file: file.take(self.len),
            start: self.offset,
            len: self.len,
        })
    }
}

pub(crate) struct MovieStream {
    file: std::io::Take<File>,
    start: u64,
    len: u64,
}

impl Read for MovieStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

impl Seek for MovieStream {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let offset = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => (self.len - self.file.limit()).checked_add_signed(n),
        }
        .filter(|&pos| pos <= self.len)
        .ok_or(std::io::ErrorKind::InvalidInput)?;
        self.file
            .get_mut()
            .seek(SeekFrom::Start(self.start + offset))?;
        self.file.set_limit(self.len - offset);
        Ok(offset)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn open_range(path: &Path, offset: u64, len: u64) -> Result<File, String> {
    if path_has_traversal_component(path) {
        return Err("path traversal rejected".into());
    }
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        return Err("symlink rejected".into());
    }
    let file_len = meta.len();
    let end = offset
        .checked_add(len)
        .ok_or_else(|| "read range overflow".to_string())?;
    if end > file_len {
        return Err("read range out of bounds".into());
    }
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    Ok(file)
}

#[cfg(not(target_arch = "wasm32"))]
fn read_file_range(path: &Path, offset: u64, len: u64) -> Result<Vec<u8>, String> {
    if len > MAX_READ as u64 || len as usize > MAX_BYTES {
        return Err("read exceeds size limit".into());
    }
    let mut file = open_range(path, offset, len)?;
    let mut buf = vec![0u8; len as usize];
    if len > 0 {
        file.read_exact(&mut buf).map_err(|e| e.to_string())?;
    }
    Ok(buf)
}

#[cfg(test)]
mod tests;
