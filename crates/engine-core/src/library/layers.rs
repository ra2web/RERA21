//! A logical name resolves to exactly one region for reads, header probes and streaming.

use super::{CampaignMeta, DiskFile, Layer, Library};
#[cfg(not(target_arch = "wasm32"))]
use super::{
    MAX_BYTES, MAX_DEPTH, MAX_ENTRIES, ProfileId, is_md_pack, is_side_mix, normalize_logical_path,
    path_has_traversal_component,
};
use rera21_assets::mix::hash_filename;
#[cfg(not(target_arch = "wasm32"))]
use sha2::{Digest, Sha256};
use std::{cell::OnceCell, path::Path};
#[cfg(not(target_arch = "wasm32"))]
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
};

pub(super) struct Region<'a> {
    pub path: &'a Path,
    pub offset: u64,
    pub len: u64,
    pub campaign: Option<&'a CampaignMeta>,
}

impl Library {
    pub(super) fn resolve(&self, key: &str) -> Option<Region<'_>> {
        // Keep player preferences separate even if a full installation was imported.
        if crate::mods::is_setting(leaf(key)) {
            return self.base.resolve(key, &OnceCell::new());
        }
        let id = OnceCell::new();
        self.layers().find_map(|layer| layer.resolve(key, &id))
    }

    /// Only desktop MOD saves use a full installation fingerprint.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn content_digest(&self) -> Result<[u8; 32], String> {
        Err("The browser build does not support MOD saves".into())
    }

    /// One fingerprint per mounted session, independent of absolute paths,
    /// filesystem iteration order, current side and the user's preferences.
    /// Hash sources lazily so a normal launch does not read the entire install.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn content_digest(&self) -> Result<[u8; 32], String> {
        if let Some(digest) = self.digest.get() {
            return Ok(*digest);
        }
        let mut hash = Sha256::new();
        hash.update(b"rera21-content-v1\0");
        hash.update(self.profile().name());
        let mut buffer = vec![0_u8; 128 * 1024];
        for layer in self.layers() {
            let mut entries: Vec<_> = layer
                .by_name
                .iter()
                .filter(|(name, _)| {
                    let name = leaf(name);
                    !crate::mods::is_setting(name)
                        && (self.profile().allow_md() || !is_md_pack(name))
                        && (crate::mods::asset_name(name)
                            || self.profile().required().contains(&name)
                            || self.profile().base().contains(&name))
                })
                .collect();
            entries.sort_unstable_by_key(|(name, _)| *name);
            hash.update((entries.len() as u64).to_le_bytes());
            for (name, file) in entries {
                hash.update((name.len() as u64).to_le_bytes());
                hash.update(name.as_bytes());
                hash.update(file.size.to_le_bytes());
                let meta = crate::mods::metadata(&file.path).map_err(|e| e.to_string())?;
                if !meta.is_file() || meta.len() != file.size {
                    return Err(format!("Content changed while mounted: {name}"));
                }
                let mut input = File::open(&file.path)
                    .map_err(|e| e.to_string())?
                    .take(file.size);
                while input.limit() > 0 {
                    let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
                    if n == 0 {
                        return Err(format!("Incomplete content: {name}"));
                    }
                    hash.update(&buffer[..n]);
                }
            }
        }
        let digest = hash.finalize().into();
        let _ = self.digest.set(digest);
        Ok(digest)
    }
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

const SIDES: [&[&str]; 2] = [
    &["sidec01md.mix", "sidec01.mix", "sidenc01.mix"],
    &["sidec02md.mix", "sidec02.mix", "sidenc02.mix"],
];

impl Layer {
    pub(super) fn file(&self, key: &str) -> Option<&DiskFile> {
        self.by_name
            .get(key)
            .or_else(|| self.by_name.get(self.aliases.get(key)?))
    }

    fn resolve<'a>(&'a self, key: &str, id: &OnceCell<u32>) -> Option<Region<'a>> {
        let campaign = self.campaign_meta.get(key);
        if campaign.is_none()
            && !key.ends_with(".mix")
            && let Some(file) = self.file(key)
        {
            return Some(Region {
                path: &file.path,
                offset: 0,
                len: file.size,
                campaign,
            });
        }
        let found = self.archive.region(*id.get_or_init(|| hash_filename(key)));
        let (source, offset, len) = found.or_else(|| {
            let base = leaf(key);
            if base == key {
                return None;
            }
            if let Some(region) = self.archive.region(hash_filename(&key.replace('/', "\\"))) {
                return Some(region);
            }
            if key.starts_with("campaign/") {
                return None;
            }
            self.archive.region(hash_filename(base))
        })?;
        Some(Region {
            path: &self.sources.get(source as usize)?.path,
            offset: offset as u64,
            len: len as u64,
            campaign,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn open_mod(root: &Path, profile: ProfileId) -> Result<Self, String> {
        let mut layer = Self::empty(profile);
        if path_has_traversal_component(root)
            || !crate::mods::metadata(root)
                .map_err(|e| e.to_string())?
                .is_dir()
        {
            return Err("Expected a mod directory".into());
        }
        let mut seen = 0;
        layer.index_directory(root, root, 0, &mut seen)?;
        if layer.by_name.is_empty() {
            return Err("No compatible mod data found".into());
        }
        layer.mount_mod_archives()?;
        layer.set_sprite_archive(None)?;
        layer.load_campaign_maps()?;
        layer.supplies_audio_bank = layer.resolve("audio.bag", &OnceCell::new()).is_some();
        layer.select_mod_side(0)?;
        Ok(layer)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn index_directory(
        &mut self,
        root: &Path,
        dir: &Path,
        depth: usize,
        seen: &mut usize,
    ) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("Mod folder nesting limit exceeded".into());
        }
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            *seen += 1;
            if *seen > MAX_ENTRIES {
                return Err("Mod folder entry limit exceeded".into());
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || name.eq_ignore_ascii_case("__MACOSX") {
                continue;
            }
            let path = entry.path();
            let meta = crate::mods::metadata(&path).map_err(|e| e.to_string())?;
            if meta.is_dir() {
                self.index_directory(root, &path, depth + 1, seen)?;
                continue;
            }
            let name = name.to_ascii_lowercase();
            let size = meta.len();
            if !crate::mods::asset_name(&name) || (!self.profile.allow_md() && is_md_pack(&name)) {
                continue;
            }
            if size > MAX_BYTES as u64 {
                return Err(format!("Mod file too large: {name}"));
            }
            if size == 0 && name.ends_with(".mix") {
                continue;
            }
            let key = path
                .strip_prefix(root)
                .ok()
                .and_then(Path::to_str)
                .and_then(normalize_logical_path)
                .ok_or("Invalid mod path")?;
            // Keep full paths addressable. For unqualified names prefer the root,
            // then the shallowest path and a deterministic case-folded name.
            if key != name && !key.starts_with("campaign/") {
                let better = self
                    .aliases
                    .get(&name)
                    .is_none_or(|old| (depth, &key) < (old.matches('/').count(), old));
                if better {
                    self.aliases.insert(name, key.clone());
                }
            }
            if self.by_name.insert(key, DiskFile { path, size }).is_some() {
                return Err("Duplicate mod resource path".into());
            }
        }
        Ok(())
    }

    fn mount_names(&mut self, names: &[&str]) -> Result<(), String> {
        for name in names {
            self.mount_named(name)?;
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn mount_mod_archives(&mut self) -> Result<(), String> {
        // Numbered expansions register from 99 down to 00. Cache and local
        // archives follow the masters. Wildcard groups use stable name order.
        self.mount_names(&["langmd.mix", "language.mix"])?;
        let prefixes: &[&str] = match self.profile {
            ProfileId::Ra2 => &["expand"],
            // Mental Omega keeps Yuri's profile but uses its own expansion family.
            ProfileId::Yuri => &["expandmd", "expandmo"],
        };
        for prefix in prefixes {
            for number in (0..=99).rev() {
                self.mount_named(&format!("{prefix}{number:02}.mix"))?;
            }
        }
        let names: BTreeSet<_> = self
            .by_name
            .keys()
            .map(|p| leaf(p))
            .filter(|n| n.ends_with(".mix") && !is_side_mix(n) && !n.starts_with("sidenc"))
            .map(str::to_owned)
            .collect();
        self.mount_names(&[
            "ra2md.mix",
            "ra2.mix",
            "cachemd.mix",
            "cache.mix",
            "localmd.mix",
            "local.mix",
            "audiomd.mix",
            "audio.mix",
        ])?;
        for family in ["ecache", "elocal", "ecachemo", "elocalmo"] {
            for name in names.iter().filter(|n| n.starts_with(family)) {
                self.mount_named(name)?;
            }
        }
        self.mount_names(&[
            "conqmd.mix",
            "genermd.mix",
            "generic.mix",
            "isogenmd.mix",
            "isogen.mix",
            "conquer.mix",
            "cameomd.mix",
            "cameo.mix",
        ])?;
        for name in &names {
            self.mount_top(name)?;
        }
        // A standalone package may also wrap named archives. Probe only their
        // indexes and retain offsets into the original file.
        for master in self.profile.required().iter().chain(self.profile.base()) {
            self.mount_nested(self.profile.nested_for(master))?;
        }
        self.mount_nested(self.profile.nested_prefer())?;
        self.mount_nested(self.profile.terrain_nested())?;
        Ok(())
    }

    pub(super) fn select_mod_side(&mut self, faction: u8) -> Result<(), String> {
        let selected = usize::from(faction != 0);
        for (index, names) in SIDES.iter().enumerate() {
            for name in *names {
                self.archive.set_active(name, index == selected);
            }
        }
        self.mount_names(SIDES[selected])
    }
}
