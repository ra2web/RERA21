//! Shared launch options. Only the native executable discovers local directories.

use rera21_match::battle::Random;
use rera21_profiles::{
    classic,
    seats::{
        CLASSIC_COLORS, CLASSIC_MAX_SEATS, COLOR_COUNT, SIDE_SLOTS, SOLO_MAX_SEATS, side_for_row,
    },
};
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::{env, fs, process};

const DEFAULT_PROFILE: &str = "yuri";
const DEFAULT_MAP_YURI: &str = "XMP29U2.map";
const DEFAULT_MAP_RA2: &str = "MP29U2.map";
pub(crate) const DEFAULT_SPEED: u32 = 6;
pub(crate) const DEFAULT_CAMPAIGN_SPEED: u32 = 6;
const DEFAULT_FACTION: u8 = 0;
pub(crate) const MAX_SPEED: u32 = 9;
pub(crate) const SPEED_SIX_HZ: u32 = 80;

pub(crate) fn speed_label(level: u32) -> String {
    match level {
        MAX_SPEED => "不限速".to_owned(),
        _ => level.to_string(),
    }
}
const MAX_FACTION: u8 = 2;

/// Requested GPU surface presentation mode.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresentMode {
    AutoNoVsync,
    AutoVsync,
    #[default]
    Fifo,
    FifoRelaxed,
    Mailbox,
    Immediate,
}

impl PresentMode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto_no_vsync" | "autonovsync" => Ok(Self::AutoNoVsync),
            "auto_vsync" | "autovsync" => Ok(Self::AutoVsync),
            "fifo" => Ok(Self::Fifo),
            "fifo_relaxed" | "fiforelaxed" => Ok(Self::FifoRelaxed),
            "mailbox" => Ok(Self::Mailbox),
            "immediate" => Ok(Self::Immediate),
            _ => Err(format!(
                "invalid --present-mode value '{value}' (expected auto_no_vsync, auto_vsync, fifo, fifo_relaxed, mailbox or immediate)"
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutoNoVsync => "auto_no_vsync",
            Self::AutoVsync => "auto_vsync",
            Self::Fifo => "fifo",
            Self::FifoRelaxed => "fifo_relaxed",
            Self::Mailbox => "mailbox",
            Self::Immediate => "immediate",
        }
    }
}

/// Default skirmish map for a rules pack (RA2 stock vs Yuri expansion).
pub fn default_map_for_profile(profile: &str) -> &'static str {
    if profile.eq_ignore_ascii_case("ra2") {
        DEFAULT_MAP_RA2
    } else {
        DEFAULT_MAP_YURI
    }
}

/// Wire / lobby sentinel: random country (matches match opening).
pub const RANDOM_COUNTRY: u8 = 10;

/// One skirmish seat: human (row 0, `cpu == 0`) or AI / closed.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Seat {
    /// 0 off (or a human seat), 1 easy, 2 medium, 3 hard.
    pub cpu: u8,
    /// 0 America .. 9 Yuri, 10 random.
    pub country: u8,
    /// Palette ID or RANDOM_COLOR.
    pub color: u8,
    /// 0 random, positive one-based start locations.
    pub start: u8,
    /// 0 none, positive team IDs.
    pub team: u8,
}

/// Skirmish setup shared by the menu and battle start.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Setup {
    /// Occupied human rows in a LAN room. Zero keeps offline skirmish semantics.
    #[serde(default, skip_serializing_if = "is_offline")]
    pub lan_humans: u32,
    #[serde(skip)]
    pub(crate) lan_local: usize,
    #[serde(skip)]
    pub(crate) lan_names: Vec<String>,
    pub credits: u32,
    pub unit_count: u32,
    /// Keep player choices when the shell is recreated after a match.
    pub(crate) skirmish_sliders_initialized: bool,
    /// A campaign can replace Config::map. Keep the lobby selection across
    /// menu rebuilds, outside the reproducible battle save format.
    #[serde(skip)]
    pub(crate) skirmish_map: Option<crate::settings::SkirmishMap>,
    /// Setup checkboxes: [0] short/quick game (wired), [1] MCV redeploy,
    /// [2] crates, [3] superweapons, [4] ally-build.
    pub flags: [bool; 5],
    #[serde(default)]
    pub assists: rera21_match::battle::SkirmishAssists,
    pub rows: Vec<Seat>,
    /// Explicit `--seed`, or a once-per-start host seed; `None` → CRC32 of map name.
    pub seed: Option<u32>,
}

fn is_offline(mask: &u32) -> bool {
    *mask == 0
}

impl Default for Setup {
    fn default() -> Self {
        let mut rows = vec![Seat::default(); CLASSIC_MAX_SEATS];
        // First launch defaults to America and blue.
        rows[0] = Seat {
            cpu: 0,
            country: 0,
            color: 0,
            start: 0,
            team: 0,
        };
        // Seat 1: medium CPU, random country / color; remaining seats closed.
        rows[1] = Seat {
            cpu: 2,
            country: 10,
            color: crate::seat_color::RANDOM_COLOR,
            start: 0,
            team: 0,
        };
        Self {
            lan_humans: 0,
            lan_local: 0,
            lan_names: Vec::new(),
            credits: 10_000,
            unit_count: 10,
            skirmish_sliders_initialized: false,
            skirmish_map: None,
            // Superweapons are opt-in for a new skirmish.
            flags: [true, true, true, false, true],
            assists: Default::default(),
            rows,
            seed: None,
        }
    }
}

impl Setup {
    pub(crate) fn occupied(&self, row: usize) -> bool {
        self.rows
            .get(row)
            .is_some_and(|s| seat_active(self.lan_humans, row, *s))
    }
    /// A new large map opens ready to play. Re-rolling its terrain keeps
    /// closed seats, edits and assignments made in the current roster.
    pub(crate) fn populate_generated(&mut self, count: usize) {
        use rera21_profiles::seats::{RANDOM_COLOR, TARGET_TEAM_SIZE};
        if !(CLASSIC_MAX_SEATS + 1..=SOLO_MAX_SEATS).contains(&count) || self.rows.len() == count {
            return;
        }
        let teams = count.div_ceil(TARGET_TEAM_SIZE);
        self.rows.resize(count, Seat::default());
        for (i, s) in self.rows.iter_mut().enumerate() {
            if i != 0 && s.cpu == 0 {
                *s = Seat {
                    cpu: 2,
                    color: RANDOM_COLOR,
                    country: RANDOM_COUNTRY,
                    ..Default::default()
                };
            }
            s.team = (i % teams + 1) as u8;
        }
    }

    /// Rows are bounded when a roster enters the lobby or is restored.
    pub fn side_for_row(row: usize) -> u8 {
        side_for_row(row).expect("validated roster row")
    }

    /// Resolve `RANDOM_COUNTRY` for enabled seats once from `seed`.
    ///
    /// Each random seat draws `0..=country_count-1` in row order via match
    /// [`Random`]. Fixed picks and closed seats are left unchanged. Does not
    /// mutate `self`.
    pub fn resolve_random_countries(&self, seed: u32, country_count: u8) -> Vec<u8> {
        let cap = country_count.max(1);
        let mut rng = Random::from_seed(seed);
        let mut out = vec![0u8; self.rows.len()];
        for (row, seat) in self.rows.iter().enumerate() {
            if !seat_active(self.lan_humans, row, *seat) {
                out[row] = seat.country;
                continue;
            }
            if seat.country == RANDOM_COUNTRY {
                out[row] = rng.range_inclusive(0, u32::from(cap.saturating_sub(1))) as u8;
            } else {
                out[row] = seat.country;
            }
        }
        out
    }

    /// Write resolved countries onto enabled seats only (closed rows untouched).
    pub fn apply_countries(&mut self, countries: &[u8]) {
        for (row, seat) in self.rows.iter_mut().enumerate() {
            if !seat_active(self.lan_humans, row, *seat) {
                continue;
            }
            seat.country = countries[row];
        }
    }

    /// Preserve the first fixed pick. Assign unclaimed colours in row order.
    pub fn resolved_colors(&self) -> [Option<u8>; SIDE_SLOTS] {
        let mut out = [None; SIDE_SLOTS];
        let mut used = [false; COLOR_COUNT];
        let count = if self.rows.len() <= CLASSIC_MAX_SEATS {
            CLASSIC_COLORS
        } else {
            COLOR_COUNT
        };
        for (row, &seat) in self.rows.iter().enumerate() {
            if seat_active(self.lan_humans, row, seat)
                && usize::from(seat.color) < count
                && !used[seat.color as usize]
            {
                out[Self::side_for_row(row) as usize] = Some(seat.color);
                used[seat.color as usize] = true;
            }
        }
        let mut free = (0..count).filter(|&idx| !used[idx]);
        for (row, &seat) in self.rows.iter().enumerate() {
            if seat_active(self.lan_humans, row, seat) {
                out[Self::side_for_row(row) as usize]
                    .get_or_insert_with(|| free.next().expect("one color per active seat") as u8);
            }
        }
        out
    }

    /// True when `side` shares a non-zero team with the human seat (or is side 0).
    /// Test-only helper for seat/team assertions; production paths use sim diplomacy.
    #[cfg(test)]
    pub fn allied_to_player(&self, side: u8) -> bool {
        if side == 0 {
            return true;
        }
        let player_team = self.rows[0].team;
        if player_team == 0 {
            return false;
        }
        for (row, seat) in self.rows.iter().enumerate() {
            if !seat_active(self.lan_humans, row, *seat) {
                continue;
            }
            if Self::side_for_row(row) == side {
                return seat.team == player_team;
            }
        }
        false
    }
}

pub(crate) fn valid_rows(rows: &[Seat], profile: &str, capacity: usize) -> bool {
    use rera21_profiles::seats::team_limit;
    let limit = capacity.max(CLASSIC_MAX_SEATS);
    let colors = if limit == CLASSIC_MAX_SEATS {
        CLASSIC_COLORS
    } else {
        COLOR_COUNT
    };
    limit <= SOLO_MAX_SEATS
        && rows.len() == limit
        && rows[0].cpu == 0
        && rows.iter().all(|seat| {
            seat.cpu <= 3
                && usize::from(seat.start) <= limit
                && (seat.color == crate::seat_color::RANDOM_COLOR
                    || usize::from(seat.color) < colors)
                && usize::from(seat.team) <= team_limit(limit)
                && seat_country_valid(profile, seat.country)
        })
}

fn seat_active(mask: u32, row: usize, seat: Seat) -> bool {
    row == 0 || seat.cpu > 0 || mask.checked_shr(row as u32).is_some_and(|v| v & 1 != 0)
}

/// Multiplayer country pool size for random draws (RA2=9, Yuri=10).
pub fn country_count_for_profile(profile: &str) -> u8 {
    if profile.eq_ignore_ascii_case("ra2") {
        classic::RA2.module.opening.country_count
    } else {
        classic::YURI.module.opening.country_count
    }
}

/// Highest CLI / lobby faction kit for `profile` (RA2 Allied/Soviet only).
pub fn max_faction_for_profile(profile: &str) -> u8 {
    // Yuri country index 9 exists only when the pool includes it.
    if country_count_for_profile(profile) > 9 {
        2
    } else {
        1
    }
}

/// Dropdown length: concrete countries plus one random sentinel row.
pub fn country_dropdown_len(profile: &str) -> usize {
    usize::from(country_count_for_profile(profile)).saturating_add(1)
}

/// Map a country dropdown index onto wire country (`RANDOM_COUNTRY` for last).
pub fn country_from_dropdown(profile: &str, choice: usize) -> u8 {
    let count = country_count_for_profile(profile);
    if (choice as u8) >= count {
        RANDOM_COUNTRY
    } else {
        choice as u8
    }
}

/// Index into flag / name tables (0..=9 countries, 10 = random `???`).
pub fn country_display_index(profile: &str, country: u8) -> usize {
    if country == RANDOM_COUNTRY {
        return 10;
    }
    let count = country_count_for_profile(profile);
    if country < count {
        usize::from(country)
    } else {
        // Out-of-pool (e.g. Yuri on RA2): show random chrome, not a false Yuri pick.
        10
    }
}

/// Wire country is concrete in-pool or the shared random sentinel.
pub fn seat_country_valid(profile: &str, country: u8) -> bool {
    country == RANDOM_COUNTRY || country < country_count_for_profile(profile)
}

/// Map CLI faction side 0/1/2 onto chief seat country America / Russia / Yuri.
fn chief_country_for_faction(faction: u8) -> u8 {
    match faction {
        0 => 0,
        1 => 4,
        2 => 9,
        _ => 0,
    }
}

/// Country index → faction kit (Allied / Soviet / Yuri).
pub fn faction_for_country(country: u8) -> u8 {
    match country {
        0..=3 | 8 => 0,
        4..=7 => 1,
        9 => 2,
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Difficulty {
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Difficulty {
    pub fn key(self) -> &'static str {
        match self {
            Self::Easy => "easy",
            Self::Normal => "normal",
            Self::Hard => "hard",
        }
    }
}

/// An explicit host preference affects shell controls, never the simulation
/// or the language of campaign data, voice clips and map names.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum UiLanguage {
    #[default]
    Automatic,
    Chinese,
    English,
}

impl From<Option<&str>> for UiLanguage {
    fn from(locale: Option<&str>) -> Self {
        match locale {
            Some("en") => Self::English,
            Some("zh") => Self::Chinese,
            _ => Self::Automatic,
        }
    }
}

impl UiLanguage {
    pub(crate) fn english_or(self, automatic: bool) -> bool {
        match self {
            Self::Automatic => automatic,
            Self::English => true,
            Self::Chinese => false,
        }
    }

    pub(crate) fn chinese_or(self, automatic: bool) -> bool {
        !self.english_or(!automatic)
    }

    pub(crate) fn speed_label(self, level: u32) -> String {
        if self == Self::English && level == MAX_SPEED {
            "Unlimited".into()
        } else {
            speed_label(level)
        }
    }

    /// Controls which historically only had Chinese labels retain them unless
    /// the browser host explicitly requests English.
    pub(crate) fn text<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english_or(false) { en } else { zh }
    }
}

/// Process options survive resource selection and never come from a save file.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct LobbyLaunch {
    pub(crate) ui: UiLanguage,
    pub(crate) external_updates: bool,
    temporary: bool,
    speed: Option<u32>,
    faction: Option<u8>,
}

/// Lifetime of edits made in the skirmish menu.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LobbyScope {
    Disabled,
    Session,
    Profile,
}

/// Parsed launch configuration for the desktop shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    pub roots: Vec<PathBuf>,
    pub manage_mods: bool,
    pub(crate) lobby_launch: LobbyLaunch,
    pub mod_id: Option<String>,
    pub profile: String,
    pub map: String,
    pub campaign: bool,
    pub difficulty: Difficulty,
    /// Global variables the previous mission of the campaign left set.
    pub mission_globals: u64,
    pub faction: u8,
    /// Explicit start options and restored games take priority over campaign metadata.
    pub faction_pinned: bool,
    /// Skirmish and campaign keep independent local preferences.
    pub speed: u32,
    pub campaign_speed: u32,
    pub direct: bool,
    pub offscreen: bool,
    pub frames: Option<u32>,
    pub present_mode: PresentMode,
    pub receipt: Option<PathBuf>,
    pub snapshot: Option<PathBuf>,
    pub script: Option<PathBuf>,
    pub setup: Setup,
}

impl Config {
    pub(crate) fn local_speed(&self) -> u32 {
        if self.campaign {
            self.campaign_speed
        } else {
            self.speed
        }
    }

    pub(crate) fn set_local_speed(&mut self, value: u32) {
        if self.campaign {
            self.campaign_speed = value;
        } else {
            self.speed = value;
        }
    }

    pub(crate) fn interactive(&self) -> bool {
        !self.offscreen && self.frames.is_none() && self.script.is_none()
    }

    /// Parse process arguments and asset roots (`--assets` / `RERA21_ASSETS` / defaults).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn parse() -> Result<Self, String> {
        parse_with_profile(
            env::args().skip(1).chain(
                env::var_os("RERA21_MANAGE_MODS")
                    .is_some_and(|v| v == "1")
                    .then(|| "--manage-mods".to_owned()),
            ),
            env::var_os("RERA21_ASSETS"),
            env::var("RERA21_PROFILE").ok().as_deref().or_else(|| {
                env::current_exe()
                    .ok()
                    .as_deref()
                    .and_then(launcher_profile)
            }),
            crate::settings::directory().as_deref(),
        )
        .and_then(|mut cfg| {
            cfg.lobby_launch.external_updates |=
                env::var_os("RERA21_EXTERNAL_UPDATES").is_some_and(|v| v == "1");
            cfg.setup.assists = crate::settings::load_assists();
            if let Ok(mode) = env::var("RERA21_PRESENT_MODE")
                && !mode.trim().is_empty()
                && !env::args()
                    .skip(1)
                    .any(|arg| arg == "--present-mode" || arg.starts_with("--present-mode="))
            {
                cfg.present_mode = PresentMode::parse(&mode)?;
            }
            Ok(cfg)
        })
    }

    /// A map or campaign supplied by the launcher belongs to this run only.
    /// The current map and campaign flag can both change inside the menu.
    pub(crate) fn lobby_scope(&self) -> LobbyScope {
        if self.direct || !self.interactive() {
            LobbyScope::Disabled
        } else if self.lobby_launch.temporary {
            LobbyScope::Session
        } else {
            LobbyScope::Profile
        }
    }

    /// Apply the same precedence on first launch, import and profile changes.
    fn initialize_lobby(&mut self, folder: Option<&Path>) {
        self.speed = DEFAULT_SPEED;
        if self.lobby_scope() == LobbyScope::Profile
            && let Some(saved) = folder.and_then(|dir| crate::settings::Skirmish::load(dir, self))
        {
            self.setup.rows = saved.rows;
            self.setup.credits = saved.credits;
            self.setup.unit_count = saved.unit_count;
            self.setup.flags = saved.flags;
            self.setup.skirmish_sliders_initialized = true;
            self.setup.skirmish_map = Some(saved.map);
            self.speed = saved.speed;
        }
        if let Some(speed) = self.lobby_launch.speed {
            self.speed = speed;
        }
        let faction = self
            .lobby_launch
            .faction
            .filter(|&side| side <= max_faction_for_profile(&self.profile));
        self.faction_pinned = faction.is_some();
        if let Some(side) = faction {
            self.setup.rows[0].country = chief_country_for_faction(side);
        }
        self.faction = faction_for_country(self.setup.rows[0].country);
    }

    pub(crate) fn switch_lobby(
        &mut self,
        profile: &str,
        mod_id: Option<String>,
        folder: Option<&Path>,
    ) {
        if !self.lobby_launch.temporary || self.profile != profile || self.mod_id != mod_id {
            self.map = default_map_for_profile(profile).into();
            self.campaign = false;
        }
        self.profile = profile.into();
        self.mod_id = mod_id;
        self.mission_globals = 0;
        self.setup = Setup {
            seed: self.setup.seed,
            assists: self.setup.assists,
            ..Default::default()
        };
        self.initialize_lobby(folder);
    }

    /// Match identity seed: recorded `setup.seed`, else CRC32 of the trimmed map name.
    pub fn match_seed(&self) -> u32 {
        self.setup
            .seed
            .unwrap_or_else(|| crc32fast::hash(self.map.trim().as_bytes()))
    }

    /// Interactive local skirmish without `--seed`: install a recordable host seed.
    ///
    /// No-op for campaign, an explicit `--seed`, or `--frames` automation (keeps
    /// the map-hash fallback so unattended playback stays stable).
    pub fn ensure_recordable_skirmish_seed(&mut self, host_seed: u32) {
        if self.campaign || self.setup.seed.is_some() || self.frames.is_some() {
            return;
        }
        self.setup.seed = Some(if host_seed == 0 { 0xC1A1 } else { host_seed });
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn parse_from(
    args: impl IntoIterator<Item = String>,
    assets_env: Option<std::ffi::OsString>,
) -> Result<Config, String> {
    parse_with_profile(args, assets_env, None, None)
}

pub(crate) fn parse_with_profile(
    args: impl IntoIterator<Item = String>,
    assets_env: Option<std::ffi::OsString>,
    profile_env: Option<&str>,
    settings: Option<&Path>,
) -> Result<Config, String> {
    let mut profile = None;
    let mut map = None;
    let mut campaign = false;
    let mut difficulty = Difficulty::default();
    let mut requested_faction = None;
    let mut speed = None;
    let mut direct = false;
    let mut external_updates = false;
    let mut offscreen = false;
    let mut frames = None;
    let mut present_mode = PresentMode::default();
    let mut present_mode_explicit = false;
    let mut receipt = None;
    let mut snapshot = None;
    let mut script = None;
    let mut seed = None;
    let mut assets = Vec::new();
    let mut manage = false;
    let mut manage_mods = false;
    let mut vanilla = false;
    let mut selected_mod = None;

    let args: Vec<String> = args.into_iter().collect();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            #[cfg(target_arch = "wasm32")]
            "-h" | "--help" => return Err("Command-line help requires the desktop client".into()),
            #[cfg(not(target_arch = "wasm32"))]
            "-h" | "--help" => {
                print_help();
                process::exit(0);
            }
            "--campaign" => campaign = true,
            "--difficulty" => {
                i += 1;
                let value = args.get(i).ok_or("missing --difficulty value")?;
                difficulty = parse_difficulty(value)?;
            }
            flag if flag.starts_with("--difficulty=") => {
                difficulty = parse_difficulty(&flag["--difficulty=".len()..])?;
            }
            "--direct" => direct = true,
            "--external-updates" => external_updates = true,
            "--manage-assets" => manage = true,
            "--manage-mods" => manage_mods = true,
            "--vanilla" => vanilla = true,
            "--mod" => {
                i += 1;
                let value = args.get(i).ok_or("missing --mod digest")?;
                if !crate::mod_session::valid_id(value) || selected_mod.is_some() {
                    return Err("expected one installed MOD digest".into());
                }
                selected_mod = Some(value.to_ascii_lowercase());
            }
            "--assets" => {
                i += 1;
                let dir = args
                    .get(i)
                    .ok_or_else(|| "missing --assets value".to_string())?;
                assets.push(parse_assets_dir(dir)?);
            }
            flag if flag.starts_with("--assets=") => {
                assets.push(parse_assets_dir(&flag["--assets=".len()..])?);
            }
            "--profile" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --profile value".to_string())?;
                profile = Some(parse_profile(value)?);
            }
            flag if flag.starts_with("--profile=") => {
                profile = Some(parse_profile(&flag["--profile=".len()..])?);
            }
            "--map" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --map value".to_string())?;
                map = Some(parse_map(value)?);
            }
            flag if flag.starts_with("--map=") => {
                map = Some(parse_map(&flag["--map=".len()..])?);
            }
            "--speed" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --speed value".to_string())?;
                speed = Some(parse_speed(value)?);
            }
            flag if flag.starts_with("--speed=") => {
                speed = Some(parse_speed(&flag["--speed=".len()..])?);
            }
            "--faction" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --faction value".to_string())?;
                requested_faction = Some(parse_faction(value)?);
            }
            flag if flag.starts_with("--faction=") => {
                requested_faction = Some(parse_faction(&flag["--faction=".len()..])?);
            }
            "--offscreen" => offscreen = true,
            "--frames" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --frames value".to_string())?;
                frames = Some(parse_u32(value, "--frames")?);
            }
            flag if flag.starts_with("--frames=") => {
                frames = Some(parse_u32(&flag["--frames=".len()..], "--frames")?);
            }
            "--present-mode" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --present-mode value".to_string())?;
                present_mode = PresentMode::parse(value)?;
                present_mode_explicit = true;
            }
            flag if flag.starts_with("--present-mode=") => {
                present_mode = PresentMode::parse(&flag["--present-mode=".len()..])?;
                present_mode_explicit = true;
            }
            "--receipt" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --receipt value".to_string())?;
                receipt = Some(parse_path_value(value, "--receipt")?);
            }
            flag if flag.starts_with("--receipt=") => {
                receipt = Some(parse_path_value(&flag["--receipt=".len()..], "--receipt")?);
            }
            "--snapshot" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --snapshot value".to_string())?;
                snapshot = Some(parse_path_value(value, "--snapshot")?);
            }
            flag if flag.starts_with("--snapshot=") => {
                snapshot = Some(parse_path_value(
                    &flag["--snapshot=".len()..],
                    "--snapshot",
                )?);
            }
            "--script" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --script value".to_string())?;
                script = Some(parse_path_value(value, "--script")?);
            }
            flag if flag.starts_with("--script=") => {
                script = Some(parse_path_value(&flag["--script=".len()..], "--script")?);
            }
            "--seed" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing --seed value".to_string())?;
                seed = Some(parse_u32(value, "--seed")?);
            }
            flag if flag.starts_with("--seed=") => {
                seed = Some(parse_u32(&flag["--seed=".len()..], "--seed")?);
            }
            other if other.starts_with('-') => {
                #[cfg(target_os = "ios")]
                skip_unknown_ios_arg(&args, &mut i);
                #[cfg(not(target_os = "ios"))]
                return Err(format!("unknown option '{other}'"));
            }
            other => {
                #[cfg(target_os = "ios")]
                let _ = other;
                #[cfg(not(target_os = "ios"))]
                return Err(format!("unexpected argument '{other}'"));
            }
        }
        i += 1;
    }

    if offscreen && frames.unwrap_or(0) == 0 {
        return Err("--offscreen requires a positive --frames count".into());
    }
    if offscreen && present_mode_explicit {
        return Err("--present-mode cannot be used with --offscreen".into());
    }
    if manage && direct {
        return Err("--manage-assets cannot be used with --direct".into());
    }
    if manage_mods && (direct || manage) || (manage || vanilla) && selected_mod.is_some() {
        return Err("conflicting game content options".into());
    }
    let interactive = !direct && !offscreen && frames.is_none() && script.is_none();
    let last = (interactive || manage_mods)
        .then(crate::mod_session::last)
        .flatten();
    let requested = profile
        .as_deref()
        .or(profile_env)
        .or_else(|| last.as_ref().map(|s| s.profile.name()));
    let saved = if assets.is_empty() && assets_env.is_none() {
        crate::asset_setup::saved(requested)
    } else {
        None
    };
    let profile = parse_profile(
        requested
            .or_else(|| saved.as_ref().map(|(id, _)| id.name()))
            .unwrap_or(DEFAULT_PROFILE),
    )?;
    let mod_id = selected_mod.or_else(|| {
        last.filter(|s| !vanilla && !manage && s.profile.name() == profile)
            .and_then(|s| s.digest)
    });
    let roots = if manage {
        Vec::new()
    } else if let Some((_, roots)) = saved {
        roots
    } else if interactive && assets.is_empty() && assets_env.is_none() {
        // Defer even portable directory discovery until the player opts in.
        Vec::new()
    } else {
        resolve_roots(&assets, assets_env)?
    };
    if roots.is_empty()
        && !manage
        && !manage_mods
        && (direct || offscreen || frames.is_some() || script.is_some())
    {
        return Err("no asset roots: pass --assets DIR or set RERA21_ASSETS".into());
    }
    let faction = requested_faction.unwrap_or(DEFAULT_FACTION);
    let max_faction = max_faction_for_profile(&profile);
    if faction > max_faction {
        return Err(format!(
            "--faction must be 0..{max_faction} for profile '{profile}', got {faction}"
        ));
    }
    // Profile default only when `--map` was omitted; never rewrite an explicit path.
    let lobby_launch = LobbyLaunch {
        ui: UiLanguage::Automatic,
        external_updates,
        temporary: map.is_some() || campaign,
        speed,
        faction: requested_faction,
    };
    let map = map.unwrap_or_else(|| default_map_for_profile(&profile).to_string());
    let mut cfg = Config {
        roots,
        lobby_launch,
        manage_mods,
        mod_id,
        profile,
        map,
        campaign,
        difficulty,
        mission_globals: 0,
        faction,
        faction_pinned: false,
        speed: DEFAULT_SPEED,
        campaign_speed: speed.unwrap_or(DEFAULT_CAMPAIGN_SPEED),
        direct,
        offscreen,
        frames,
        present_mode,
        receipt,
        snapshot,
        script,
        setup: Setup {
            seed,
            ..Default::default()
        },
    };
    if !campaign && let Some(count) = crate::scenario::generated_capacity(&cfg.profile, &cfg.map) {
        cfg.setup.populate_generated(count);
    }
    cfg.initialize_lobby(settings);
    Ok(cfg)
}

// The browser supplies one logical mount. Library::open validates the file
// list and all required archives before the game can use it.
#[cfg(target_arch = "wasm32")]
fn resolve_roots(
    cli_assets: &[PathBuf],
    _assets_env: Option<std::ffi::OsString>,
) -> Result<Vec<PathBuf>, String> {
    match cli_assets {
        [root] if is_existing_dir(root) => Ok(cli_assets.to_vec()),
        _ => Err("The browser requires one /game mount".into()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_roots(
    cli_assets: &[PathBuf],
    assets_env: Option<std::ffi::OsString>,
) -> Result<Vec<PathBuf>, String> {
    if !cli_assets.is_empty() {
        return Ok(cli_assets.to_vec());
    }
    if let Some(raw) = assets_env {
        let paths: Vec<PathBuf> = env::split_paths(&raw)
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        if paths.is_empty() {
            return Err("RERA21_ASSETS is empty".into());
        }
        let existing: Vec<PathBuf> = paths.into_iter().filter(|p| is_existing_dir(p)).collect();
        if existing.is_empty() {
            return Err("RERA21_ASSETS has no existing directories".into());
        }
        return Ok(existing);
    }
    Ok(default_roots())
}

// Packaged launchers share the same binary. CLI and environment take precedence.
#[cfg(not(target_arch = "wasm32"))]
fn launcher_profile(exe: &Path) -> Option<&'static str> {
    let stem = exe.file_stem()?.to_str()?;
    if stem.eq_ignore_ascii_case("RERA21-RA2") {
        Some("ra2")
    } else if stem.eq_ignore_ascii_case("RERA21-Yuri") {
        Some("yuri")
    } else {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn default_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push = |path: PathBuf| {
        if is_existing_dir(&path) && !roots.iter().any(|p| p == &path) {
            roots.push(path);
        }
    };
    push(PathBuf::from("./assets"));
    push(PathBuf::from("./game"));
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        push(dir.join("assets"));
        push(dir.join("game"));
        // Keep imported data outside the signed application bundle.
        #[cfg(target_os = "macos")]
        if dir.ends_with("Contents/MacOS")
            && let Some(bundle) = dir.ancestors().nth(2)
            && bundle.extension().is_some_and(|ext| ext == "app")
            && let Some(parent) = bundle.parent()
        {
            push(parent.join("assets"));
            push(parent.join("game"));
        }
    }
    roots
}

#[cfg(target_arch = "wasm32")]
fn is_existing_dir(path: &Path) -> bool {
    path == Path::new("/game")
}

#[cfg(not(target_arch = "wasm32"))]
fn is_existing_dir(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(meta) => meta.is_dir(),
        Err(_) => false,
    }
}

fn parse_assets_dir(value: &str) -> Result<PathBuf, String> {
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("invalid --assets value '{value}'"));
    }
    let path = PathBuf::from(value);
    if !is_existing_dir(&path) {
        return Err(format!("--assets directory not found: {value}"));
    }
    Ok(path)
}

fn parse_profile(value: &str) -> Result<String, String> {
    match value {
        "yuri" | "ra2" => Ok(value.to_string()),
        _ => Err(format!("unknown profile '{value}' (use yuri or ra2)")),
    }
}

fn parse_map(value: &str) -> Result<String, String> {
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("invalid --map value '{value}'"));
    }
    Ok(value.to_string())
}

fn parse_difficulty(value: &str) -> Result<Difficulty, String> {
    [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard]
        .into_iter()
        .find(|d| d.key().eq_ignore_ascii_case(value))
        .ok_or_else(|| format!("expected easy, normal or hard for --difficulty, got {value}"))
}

fn parse_speed(value: &str) -> Result<u32, String> {
    let speed = parse_u32(value, "--speed")?;
    if speed > MAX_SPEED {
        return Err(format!("--speed must be 0..{MAX_SPEED}, got {speed}"));
    }
    Ok(speed)
}

fn parse_faction(value: &str) -> Result<u8, String> {
    let faction = parse_u32(value, "--faction")?;
    if faction > u32::from(MAX_FACTION) {
        return Err(format!("--faction must be 0..{MAX_FACTION}, got {faction}"));
    }
    Ok(faction as u8)
}

fn parse_u32(value: &str, flag: &str) -> Result<u32, String> {
    value
        .parse::<u32>()
        .map_err(|_| format!("invalid {flag} value '{value}'"))
}

fn parse_path_value(value: &str, flag: &str) -> Result<PathBuf, String> {
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("invalid {flag} value '{value}'"));
    }
    Ok(PathBuf::from(value))
}

#[cfg(any(target_os = "ios", test))]
fn skip_unknown_ios_arg(args: &[String], index: &mut usize) {
    if args
        .get(*index + 1)
        .is_some_and(|next| !next.starts_with('-'))
    {
        *index += 1;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn print_help() {
    let yuri_map = default_map_for_profile("yuri");
    let ra2_map = default_map_for_profile("ra2");
    println!(
        "\
rera21-desktop — native Red Alert 2 / Yuri's Revenge shell

Options:
  --assets DIR          Asset root (repeatable). Overrides RERA21_ASSETS.
  --manage-mods         Open the installed MOD library (or RERA21_MANAGE_MODS=1)
  --mod SHA256          Use an installed MOD with this content digest
  --vanilla             Ignore the remembered MOD for this launch
  --manage-assets       Open in-game data setup instead of loading saved data
  --profile yuri|ra2    Rules pack (overrides RERA21_PROFILE, default yuri)
  --map NAME            Map file (default: {yuri_map} for yuri, {ra2_map} for ra2)
  --campaign            Treat map as a campaign mission
  --difficulty LEVEL    Campaign difficulty (easy, normal or hard, default normal)
  --direct              Skip the menu and start immediately
  --external-updates    Leave updates to the launcher (or RERA21_EXTERNAL_UPDATES=1)
  --speed N             Playback gear 0..{MAX_SPEED} (campaign {DEFAULT_CAMPAIGN_SPEED}, skirmish {DEFAULT_SPEED}, {MAX_SPEED} unlimited)
  --faction N           Player side 0..1 (ra2) or 0..2 (yuri). Defaults to the campaign side or {DEFAULT_FACTION}
  --frames N            Exit after N presented frames
  --present-mode MODE   Surface present mode: fifo, mailbox, immediate, fifo_relaxed,
                        auto_vsync or auto_no_vsync (default: fifo; or RERA21_PRESENT_MODE)
  --receipt PATH        Write a JSON profile receipt (including unsupported present modes)
  --offscreen           Draw without a window (requires --frames). One step per frame by default.
                        Use '0 realtime' in --script for the live clock and submission timestamps.
  --snapshot PATH       Write a PNG snapshot path when frames complete
  --script PATH         Optional scripted input path
  --seed N              Match seed (interactive: fresh per start; --frames: map CRC)
  -h, --help            Show this help

Asset roots (first match wins):
  1. repeated --assets DIR
  2. RERA21_ASSETS (std::env::split_paths)
  3. saved game data for the selected profile
  4. interactive setup offers a local scan. Direct and scripted runs use
     existing ./assets, ./game, and assets/game beside the executable
"
    );
}

#[cfg(test)]
mod tests;
