//! Adapter for the official Sunrise launcher. Sunrise owns game installs and accounts.

use crate::settings::Settings;
use serde::Deserialize;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub const LAUNCHER_PATH_SETTING: &str = "SunriseLauncherPath";
pub const DOWNLOAD_URL: &str = "https://playsunrise.net/download";
const LINK_MARKER: &str = ".prism-sunrise-link";

pub(crate) fn mark_link(home: &Path) -> io::Result<uuid::Uuid> {
    let token = uuid::Uuid::new_v4();
    let mut file = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(home.join(LINK_MARKER))?;
    write!(file, "{token}")?;
    Ok(token)
}

#[derive(Debug, Deserialize)]
pub struct SunriseInstance {
    pub id: String,
    pub name: String,
    pub home: PathBuf,
}

impl SunriseInstance {
    fn is_sunrise(&self) -> bool {
        !self.id.is_empty() && !self.home.as_os_str().is_empty()
    }

    fn resolve_home(&mut self) -> Result<(), SunriseError> {
        if !self.home.is_absolute() {
            self.home = std::path::absolute(&self.home).map_err(SunriseError::ResolveHome)?;
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SunriseError {
    #[error("Could not start {program:?}: {source}. Install Sunrise from {DOWNLOAD_URL} and add sunrise-launcher to PATH or set its path in Settings.")]
    Start { program: PathBuf, source: io::Error },
    #[error("Sunrise launcher exited with {status}: {message}")]
    Failed {
        status: std::process::ExitStatus,
        message: String,
    },
    #[error("Invalid response from Sunrise launcher: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Sunrise launcher did not return a valid Sunrise instance")]
    InvalidInstance,
    #[error("Could not resolve the Sunrise game folder: {0}")]
    ResolveHome(io::Error),
    #[error("Sunrise instance {0:?} was not found. Check it in the Sunrise launcher.")]
    MissingInstance(String),
    #[error("Cannot verify the Prism link for Sunrise instance {0:?}. The instance may have been replaced, or the link may predate identity checks.")]
    UnverifiedLink(String),
}

pub struct SunriseLauncher {
    program: PathBuf,
}

impl SunriseLauncher {
    pub fn from_settings(settings: &Settings) -> Self {
        let program = settings
            .get(LAUNCHER_PATH_SETTING)
            .filter(|path| !path.is_empty())
            .unwrap_or("sunrise-launcher");
        Self {
            program: program.into(),
        }
    }

    pub fn create(&self, name: &str) -> Result<SunriseInstance, SunriseError> {
        let mut instance: SunriseInstance = self.json(&["instance", "create", name])?;
        if !instance.is_sunrise() {
            return Err(SunriseError::InvalidInstance);
        }
        instance.resolve_home()?;
        Ok(instance)
    }

    pub fn list(&self) -> Result<Vec<SunriseInstance>, SunriseError> {
        let mut instances: Vec<SunriseInstance> = self.json(&["instance", "list"])?;
        instances.retain(SunriseInstance::is_sunrise);
        for instance in &mut instances {
            instance.resolve_home()?;
        }
        Ok(instances)
    }

    pub fn play(
        &self,
        id: &str,
        token: Option<uuid::Uuid>,
    ) -> Result<(Child, PathBuf), SunriseError> {
        self.play_with(id, token, Command::spawn)
    }

    pub fn play_with(
        &self,
        id: &str,
        token: Option<uuid::Uuid>,
        spawn: impl FnOnce(&mut Command) -> io::Result<Child>,
    ) -> Result<(Child, PathBuf), SunriseError> {
        let instance = self
            .list()?
            .into_iter()
            .find(|instance| instance.id == id)
            .ok_or_else(|| SunriseError::MissingInstance(id.to_string()))?;
        let found = std::fs::read_to_string(instance.home.join(LINK_MARKER))
            .ok()
            .and_then(|text| text.parse().ok());
        if token.is_none() || found != token {
            return Err(SunriseError::UnverifiedLink(id.to_string()));
        }
        let mut command = Command::new(&self.program);
        command
            .arg("play")
            .arg(format!("--instance={id}"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        spawn(&mut command)
            .map(|child| (child, instance.home))
            .map_err(|source| self.start_error(source))
    }

    fn json<T: serde::de::DeserializeOwned>(&self, args: &[&str]) -> Result<T, SunriseError> {
        let output = Command::new(&self.program)
            .arg("--json")
            .args(args)
            .output()
            .map_err(|source| self.start_error(source))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let message = if stderr.trim().is_empty() {
                String::from_utf8_lossy(&output.stdout).trim().to_string()
            } else {
                stderr.trim().to_string()
            };
            return Err(SunriseError::Failed {
                status: output.status,
                message,
            });
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    fn start_error(&self, source: io::Error) -> SunriseError {
        SunriseError::Start {
            program: self.program.clone(),
            source,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    struct FakeLauncher(PathBuf, PathBuf);

    impl FakeLauncher {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("prism-sunrise-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&dir).unwrap();
            let script = dir.join("fake sunrise-launcher");
            let home = dir.join("game folder");
            fs::create_dir(&home).unwrap();
            let instance = serde_json::json!({"id":"a-name","name":"A name with spaces","home":home,"kind":"own"});
            fs::write(dir.join("create.json"), instance.to_string()).unwrap();
            fs::write(
                dir.join("list.json"),
                serde_json::json!([instance]).to_string(),
            )
            .unwrap();
            fs::write(
                &script,
                r#"#!/bin/sh
case "$1:$2:$3:$#" in
  --json:instance:create:4)
    [ "$4" = 'A name with spaces' ] || {
        echo 'Sunrise rejected the instance name' >&2; exit 2;
    }
    cat "$(dirname "$0")/create.json"
    ;;
  --json:instance:list:3)
    cat "$(dirname "$0")/list.json"
    ;;
  play:--instance=a-name::2)
    echo 'error: Sign in with a Microsoft account' >&2
    exit 1
    ;;
  *) echo 'unexpected Sunrise arguments' >&2; exit 2 ;;
esac
"#,
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
            Self(script, home)
        }

        fn launcher(&self) -> SunriseLauncher {
            let mut settings = Settings::default();
            settings.set(LAUNCHER_PATH_SETTING, self.0.to_str().unwrap());
            SunriseLauncher::from_settings(&settings)
        }
    }

    impl Drop for FakeLauncher {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn create_list_and_play_use_sunrise_cli_arguments() {
        let fake = FakeLauncher::new();
        let launcher = fake.launcher();
        let instance = launcher.create("A name with spaces").unwrap();
        assert_eq!(instance.id, "a-name");
        assert_eq!(instance.name, "A name with spaces");
        assert_eq!(instance.home, fake.1);
        let listed = launcher.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, instance.id);

        let token = mark_link(&instance.home).unwrap();
        let (child, home) = launcher.play(&instance.id, Some(token)).unwrap();
        assert_eq!(home, instance.home);
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            String::from_utf8(output.stderr).unwrap().trim(),
            "error: Sign in with a Microsoft account"
        );
    }

    #[test]
    fn reports_failed_commands_and_missing_launcher_or_link() {
        let fake = FakeLauncher::new();
        let launcher = fake.launcher();
        let error = launcher.create("wrong argument").unwrap_err().to_string();
        assert!(error.contains("exit status: 2"));
        assert!(error.contains("Sunrise rejected the instance name"));
        let error = launcher
            .play("missing", Some(uuid::Uuid::new_v4()))
            .unwrap_err();
        assert!(matches!(error, SunriseError::MissingInstance(_)));

        fs::remove_file(&fake.0).unwrap();
        let error = launcher.list().unwrap_err().to_string();
        assert!(error.contains(DOWNLOAD_URL));
        assert!(error.contains("Settings"));
    }

    #[test]
    fn reused_id_and_home_cannot_launch_from_an_old_link() {
        let fake = FakeLauncher::new();
        let launcher = fake.launcher();
        let token = mark_link(&fake.1).unwrap();
        fs::remove_dir_all(&fake.1).unwrap();
        fs::create_dir(&fake.1).unwrap();
        mark_link(&fake.1).unwrap();

        for token in [Some(token), None] {
            assert!(matches!(
                launcher.play("a-name", token),
                Err(SunriseError::UnverifiedLink(_))
            ));
        }
    }

    #[test]
    fn moved_home_is_resolved_by_its_link_token() {
        let fake = FakeLauncher::new();
        let launcher = fake.launcher();
        let token = mark_link(&fake.1).unwrap();
        let moved = fake.1.with_file_name("moved home");
        fs::rename(&fake.1, &moved).unwrap();
        fs::write(
            fake.1.with_file_name("list.json"),
            serde_json::json!([
                {"id":"a-name","name":"A name with spaces","home":moved,"kind":"own"}
            ])
            .to_string(),
        )
        .unwrap();

        let (child, home) = launcher.play("a-name", Some(token)).unwrap();
        assert_eq!(home, moved);
        assert_eq!(child.wait_with_output().unwrap().status.code(), Some(1));
    }

    #[test]
    fn create_and_list_resolve_relative_homes_from_the_launcher_working_directory() {
        let fake = FakeLauncher::new();
        let launcher = fake.launcher();
        let relative = Path::new("relative-game/instances/a-name");
        let instance = serde_json::json!({"id":"a-name","name":"A name with spaces","home":relative,"kind":"own"});
        fs::write(fake.1.with_file_name("create.json"), instance.to_string()).unwrap();
        fs::write(
            fake.1.with_file_name("list.json"),
            serde_json::json!([instance]).to_string(),
        )
        .unwrap();
        let expected = std::env::current_dir().unwrap().join(relative);

        assert_eq!(
            launcher.create("A name with spaces").unwrap().home,
            expected
        );
        assert_eq!(launcher.list().unwrap()[0].home, expected);
    }
}
