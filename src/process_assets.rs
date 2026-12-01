//! Process-resident asset and native Rules authority shared by client and API.

use std::path::Path;
use std::sync::Arc;

use crate::assets::asset_manager::{AssetManager, MediaArchiveMode};
use crate::rules::process_owner::NativeRulesProcessOwner;
use crate::util::mod_definition::ResourceConfig;

/// The process's frozen source choice, live manager lease, and native Rules.
pub struct ProcessAssetSources {
    pub media_archive_mode: MediaArchiveMode,
    pub ares_setting: crate::util::ares_launch::AresSetting,
    pub kratos_setting: crate::util::kratos_launch::KratosSetting,
    pub npatch_setting: crate::util::npatch_launch::NpatchSetting,
    pub auto_mounts_ares: bool,
    pub startup_kratos: bool,
    pub startup_npatch: bool,
    pub startup_npatch_fixes: bool,
    pub rules_keep_ares_off: bool,
    pub resources: ResourceConfig,
    pub selected_ini_roots: Option<crate::util::ini_roots::IniRoots>,
    pub personal_rules: crate::rules::personal_rules::PersonalRules,
    pub manager: Option<AssetManager>,
    pub leased: bool,
    pub native_rules: Option<NativeRulesProcessOwner>,
}

impl ProcessAssetSources {
    pub fn new(media_archive_mode: MediaArchiveMode) -> Self {
        Self {
            media_archive_mode,
            ares_setting: Default::default(),
            kratos_setting: Default::default(),
            npatch_setting: Default::default(),
            auto_mounts_ares: false,
            startup_kratos: false,
            startup_npatch: false,
            startup_npatch_fixes: false,
            rules_keep_ares_off: false,
            resources: Default::default(),
            selected_ini_roots: None,
            personal_rules: Default::default(),
            manager: None,
            leased: false,
            native_rules: None,
        }
    }

    /// Open the configured archive stack, preserving already frozen INI roots.
    pub fn reconstruct_manager(&self, root: &Path) -> anyhow::Result<AssetManager> {
        open_manager(
            root,
            &self.resources,
            self.media_archive_mode,
            self.ares_setting,
            self.kratos_setting,
            self.npatch_setting,
            self.selected_ini_roots.as_ref(),
        )
    }

    /// Freeze the manager's resolved roots; later process loads must match.
    pub fn select_roots(&mut self, assets: &AssetManager) -> Result<(), String> {
        if self
            .selected_ini_roots
            .as_ref()
            .is_some_and(|roots| roots != assets.ini_roots())
        {
            return Err("process INI roots changed after source selection".into());
        }
        self.selected_ini_roots
            .get_or_insert_with(|| assets.ini_roots().clone());
        Ok(())
    }

    /// Create the native registry once, using the process's selected audio definitions.
    pub fn initialize_rules(
        &mut self,
        assets: &AssetManager,
        sounds: Arc<crate::rules::sound_ini::SoundRegistry>,
        eva: Arc<crate::rules::sound_ini::EvaRegistry>,
    ) -> Result<
        (
            Option<crate::rules::ruleset::RuleSet>,
            Option<crate::rules::ini_parser::IniFile>,
        ),
        String,
    > {
        self.select_roots(assets)?;
        if self.native_rules.is_some() {
            return Ok((None, None));
        }
        let startup = crate::rules::retail_sources::RetailRulesSources::select(assets)?
            .with_personal_rules(self.personal_rules.clone())
            .into_startup(sounds, eva)?;
        let (rules, projection, owner) = startup.into_parts();
        self.native_rules = Some(owner);
        self.auto_mounts_ares = assets.auto_mounts_ares();
        self.startup_kratos = rules.as_ref().is_some_and(|rules| rules.kratos());
        self.startup_npatch = rules.as_ref().is_some_and(|rules| rules.npatch());
        self.startup_npatch_fixes = rules.as_ref().is_some_and(|rules| rules.npatch_fixes());
        self.rules_keep_ares_off = rules.as_ref().is_some_and(|rules| rules.ares_kept_off());
        Ok((rules, projection))
    }

    pub fn manager(&self) -> Option<&AssetManager> {
        self.manager.as_ref()
    }
    pub fn native_rules(&self) -> Option<&NativeRulesProcessOwner> {
        self.native_rules.as_ref()
    }

    pub fn lease_for_loading(&mut self) -> Option<AssetManager> {
        let manager = self.manager.take();
        if manager.is_some() {
            self.leased = true;
        }
        manager
    }

    pub fn return_from_loading(&mut self, manager: AssetManager) {
        self.leased = false;
        if self.manager.is_some() {
            log::error!(
                "ProcessAssets: manager returned while one is already resident; keeping the resident manager (process-sticky state preserved)"
            );
        } else {
            self.manager = Some(manager);
        }
    }

    pub fn note_lease_ended_without_return(&mut self) {
        self.leased = false;
    }

    /// Derive the ordinary network agreement from the selected process state.
    pub fn multiplayer_rules_digest(&self, mode: &str) -> Result<String, String> {
        let assets = self.manager().ok_or("retail sources are loading")?;
        let rules = self.native_rules().ok_or("retail rules not loaded")?;
        crate::rules_agreement::RulesAgreement::from_sources(
            rules,
            assets,
            &self.resources,
            self.rules_keep_ares_off,
            self.startup_kratos,
            self.startup_npatch,
            self.startup_npatch_fixes,
        )?
        .rules_digest_reading(mode, crate::rules::retail_sources::AiFile::GameFolder)
    }
}

/// Open one launch's selected archives and freeze its configured INI roots.
pub fn open_manager(
    root: &Path,
    resources: &ResourceConfig,
    media: MediaArchiveMode,
    ares: crate::util::ares_launch::AresSetting,
    kratos: crate::util::kratos_launch::KratosSetting,
    npatch: crate::util::npatch_launch::NpatchSetting,
    selected_roots: Option<&crate::util::ini_roots::IniRoots>,
) -> anyhow::Result<AssetManager> {
    let mut assets = AssetManager::with_mod_and_ares(
        root,
        resources.mod_folder.as_deref(),
        media,
        ares,
        &resources.archives,
    )?
    .with_mod_sources(resources);
    assets.set_kratos_setting(kratos);
    assets.set_npatch_setting(npatch);
    Ok(if let Some(roots) = selected_roots {
        assets.with_selected_ini_roots(roots.clone())
    } else {
        assets.with_ini_roots(&resources.ini)?
    })
}
/// Return the outgoing scene's live Rules writes before any native Type reset,
/// whether the next consumer is Full_Init or an RMG preview.
pub fn transfer_outgoing_simulation_rules(
    owner: &mut crate::rules::process_owner::NativeRulesProcessOwner,
    simulation: &mut crate::sim::world::Simulation,
) -> Result<(), crate::rules::error::RulesError> {
    owner.consume_outgoing_scenario_rules(
        simulation.retire_object_type_tech_levels(),
        simulation.retire_ambient_change_inputs(),
        simulation.retire_building_upgrade_art_names(),
        simulation.retire_voxel_type_damage(),
    )
}
