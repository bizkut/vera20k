//! Shared selection of the mod and resources used by a launch.

use std::path::{Path, PathBuf};

use crate::assets::asset_manager::MediaArchiveMode;
use crate::util::ares_launch::AresSetting;
use crate::util::config::PathsConfig;
use crate::util::ini_roots::IniRootConfig;
use crate::util::kratos_launch::KratosSetting;
use crate::util::mod_definition::{ModDefinition, ResourceConfig};
use crate::util::mod_package::ModFolder;

/// A selected mod. Keep this alive while using its prepared files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMod {
    pub folder: String,
    /// Original folder, not the temporary assembled package.
    pub source_dir: PathBuf,
    pub dir: ModFolder,
    pub title: String,
    definition: ModDefinition,
}

/// A selection failure, kept structured so the client can localize it.
#[derive(Debug)]
pub enum ResolveError {
    NotFound {
        wanted: String,
        mods_dir: PathBuf,
    },
    NeedsNewer {
        title: String,
        needs: String,
        version: &'static str,
    },
    Other(String),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { wanted, mods_dir } => write!(
                f,
                "Mod {wanted:?} is not a folder in {}",
                mods_dir.display()
            ),
            Self::NeedsNewer {
                title,
                needs,
                version,
            } => write!(f, "Mod {title} needs VERA20k {needs}; this is {version}"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ResolveError {}

/// Find one plain folder name, case-insensitively.
pub fn find_folder(mods_dir: &Path, name: &str) -> Option<(String, PathBuf)> {
    let mut components = Path::new(name).components();
    let plain = matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
        && !name.contains(['/', '\\']);
    if !plain {
        return None;
    }
    let dir = crate::util::case_insensitive_path::find(mods_dir, name)
        .filter(|path| crate::util::file_system::is_dir(path))?;
    let folder = dir.file_name()?.to_str()?.to_owned();
    Some((folder, dir))
}

/// Resolve and prepare a selected mod, without claiming a client start record.
pub fn resolve(
    paths: &PathsConfig,
    wanted: &str,
    prepared: Option<&Path>,
) -> Result<ActiveMod, ResolveError> {
    let mods_dir = paths.mods_dir();
    let (folder, dir) = find_folder(&mods_dir, wanted).ok_or_else(|| ResolveError::NotFound {
        wanted: wanted.to_owned(),
        mods_dir,
    })?;
    resolve_folder_inner(folder, dir, prepared)
}

/// Select an administrator-supplied absolute mod folder.
pub fn resolve_folder(dir: &Path) -> Result<ActiveMod, ResolveError> {
    if !dir.is_absolute() || !crate::util::file_system::is_dir(dir) {
        return Err(ResolveError::Other(format!(
            "Mod folder is unavailable or not absolute: {}",
            dir.display()
        )));
    }
    let folder = dir
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            ResolveError::Other(format!("Mod folder has no valid name: {}", dir.display()))
        })?
        .to_owned();
    resolve_folder_inner(folder, dir.to_owned(), None)
}

fn resolve_folder_inner(
    folder: String,
    dir: PathBuf,
    prepared: Option<&Path>,
) -> Result<ActiveMod, ResolveError> {
    let source_dir = if dir.is_absolute() {
        dir.clone()
    } else {
        std::env::current_dir()
            .map_err(|error| ResolveError::Other(format!("Cannot resolve mod folder: {error}")))?
            .join(&dir)
    };
    let dir = match prepared {
        Some(path) if path.is_absolute() && crate::util::file_system::is_dir(path) => {
            ModFolder::loose(path.to_owned())
        }
        Some(_) => {
            return Err(ResolveError::Other(format!(
                "The prepared files for {folder} are unavailable"
            )));
        }
        None => ModFolder::open(&dir, None).map_err(|error| {
            ResolveError::Other(format!(
                "Could not load mod {folder}: {error}\n\nThis start uses the original game."
            ))
        })?,
    };
    let info = ModDefinition::read(&dir).map_err(ResolveError::Other)?;
    let title = info.title(&folder);
    let version = env!("CARGO_PKG_VERSION");
    if let Some(needs) = info
        .needs
        .as_deref()
        .filter(|needs| !crate::util::version::version_serves(version, needs))
    {
        return Err(ResolveError::NeedsNewer {
            title,
            needs: needs.to_owned(),
            version,
        });
    }
    Ok(ActiveMod {
        folder,
        source_dir,
        dir,
        title,
        definition: info,
    })
}

/// Resolve resource declarations and extension settings for the selected mod.
pub fn resources_for(
    active: Option<&ActiveMod>,
    base: &IniRootConfig,
    media_mode: MediaArchiveMode,
    setting: AresSetting,
    kratos: KratosSetting,
) -> Result<(ResourceConfig, AresSetting, KratosSetting), String> {
    let resources = match active {
        Some(active) => crate::assets::asset_manager::mod_resources_for_media(
            &active.dir,
            &active.definition,
            base,
            media_mode,
        )
        .map_err(|error| format!("{}: {error}", active.title))?,
        None => ResourceConfig::from_ini(base.clone()),
    };
    let setting = resources
        .effective_ares(setting)
        .map_err(|error| match active {
            Some(active) => format!("{}: {error}", active.title),
            None => error,
        })?;
    let kratos = resources
        .effective_kratos(kratos)
        .map_err(|error| match active {
            Some(active) => format!("{}: {error}", active.title),
            None => error,
        })?;
    Ok((resources, setting, kratos))
}

/// The title and version a mod declares, with its folder as fallback.
pub fn name_and_version(dir: &Path, folder: &str) -> (String, String) {
    let info = ModDefinition::read(dir).unwrap_or_default();
    (
        info.name.unwrap_or_else(|| folder.to_owned()),
        info.version.unwrap_or_default(),
    )
}
/// A name that file managers and tools leave in folders, never a mod's own.
pub fn left_by_a_system(name: &str) -> bool {
    name.starts_with('.')
        // `__MACOSX`: what a zip made on a Mac leaves when Windows unpacks it.
        || ["Thumbs.db", "desktop.ini", "__MACOSX"]
            .iter()
            .any(|left| name.eq_ignore_ascii_case(left))
}

/// The selected sources needed to reopen a replay without consulting config.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReplayAssetSelection {
    source_dir: Option<PathBuf>,
    mod_digest: Option<[u8; 32]>,
    manifest_digest: Option<String>,
    roots: crate::util::ini_roots::IniRoots,
    archives: crate::util::archive_names::ArchiveNames,
    media_mode: MediaArchiveMode,
    ares: AresSetting,
    kratos: KratosSetting,
    npatch: crate::util::npatch_launch::NpatchSetting,
    ra2: bool,
    ini_sources: Vec<(String, Option<Vec<String>>)>,
}

impl ReplayAssetSelection {
    pub fn source_dir(&self) -> Option<&Path> {
        self.source_dir.as_deref()
    }
    pub fn ares(&self) -> AresSetting {
        self.ares
    }
    pub fn kratos(&self) -> KratosSetting {
        self.kratos
    }
    pub fn npatch(&self) -> crate::util::npatch_launch::NpatchSetting {
        self.npatch
    }
    pub fn ra2(&self) -> bool {
        self.ra2
    }

    /// Capture the manager's frozen choices and the original mod folder.
    pub fn capture(
        assets: &crate::assets::asset_manager::AssetManager,
        source_dir: Option<&Path>,
        media_mode: MediaArchiveMode,
    ) -> Result<Self, String> {
        if assets.mod_selected() != source_dir.is_some() {
            return Err("the original mod folder is required for replay recording".into());
        }
        if source_dir.is_some_and(|dir| !dir.is_absolute()) {
            return Err("the replay mod folder must be absolute".into());
        }
        let mod_digest = assets
            .mod_dir()
            .map(|dir| {
                crate::mod_files::read_for_match(dir)
                    .map(|files| files.found.digest())
                    .map_err(|error| format!("cannot read replay mod files: {error}"))
            })
            .transpose()?;
        let manifest_digest = assets
            .mod_dir()
            .map(replay_manifest_digest)
            .transpose()?
            .flatten();
        Ok(Self {
            source_dir: source_dir.map(Path::to_path_buf),
            mod_digest,
            manifest_digest,
            roots: assets.ini_roots().clone(),
            archives: assets.archive_names().clone(),
            media_mode,
            ares: assets.ares_setting(),
            kratos: assets.kratos_setting(),
            npatch: assets.npatch_setting(),
            ra2: crate::util::ra2_launch::enabled(),
            ini_sources: replay_ini_sources(assets),
        })
    }

    /// Reopen the original package, refusing changed or missing gameplay files.
    pub fn open(
        &self,
        retail_dir: &Path,
    ) -> Result<crate::assets::asset_manager::AssetManager, String> {
        let previous_ra2 = crate::util::ra2_launch::enabled();
        crate::util::ra2_launch::set(self.ra2);
        let opened = self.open_selected(retail_dir);
        if opened.is_err() {
            crate::util::ra2_launch::set(previous_ra2);
        }
        opened
    }

    fn open_selected(
        &self,
        retail_dir: &Path,
    ) -> Result<crate::assets::asset_manager::AssetManager, String> {
        let active = self
            .source_dir
            .as_deref()
            .map(resolve_folder)
            .transpose()
            .map_err(|error| error.to_string())?;
        if let Some(active) = &active {
            if replay_manifest_digest(&active.dir)? != self.manifest_digest {
                return Err("replay mod.ini has changed".into());
            }
            let digest = crate::mod_files::read_for_match(&active.dir)
                .map_err(|error| format!("cannot read replay mod files: {error}"))?
                .found
                .digest();
            if Some(digest) != self.mod_digest {
                return Err("replay mod files have changed".into());
            }
        } else if self.mod_digest.is_some() {
            return Err("replay mod folder is missing".into());
        }
        let resources = if let Some(active) = &active {
            Some(
                crate::assets::asset_manager::mod_resources_for_media(
                    &active.dir,
                    &active.definition,
                    &IniRootConfig::default(),
                    self.media_mode,
                )
                .map_err(|error| format!("cannot reopen replay mod: {error}"))?,
            )
        } else {
            None
        };
        let mut assets = crate::assets::asset_manager::AssetManager::with_mod_and_ares(
            retail_dir,
            active.as_ref().map(|active| active.dir.path()),
            self.media_mode,
            self.ares,
            &self.archives,
        )
        .map_err(|error| error.to_string())?;
        if let Some(resources) = &resources {
            assets = assets.with_mod_sources(resources);
        }
        assets.set_kratos_setting(self.kratos);
        assets.set_npatch_setting(self.npatch);
        let assets = assets.with_selected_ini_roots(self.roots.clone());
        if replay_ini_sources(&assets) != self.ini_sources {
            return Err("replay INI sources have changed or are missing".into());
        }
        Ok(assets)
    }
}

fn replay_ini_sources(
    assets: &crate::assets::asset_manager::AssetManager,
) -> Vec<(String, Option<Vec<String>>)> {
    let mut names: Vec<String> = assets.ini_roots().files().map(str::to_owned).into();
    names.extend(crate::map::theater::theater_ini_names(assets));
    names
        .into_iter()
        .map(|name| {
            let sources = crate::rules::retail_sources::select_ini(assets, &name)
                .ok()
                .map(|selected| {
                    std::iter::once(selected.source.source_sha256)
                        .chain(
                            selected
                                .included_sources
                                .into_iter()
                                .map(|source| source.source_sha256),
                        )
                        .collect()
                });
            (name, sources)
        })
        .collect()
}

fn replay_manifest_digest(dir: &Path) -> Result<Option<String>, String> {
    let Some(path) = crate::util::case_insensitive_path::find(dir, "mod.ini") else {
        return Ok(None);
    };
    crate::util::file_system::read(path)
        .map(|bytes| Some(crate::util::sha256::sha256_hex(&bytes)))
        .map_err(|error| format!("cannot read replay mod.ini: {error}"))
}
