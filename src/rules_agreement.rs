//! Shared multiplayer rules agreement over the process's frozen sources.

use crate::assets::asset_manager::AssetManager;
use crate::rules::process_owner::NativeRulesProcessOwner;
use crate::util::mod_definition::ResourceConfig;

#[derive(Clone)]
pub struct AgreedIni {
    pub id: String,
    pub name: String,
    pub digest: Option<String>,
    pub optional: bool,
}

/// Inputs owned by the launch and its process rules registry.
pub struct RulesAgreement<'a> {
    pub rules: &'a NativeRulesProcessOwner,
    pub assets: &'a AssetManager,
    pub resources: &'a ResourceConfig,
    pub agreed_ares: crate::util::ares_launch::AresSetting,
    pub startup_kratos: bool,
    pub startup_npatch: bool,
    pub startup_npatch_fixes: bool,
    pub tiles_digest: Option<String>,
    pub mod_digest: Option<[u8; 32]>,
    pub additions_digest: Option<String>,
}

impl RulesAgreement<'_> {
    /// Build agreement inputs from the same resolved process sources as the client.
    pub fn from_sources<'a>(
        rules: &'a NativeRulesProcessOwner,
        assets: &'a AssetManager,
        resources: &'a ResourceConfig,
        rules_keep_ares_off: bool,
        startup_kratos: bool,
        startup_npatch: bool,
        startup_npatch_fixes: bool,
    ) -> Result<RulesAgreement<'a>, String> {
        let mod_digest = resources
            .mod_folder
            .as_deref()
            .map(|dir| {
                crate::mod_files::read_for_match(dir)
                    .map(|checked| checked.found.digest())
                    .map_err(|error| format!("the mod's files could not be read: {error}"))
            })
            .transpose()?;
        let additions_digest = if let Some(dir) = resources.mod_folder.as_deref() {
            let mut names = Vec::from(assets.ini_roots().files().map(str::to_owned));
            names.extend(crate::map::theater::theater_ini_names(assets));
            crate::mod_additions::MapAdditions::read(dir, &names)?
                .map(|additions| additions.digest())
        } else {
            None
        };
        Ok(RulesAgreement {
            rules,
            assets,
            resources,
            agreed_ares: assets
                .ares_setting()
                .where_it_decides(assets.auto_mounts_ares(), rules_keep_ares_off),
            startup_kratos,
            startup_npatch,
            startup_npatch_fixes,
            tiles_digest: assets
                .mod_selected()
                .then(|| crate::map::theater::changed_tiles(assets).digest)
                .flatten(),
            mod_digest,
            additions_digest,
        })
    }

    pub fn rules_digest_reading(
        &self,
        mode: &str,
        ai_file: crate::rules::retail_sources::AiFile,
    ) -> Result<String, String> {
        let (rules, assets) = (self.rules, self.assets);
        let mut digests: Vec<Option<String>> = self
            .agreed_inis(rules, assets, &[mode], true, ai_file)?
            .into_iter()
            .flatten()
            .map(|ini| ini.digest)
            .collect();
        // VERA: and, with a mod selected, the tiles the game folder changes;
        // none add an absent digest, as the original game does.
        digests.push(self.tiles_digest.clone());
        // v2 includes the independent high-bridge deck calculation.
        let mut bytes = b"VERA20k rules agreement v2\0".to_vec();
        // VERA: the Options switches played, which the digested sources
        // leave out; none adds nothing.
        if let Some(crc) = rules.personal_rules_compatibility_crc() {
            bytes.extend_from_slice(b"personal rules\0");
            bytes.extend_from_slice(&crc.to_le_bytes());
        }
        for digest in digests {
            bytes.push(u8::from(digest.is_some()));
            if let Some(digest) = digest {
                bytes.extend_from_slice(digest.as_bytes());
            }
        }
        // Whether Ares plays (`rules::ares_switch`) follows these sources and
        // the map, which the map agreement covers, and whether the game is an
        // Ares game: the selected mod mounted `ares.mix`, or the player's Ares
        // setting is On (including a selected mod requiring Ares). Such a game adds the byte, so the same files read
        // with and without Ares never agree; with no mod selected and the
        // setting on Auto the installed archive is ignored and adds nothing.
        if assets.ships_ares() {
            bytes.push(1);
        }
        // VERA: the player's Ares setting where it decides which game this
        // is (`Self::agreed_ares_setting`): On, unless Auto mounts `ares.mix`
        // for it too, and Off only when Auto would or these Rules hold an
        // Ares key. Auto, and a setting that opens the game Auto opens, adds
        // nothing. Off also keeps a mode's or a map's Ares key from turning
        // Ares on, which only a match that reads one notices: its start
        // compares whether Ares plays
        // (`shell_network_setup::agreement::start_rules`).
        match self.agreed_ares {
            crate::util::ares_launch::AresSetting::Auto => {}
            // On without a mod can play with or without the installation's
            // `ares.mix`; which one is part of the game.
            crate::util::ares_launch::AresSetting::On => {
                bytes.extend_from_slice(b"ares on\0");
                bytes.push(u8::from(assets.ares_mix_mounted()));
            }
            crate::util::ares_launch::AresSetting::Off => bytes.extend_from_slice(b"ares off\0"),
        }
        if self.startup_kratos {
            bytes.extend_from_slice(b"kratos on\0");
        }
        // VERA: what the NPatch launch setting made the startup rules play,
        // which the digested sources leave out: On adds both, Off disables
        // both, and Auto follows the data. A peer whose same files play the
        // other answer must not agree.
        if self.startup_npatch {
            bytes.extend_from_slice(b"npatch features on\0");
        }
        if self.startup_npatch_fixes {
            bytes.extend_from_slice(b"npatch fixes on\0");
        }
        // VERA: RA2 mode (docs/ra2-mode.md) also plays RA2's rules in the
        // simulation (`util::ra2_launch`), which its INI roots alone do not
        // show: config.toml can name the same roots without it. Off adds
        // nothing, so a game without it keeps its digest.
        if crate::util::ra2_launch::enabled() {
            bytes.extend_from_slice(b"ra2 mode\0");
        }
        // mod.ini's display metadata is deliberately absent from the mod-file
        // digest. Its effective loading declarations still select what plays;
        // compare the frozen choice, not the mutable manifest on disk.
        if let Some(selection) = self.resource_selection(assets) {
            bytes.extend_from_slice(b"resource selection\0");
            bytes.push(u8::from(selection.requires_ares));
            bytes.extend_from_slice(self.agreed_ares.ini_value().as_bytes());
            bytes.push(0);
            for name in selection.roots.iter().chain(&selection.archives) {
                bytes.extend_from_slice(name.as_bytes());
                bytes.push(0);
            }
        }
        // VERA: with a mod in use, its other files too (art, maps, archives),
        // so players whose copies of a mod differ never start a match. Without
        // a mod this adds nothing.
        if let Some(digest) = self.mod_digest {
            bytes.extend_from_slice(b"mod files\0");
            bytes.extend_from_slice(&digest);
        }
        // VERA: and the map additions the matches play, as this process read
        // them. A game that does not add them, such as an older release with
        // the same files, never agrees with one that does.
        if let Some(digest) = &self.additions_digest {
            bytes.extend_from_slice(b"map additions\0");
            bytes.extend_from_slice(digest.as_bytes());
        }
        Ok(crate::util::sha256::sha256_hex(&bytes))
    }
    pub fn resource_selection(
        &self,
        assets: &AssetManager,
    ) -> Option<crate::rules_parts::ResourceSelection> {
        let roots = assets.ini_roots();
        let archives = &self.resources.archives;
        let stock_archives = crate::util::archive_names::ArchiveNames::default();
        let archive_names = [
            (
                archives.expansion_prefix.as_str(),
                stock_archives.expansion_prefix.as_str(),
            ),
            (
                archives.map_prefix.as_str(),
                stock_archives.map_prefix.as_str(),
            ),
            (
                archives.multiplayer.as_str(),
                stock_archives.multiplayer.as_str(),
            ),
            (archives.theme.as_str(), stock_archives.theme.as_str()),
            (
                archives.movie_prefix.as_str(),
                stock_archives.movie_prefix.as_str(),
            ),
        ];
        let chosen = self.resources.requires_ares
            || !roots.agreed_files_are_stock()
            || archive_names
                .iter()
                .any(|(name, stock)| !name.eq_ignore_ascii_case(stock));
        chosen.then(|| crate::rules_parts::ResourceSelection {
            requires_ares: self.resources.requires_ares,
            roots: roots.agreed_files().map(str::to_ascii_lowercase).into(),
            archives: archive_names
                .iter()
                .map(|(name, _)| name.to_ascii_lowercase())
                .collect(),
        })
    }
    pub fn agreed_inis(
        &self,
        rules: &crate::rules::process_owner::NativeRulesProcessOwner,
        assets: &AssetManager,
        modes: &[&str],
        switches: bool,
        ai_file: crate::rules::retail_sources::AiFile,
    ) -> Result<Vec<Vec<AgreedIni>>, String> {
        use crate::rules::ini_parser::IniFile;
        use crate::rules::retail_sources::{select_ai_ini, select_mode_ini};
        let roots = assets.ini_roots();
        let ai = select_ai_ini(assets, ai_file)?;
        let [root, langrule, art] = rules.multiplayer_source_digests();
        let root = if switches {
            root
        } else {
            Some(rules.selected_rules_root().multiplayer_digest())
        };
        let ini = |id: &str, name: &str, digest, optional| AgreedIni {
            id: id.to_owned(),
            name: name.to_owned(),
            digest,
            optional,
        };
        let before_mode = [
            ini("rules", roots.rules(), root, false),
            ini("langrule", "langrule.ini", langrule, true),
            ini("art", roots.art(), art, false),
            ini("ai", roots.ai(), Some(ai.multiplayer_digest()), false),
        ];
        // VERA: a theater INI's tilesets decide every cell's land and height.
        // One that is absent or does not parse fails that theater's load.
        // A mod's game agrees on the INIs it reads. The original game (no
        // mod selected) agrees on the copies a retail install ships, whatever
        // its folder supplies: a network match reads those and the original
        // tiles when its map names no other tile
        // (`loading::init::load_match_theater`), and one whose map does
        // agrees on the folder's terrain at its start
        // (`Self::match_terrain_digest`).
        let shipped = (!assets.mod_selected())
            .then(|| crate::rules::retail_sources::ShippedInis::new(assets));
        let theaters: Vec<AgreedIni> = crate::map::theater::theater_ini_names(assets)
            .into_iter()
            .map(|name| {
                let bytes = match &shipped {
                    Some(shipped) => shipped.used(&name).and_then(|used| used.shipped_bytes()),
                    None => assets.installed_file(&name).map(|(_, bytes)| bytes),
                };
                // VERA's tile-picture key does not count
                // (`retail_sources::vera_drawing_keys`).
                let digest = bytes.and_then(|bytes| {
                    IniFile::from_bytes(bytes).ok().map(|ini| {
                        ini.multiplayer_digest_without(crate::map::theater::VERA_THEATER_KEYS)
                    })
                });
                AgreedIni {
                    id: format!("theater:{}", name.to_ascii_lowercase()),
                    name,
                    digest,
                    optional: false,
                }
            })
            .collect();
        modes
            .iter()
            .map(|mode| {
                let selected_mode = select_mode_ini(assets, Some(*mode))?;
                let mut inis = before_mode.to_vec();
                inis.push(ini(
                    "mode",
                    *mode,
                    selected_mode.as_ref().map(IniFile::multiplayer_digest),
                    true,
                ));
                inis.extend(theaters.iter().cloned());
                Ok(inis)
            })
            .collect()
    }
}
