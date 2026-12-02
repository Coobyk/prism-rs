//! Per-instance launch options that sit outside the global override groups:
//! quick-play targets, instance account selection, and pure helpers for hook
//! command/environment composition.
//!
//! `launch.rs` owns process spawning. This module deliberately contains only
//! UI-independent composition/selection logic so the launch pipeline can wire
//! it in at one small integration point.

use crate::auth::{AccountList, AccountType};
use crate::instance_settings::InstanceSettings;
use crate::launch::{split_args, AuthSession, LaunchSettings, QuickPlayTarget};
use std::path::Path;

/// Persistent quick-play target configured on the instance settings page.
/// An explicit one-shot target (Quick Play dialog or CLI `--server`/`--world`)
/// takes precedence, matching upstream `createLaunchTask`.
pub fn configured_quick_play(
    settings: &InstanceSettings,
) -> Result<Option<QuickPlayTarget>, String> {
    if settings.join_server_on_launch != Some(true) {
        return Ok(None);
    }
    if let Some(address) = settings
        .join_server_on_launch_address
        .as_deref()
        .map(str::trim)
        .filter(|address| !address.is_empty())
    {
        return QuickPlayTarget::parse_server(address).map(Some);
    }
    if let Some(world) = settings
        .join_world_on_launch
        .as_deref()
        .map(str::trim)
        .filter(|world| !world.is_empty())
    {
        validate_world_name(world)?;
        return Ok(Some(QuickPlayTarget::Singleplayer {
            world: world.to_owned(),
        }));
    }
    Ok(None)
}

/// Apply the instance's persistent quick-play target unless this launch already
/// has an explicit target. Returns a validation error instead of silently
/// launching to the title screen with a malformed configured target.
pub fn apply_configured_quick_play(
    launch: &mut LaunchSettings,
    settings: &InstanceSettings,
) -> Result<(), String> {
    if launch.quick_play.is_none() {
        launch.quick_play = configured_quick_play(settings)?;
    }
    Ok(())
}

/// Validate a world folder name for the quickPlaySingleplayer token. Worlds
/// are folder names, not paths; upstream populates the combo from `saves/`.
pub fn validate_world_name(world: &str) -> Result<(), String> {
    if world.is_empty()
        || world == "."
        || world == ".."
        || world.contains(['/', '\\'])
        || world.contains('\0')
    {
        return Err("Enter a valid world folder name.".into());
    }
    Ok(())
}

/// Account chosen for one launch after applying the instance-specific account
/// setting and then the launcher-wide default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchAccount {
    /// A configured account. Offline accounts are valid launch identities and
    /// do not require any Microsoft authentication.
    Account {
        id: String,
        player_name: String,
        offline: bool,
        instance_override: bool,
    },
    /// No account exists (or no global default can be selected). prism-rs's
    /// command builder can launch with a generated offline identity.
    OfflineFallback { player_name: String },
}

impl LaunchAccount {
    pub fn account_id(&self) -> Option<&str> {
        match self {
            Self::Account { id, .. } => Some(id),
            Self::OfflineFallback { .. } => None,
        }
    }

    pub fn player_name(&self) -> &str {
        match self {
            Self::Account { player_name, .. } => player_name,
            Self::OfflineFallback { player_name } => player_name,
        }
    }

    pub fn is_offline(&self) -> bool {
        match self {
            Self::Account { offline, .. } => *offline,
            Self::OfflineFallback { .. } => true,
        }
    }

    /// Session to use when there is no stored account. Stored accounts —
    /// including offline accounts — should instead be resolved through
    /// `AccountList::session_for_account` by the launch pipeline.
    pub fn fallback_session(&self) -> Option<AuthSession> {
        match self {
            Self::OfflineFallback { player_name } => Some(AuthSession::offline(player_name)),
            Self::Account { .. } => None,
        }
    }
}

/// Resolve the account for a launch. `UseAccountForInstance` is honored only
/// when the stored account still exists; otherwise selection falls back to the
/// global active/default account, matching upstream's launch controller.
pub fn resolve_account(settings: &InstanceSettings, accounts: &AccountList) -> LaunchAccount {
    let stored_id = settings.instance_account_id.as_deref().unwrap_or_default();
    let instance_account = (settings.use_account_for_instance == Some(true)
        && !stored_id.is_empty())
    .then(|| {
        accounts
            .accounts
            .iter()
            .find(|account| account.id == stored_id || account.profile_id == stored_id)
    })
    .flatten();
    if let Some(account) = instance_account {
        return LaunchAccount::Account {
            id: account.id.clone(),
            player_name: account.player_name.clone(),
            offline: account.account_type == AccountType::Offline,
            instance_override: true,
        };
    }
    if let Some(account) = accounts.active_account() {
        return LaunchAccount::Account {
            id: account.id.clone(),
            player_name: account.player_name.clone(),
            offline: account.account_type == AccountType::Offline,
            instance_override: false,
        };
    }
    LaunchAccount::OfflineFallback {
        player_name: "Player".into(),
    }
}

/// Everything launch.rs/state needs beyond `LaunchSettings::for_instance`.
/// This is the intended single integration point for the launch pipeline.
pub struct ResolvedLaunchOptions {
    pub settings: LaunchSettings,
    pub account: LaunchAccount,
    pub instance_settings: InstanceSettings,
}

/// Load per-instance settings, apply the persistent quick-play target (unless
/// one was already assigned to `settings.quick_play` by the caller) and choose
/// the launch account. The environment and hook commands themselves are already
/// part of `LaunchSettings`; `compose_*` below is the pure composition logic.
pub fn resolve_for_instance(
    mut settings: LaunchSettings,
    instance_root: &Path,
    accounts: &AccountList,
) -> Result<ResolvedLaunchOptions, String> {
    let instance_settings = InstanceSettings::load(instance_root)
        .map_err(|error| format!("Could not load instance launch options: {error}"))?;
    apply_configured_quick_play(&mut settings, &instance_settings)?;
    let account = resolve_account(&instance_settings, accounts);
    Ok(ResolvedLaunchOptions {
        settings,
        account,
        instance_settings,
    })
}

/// Validate the shell hook fields. Pre-launch and post-exit are shell scripts
/// (not argv strings), so only the wrapper uses PrismLauncher's split-args
/// grammar.
pub fn validate_hook_commands(
    _pre_launch: &str,
    wrapper: &str,
    _post_exit: &str,
) -> Result<(), String> {
    split_args(wrapper).map(|_| ())
}

/// Compose the final argv by prefixing the parsed wrapper command to the game
/// command. This is the pure operation launch.rs performs before spawning.
pub fn compose_wrapped_command(
    wrapper: &str,
    game_command: &[String],
) -> Result<Vec<String>, String> {
    let mut command = split_args(wrapper)?;
    command.extend(game_command.iter().cloned());
    Ok(command)
}

/// Compose launch-hook/game environment variables in launch.rs's order:
/// launcher substitutions first, then user variables so instance settings can
/// override them. `java_args` is the launcher-computed JVM argument string
/// (`INST_JAVA_ARGS`).
pub fn compose_launch_environment(
    instance_name: &str,
    instance_id: &str,
    instance_dir: &Path,
    game_dir: &Path,
    java_path: &Path,
    java_args: &str,
    user_env: &[(String, String)],
) -> Vec<(String, String)> {
    let mut env = vec![
        ("INST_NAME".into(), instance_name.to_owned()),
        ("INST_ID".into(), instance_id.to_owned()),
        (
            "INST_DIR".into(),
            instance_dir.to_string_lossy().into_owned(),
        ),
        (
            "INST_MC_DIR".into(),
            game_dir.to_string_lossy().into_owned(),
        ),
        ("INST_JAVA".into(), java_path.to_string_lossy().into_owned()),
        ("INST_JAVA_ARGS".into(), java_args.to_owned()),
        ("NO_COLOR".into(), "1".into()),
    ];
    env.extend(user_env.iter().cloned());
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AccountList;
    use crate::ini::IniFile;

    #[test]
    fn configured_quick_play_server_world_and_precedence() {
        let mut raw = InstanceSettings::default();
        assert_eq!(configured_quick_play(&raw).unwrap(), None);
        raw.join_server_on_launch_address = Some("example.org".into());
        assert_eq!(configured_quick_play(&raw).unwrap(), None);
        raw.join_server_on_launch = Some(true);
        assert_eq!(
            configured_quick_play(&raw).unwrap(),
            Some(QuickPlayTarget::Multiplayer {
                host: "example.org".into(),
                port: 25565,
            })
        );
        raw.join_server_on_launch_address = Some(String::new());
        raw.join_world_on_launch = Some("New World".into());
        assert_eq!(
            configured_quick_play(&raw).unwrap(),
            Some(QuickPlayTarget::Singleplayer {
                world: "New World".into()
            })
        );
        raw.join_server_on_launch_address = Some("bad host".into());
        assert!(configured_quick_play(&raw).is_err());
    }

    fn launch_settings(quick_play: Option<QuickPlayTarget>) -> LaunchSettings {
        LaunchSettings {
            quick_play,
            instance_name: String::new(),
            instance_id: String::new(),
            game_dir: Path::new("game").into(),
            mc_version: String::new(),
            java_path: Path::new("java").into(),
            java_path_explicit: false,
            auto_java_download: false,
            ignore_java_compatibility: false,
            min_memory_mb: 512,
            max_memory_mb: 1024,
            extra_jvm_args: Vec::new(),
            raw_jvm_args: String::new(),
            window_width: 854,
            window_height: 480,
            env: Vec::new(),
            instance_dir: Path::new("instance").into(),
            pre_launch_command: String::new(),
            wrapper_command: String::new(),
            post_exit_command: String::new(),
        }
    }

    #[test]
    fn explicit_quick_play_target_wins_over_persistent_target() {
        let mut raw = InstanceSettings::default();
        raw.join_server_on_launch = Some(true);
        raw.join_server_on_launch_address = Some("configured.invalid".into());
        let mut launch = launch_settings(Some(QuickPlayTarget::Singleplayer {
            world: "Explicit".into(),
        }));
        apply_configured_quick_play(&mut launch, &raw).unwrap();
        assert_eq!(
            launch.quick_play,
            Some(QuickPlayTarget::Singleplayer {
                world: "Explicit".into()
            })
        );
        launch.quick_play = None;
        apply_configured_quick_play(&mut launch, &raw).unwrap();
        assert_eq!(
            launch.quick_play,
            Some(QuickPlayTarget::Multiplayer {
                host: "configured.invalid".into(),
                port: 25565,
            })
        );
    }

    #[test]
    fn instance_offline_account_overrides_global_and_missing_falls_back() {
        let mut accounts = AccountList::default();
        let global_id = accounts.add_offline("GlobalOffline").id.clone();
        accounts.active = Some(global_id.clone());
        let raw = InstanceSettings::default();
        assert_eq!(
            resolve_account(&raw, &accounts),
            LaunchAccount::Account {
                id: global_id.clone(),
                player_name: "GlobalOffline".into(),
                offline: true,
                instance_override: false,
            }
        );

        let instance_id = accounts.add_offline("InstanceOffline").id.clone();
        let mut raw = InstanceSettings::default();
        raw.use_account_for_instance = Some(true);
        raw.instance_account_id = Some(instance_id.clone());
        let resolved = resolve_account(&raw, &accounts);
        assert_eq!(resolved.account_id(), Some(instance_id.as_str()));
        assert_eq!(resolved.player_name(), "InstanceOffline");
        assert!(resolved.is_offline());

        raw.instance_account_id = Some("missing".into());
        assert_eq!(
            resolve_account(&raw, &accounts).account_id(),
            Some(global_id.as_str())
        );
        assert!(resolve_account(&raw, &AccountList::default())
            .fallback_session()
            .is_some());
    }

    #[test]
    fn profile_id_lookup_returns_the_canonical_account_id() {
        let mut accounts = AccountList::default();
        accounts.accounts.push(crate::auth::MinecraftAccount {
            id: "account-key".into(),
            account_type: AccountType::Msa,
            player_name: "Online".into(),
            profile_id: "profile-key".into(),
            access_token: "token".into(),
            refresh_token: None,
            expires_at: 0,
            skin_url: None,
        });
        let mut raw = InstanceSettings::default();
        raw.use_account_for_instance = Some(true);
        raw.instance_account_id = Some("profile-key".into());
        let resolved = resolve_account(&raw, &accounts);
        assert_eq!(resolved.account_id(), Some("account-key"));
        assert_eq!(resolved.player_name(), "Online");
    }

    #[test]
    fn hook_command_and_environment_composition() {
        assert_eq!(
            compose_wrapped_command("env 'A=b c' /bin/sh -c", &["java".into(), "-jar".into()])
                .unwrap(),
            ["env", "A=b c", "/bin/sh", "-c", "java", "-jar"]
        );
        assert!(validate_hook_commands("", "'unterminated", "").is_err());
        let env = compose_launch_environment(
            "Example",
            "example",
            Path::new("/instance"),
            Path::new("/instance/.minecraft"),
            Path::new("/bin/java"),
            "-Xms512m -Xmx1024m",
            &[
                ("INST_NAME".into(), "override".into()),
                ("CUSTOM".into(), "value".into()),
            ],
        );
        assert_eq!(env[0], ("INST_NAME".into(), "Example".into()));
        assert!(env.contains(&("INST_JAVA_ARGS".into(), "-Xms512m -Xmx1024m".into())));
        assert!(env.contains(&("INST_NAME".into(), "override".into())));
        assert!(env.contains(&("CUSTOM".into(), "value".into())));
    }

    #[test]
    fn instance_settings_round_trip_launch_options() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("instance");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("instance.cfg"), "[General]\nname=Round trip\n").unwrap();
        let mut raw = InstanceSettings::default();
        raw.ignore_java_compatibility = Some(true);
        raw.join_server_on_launch = Some(true);
        raw.join_world_on_launch = Some("World".into());
        raw.use_account_for_instance = Some(true);
        raw.instance_account_id = Some("account-profile".into());
        raw.save(&root).unwrap();
        assert_eq!(InstanceSettings::load(&root).unwrap(), raw);
        let cfg = IniFile::load(&root.join("instance.cfg")).unwrap();
        assert_eq!(cfg.get("JoinWorldOnLaunch"), Some("World"));
        assert_eq!(cfg.get("UseAccountForInstance"), Some("true"));
    }
    #[test]
    fn resolve_for_instance_loads_options_and_selects_account() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("instance");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("instance.cfg"), "[General]\nname=Round trip\n").unwrap();
        let mut raw = InstanceSettings::default();
        raw.join_server_on_launch = Some(true);
        raw.join_world_on_launch = Some("World".into());
        raw.save(&root).unwrap();

        let mut accounts = AccountList::default();
        let account_id = accounts.add_offline("OfflinePlayer").id.clone();
        accounts.active = Some(account_id.clone());
        let resolved = resolve_for_instance(launch_settings(None), &root, &accounts).unwrap();
        assert_eq!(
            resolved.settings.quick_play,
            Some(QuickPlayTarget::Singleplayer {
                world: "World".into()
            })
        );
        assert_eq!(resolved.account.account_id(), Some(account_id.as_str()));
        assert!(resolved.account.is_offline());
    }
}
