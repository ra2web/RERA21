//! Recognize conventional metadata and content. Extension markers are warnings,
//! never permission to extract a binary or start a third-party launcher.
use super::{Checked, ProfileId};
use rera21_assets::{ini::Ini, mix};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

// Use the same byte budget as the INI parser before allocating a member buffer.
const MAX_INI: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Inspection {
    pub name: Option<String>,
    pub version: Option<String>,
    pub extensions: BTreeSet<&'static str>,
    pub content: BTreeSet<&'static str>,
    classic: bool,
    expansion: bool,
}

impl Inspection {
    pub fn profile(&self) -> Option<ProfileId> {
        match (self.classic, self.expansion) {
            (false, true) => Some(ProfileId::Yuri),
            (true, false) => Some(ProfileId::Ra2),
            _ => None,
        }
    }

    pub fn marker(&mut self, name: &str) {
        match name {
            "ares.dll" | "ares.mix" | "ares.ini" => {
                self.extensions.insert("Ares");
            }
            "phobos.dll" | "phobos.ini" | "phobos.mix" => {
                self.extensions.insert("Phobos");
            }
            _ => (),
        }
    }

    fn classify(&mut self, name: &str) {
        let Some((stem, ext)) = name.rsplit_once('.') else {
            return;
        };
        if matches!(
            stem,
            "rulesmd"
                | "artmd"
                | "aimd"
                | "battlemd"
                | "missionmd"
                | "ra2md"
                | "thememd"
                | "soundmd"
                | "evamd"
                | "ra2mo"
                | "rulesmo"
                | "artmo"
                | "aimo"
                | "battlemo"
        ) || name.ends_with(".yrm")
            || (ext == "mix"
                && [
                    "expandmd", "ecachemd", "elocalmd", "expandmo", "ecachemo", "elocalmo",
                ]
                .iter()
                .any(|prefix| stem.starts_with(prefix)))
        {
            self.expansion = true;
        }
        if matches!(stem, "rules" | "art" | "ai" | "battle" | "mission" | "ra2")
            && matches!(ext, "ini" | "csf")
        {
            self.classic = true;
        }
        if matches!(
            stem,
            "battle"
                | "battlemd"
                | "mission"
                | "missionmd"
                | "campaign"
                | "maps01"
                | "maps02"
                | "mapsmd03"
                | "mapsmo03"
        ) {
            self.content.insert("Campaign");
        }
        if matches!(
            stem,
            "art" | "artmd" | "artmo" | "cameo" | "cameomd" | "conquer" | "conquermd"
        ) || stem.starts_with("ecache")
        {
            self.content.insert("Art");
        }
        if matches!(
            stem,
            "audio" | "audiomd" | "sound" | "soundmd" | "theme" | "thememd" | "speech" | "speechmd"
        ) {
            self.content.insert("Audio");
        }
        if matches!(stem, "ui" | "uimd" | "mouse" | "mousemd") || stem.starts_with("sidec") {
            self.content.insert("UI");
        }
        self.content.insert(match ext {
            "mix" => "MIX",
            "csf" => "CSF",
            "map" | "mpr" | "yrm" | "pkt" => "Maps",
            "bag" | "idx" | "wav" => "Audio",
            "ini" => "INI",
            "fnt" | "txt" => "UI",
            _ => "Art",
        });
    }

    pub fn inspect(&mut self, key: &str, path: &Path, size: u64) -> Checked<()> {
        let name = key.rsplit('/').next().unwrap_or(key);
        self.classify(name);
        if name.ends_with(".mix") {
            let mut file = File::open(path)?;
            // The MIX parser only needs the header, never the whole archive.
            let mut header = vec![0; 787_000.min(size as usize)];
            file.read_exact(&mut header)?;
            let entries =
                mix::parse_index(&header, size as usize).map_err(|e| format!("{name}: {e}"))?;
            // Empty, well-formed containers are valid placeholders in mod packages.
            for item in [
                "rules.ini",
                "rulesmd.ini",
                "art.ini",
                "artmd.ini",
                "ai.ini",
                "aimd.ini",
                "battle.ini",
                "battlemd.ini",
                "mission.ini",
                "missionmd.ini",
                "ra2.csf",
                "ra2md.csf",
                "multimd.pkt",
                "multi.pkt",
                "campaign.json",
                "audio.bag",
                "thememd.ini",
                "theme.ini",
                "cameo.mix",
                "cameomd.mix",
                "conquer.mix",
                "conquermd.mix",
                "modcd.ini",
                "ares.ini",
                "phobos.ini",
            ] {
                let id = mix::hash_filename(item);
                let Some(entry) = entries.iter().find(|e| e.id == id) else {
                    continue;
                };
                self.marker(item);
                self.classify(item);
                if matches!(
                    item,
                    "rules.ini" | "rulesmd.ini" | "art.ini" | "artmd.ini" | "modcd.ini"
                ) {
                    file.seek(SeekFrom::Start(entry.offset as u64))?;
                    self.ini(item, &mut file, entry.len)?;
                }
            }
        } else if name.ends_with(".ini") {
            self.ini(name, &mut File::open(path)?, size as usize)?;
        }
        Ok(())
    }

    fn ini(&mut self, name: &str, file: &mut File, size: usize) -> Checked<()> {
        if size > MAX_INI {
            return Err(format!("INI too large: {name}").into());
        }
        let mut bytes = vec![0; size];
        file.read_exact(&mut bytes)?;
        let ini = Ini::parse(&bytes).map_err(|e| format!("{name}: {e}"))?;
        if matches!(
            name,
            "rules.ini" | "rulesmd.ini" | "art.ini" | "artmd.ini" | "ai.ini" | "aimd.ini"
        ) && (bytes.contains(&0) || !ini.sections().any(|(s, _)| !s.is_empty()))
        {
            return Err(format!("Invalid INI sections: {name}").into());
        }
        if name == "modcd.ini" {
            let field = |key| {
                ini.get_text("General", key)
                    .filter(|s| s.len() <= 1024)
                    .map(std::borrow::Cow::into_owned)
            };
            self.name = field("Name").or_else(|| self.name.take());
            self.version = field("Version").or_else(|| self.version.take());
        }
        for (section, keys) in ini.sections() {
            if section.eq_ignore_ascii_case("Ares")
                || section.eq_ignore_ascii_case("#include")
                || keys.iter().any(|(k, _)| {
                    k.eq_ignore_ascii_case("Prerequisite.Lists")
                        || k.eq_ignore_ascii_case("Survivor.RookiePassengerChance")
                })
            {
                self.extensions.insert("Ares");
            }
            if section.eq_ignore_ascii_case("Phobos")
                || section.eq_ignore_ascii_case("ShieldTypes")
                || section.eq_ignore_ascii_case("AttachEffectTypes")
                || keys.iter().any(|(k, _)| {
                    k.eq_ignore_ascii_case("ShieldType")
                        || k.eq_ignore_ascii_case("AttachEffect.AttachTypes")
                })
            {
                self.extensions.insert("Phobos");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod mental_omega_tests {
    use super::Inspection;
    #[test]
    fn mental_omega_expansion_archives_select_yuri_profile() {
        let mut inspection = Inspection::default();
        for name in [
            "expandmo94.mix",
            "expandmo99.mix",
            "mapsmo03.mix",
            "Ares.dll",
        ] {
            inspection.classify(&name.to_ascii_lowercase());
        }
        assert_eq!(inspection.profile(), Some(crate::library::ProfileId::Yuri));
        assert!(inspection.extensions.contains("Ares"));
        assert!(inspection.content.contains("Maps"));
    }
}
