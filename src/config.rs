//! User-owned link actions; never shell-evaluate feed-provided data.
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;

const MAX_CONFIG_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Foreground,
    Background,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkAction {
    pub command: Vec<String>,
    #[serde(default)]
    pub mode: Mode,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    #[serde(default)]
    actions: BTreeMap<String, LinkAction>,
}

pub struct Config {
    pub actions: BTreeMap<char, LinkAction>,
}

impl Default for Config {
    fn default() -> Self {
        let browser = LinkAction {
            command: vec!["xdg-open".into(), "{url}".into()],
            mode: Mode::Background,
        };
        Self {
            actions: [('o', browser.clone()), ('O', browser)].into(),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(
            text.len() as u64 <= MAX_CONFIG_BYTES,
            "Config exceeds the 64 KiB limit"
        );
        let raw: FileConfig = toml::from_str(text).context("Invalid config TOML")?;
        ensure!(
            raw.actions.len() <= 64,
            "At most 64 link actions are supported"
        );
        let mut config = Self::default();
        for (key, action) in raw.actions {
            let mut chars = key.chars();
            let ch = chars.next().context("Link action key cannot be empty")?;
            ensure!(
                chars.next().is_none() && !ch.is_whitespace() && !ch.is_control(),
                "Action {key:?}: use a single printable, case-sensitive key"
            );
            let built_in =
                crate::input::action(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), false);
            ensure!(
                built_in.is_none() || matches!(built_in, Some(crate::app::Action::Link(_))),
                "Action {key:?}: key is reserved for navigation/search; choose another key (for example v or V)"
            );
            ensure!(
                !action.command.is_empty() && action.command.len() <= 64,
                "Action {key:?}: command must be an argument list with 1–64 strings"
            );
            ensure!(
                action
                    .command
                    .iter()
                    .all(|arg| arg.len() <= 8192 && !arg.contains('\0')),
                "Action {key:?}: arguments must be NUL-free and at most 8192 bytes"
            );
            let program = &action.command[0];
            ensure!(
                !program.trim().is_empty() && !program.contains("{url}"),
                "Action {key:?}: the first command string must name a program"
            );
            ensure!(
                !program.starts_with(['~', '$'])
                    && (!program.contains('/') || Path::new(program).is_absolute()),
                "Action {key:?}: use a program on PATH or an absolute executable path; ~ and environment variables are not expanded"
            );
            ensure!(
                action
                    .command
                    .iter()
                    .skip(1)
                    .filter(|arg| *arg == "{url}")
                    .count()
                    == 1
                    && action
                        .command
                        .iter()
                        .all(|arg| !arg.contains("{url}") || arg == "{url}"),
                "Action {key:?}: include exactly one standalone {{url}} argument (for example [\"mpv\", \"{{url}}\"])"
            );
            config.actions.insert(ch, action);
        }
        Ok(config)
    }

    /// A missing default file is fine; an explicit --config must exist.
    pub fn load(path: &Path, required: bool) -> Result<Self> {
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if !required && error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Cannot read config {}", path.display()));
            }
        };
        ensure!(
            metadata.is_file(),
            "Config {} must be a regular file",
            path.display()
        );
        let file =
            File::open(path).with_context(|| format!("Cannot read config {}", path.display()))?;
        let mut text = String::new();
        file.take(MAX_CONFIG_BYTES + 1)
            .read_to_string(&mut text)
            .with_context(|| format!("Cannot read config {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("Config {}", path.display()))
    }

    pub fn help_lines(&self) -> Vec<String> {
        self.actions
            .iter()
            .map(|(key, action)| {
                format!(
                    "{key} → {} ({})",
                    action.command[0],
                    match action.mode {
                        Mode::Foreground => "foreground",
                        Mode::Background => "background",
                    }
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn bundled_example_is_valid_and_exposes_its_keys_in_help() {
        let config = Config::parse(include_str!("../docs/config.example.toml")).unwrap();
        let help = config.help_lines().join("\n");
        assert!(help.contains("v → mpv (foreground)"));
        assert!(help.contains("V → mpv (foreground)"));
        assert!(help.contains("o → xdg-open (background)"));
    }

    #[test]
    fn keys_are_case_sensitive_and_defaults_can_be_overridden() {
        let config = Config::parse(
            r#"
            [actions.v]
            command = ["mpv", "--", "{url}"]
            [actions.V]
            command = ["vlc", "{url}"]
            mode = "background"
            [actions.o]
            command = ["firefox", "{url}"]
        "#,
        )
        .unwrap();
        assert_eq!(config.actions[&'v'].command[0], "mpv");
        assert_eq!(config.actions[&'V'].command[0], "vlc");
        assert_eq!(config.actions[&'v'].mode, Mode::Foreground);
        assert_eq!(config.actions[&'V'].mode, Mode::Background);
        assert_eq!(config.actions[&'o'].command[0], "firefox");
        assert_eq!(config.actions[&'O'].command[0], "xdg-open");
    }

    #[test]
    fn invalid_commands_keys_and_typos_are_explained() {
        for text in [
            "[actions.q]\ncommand = ['mpv', '{url}']",
            "[actions.n]\ncommand = ['mpv', '{url}']",
            "[actions.'3']\ncommand = ['mpv', '{url}']",
            "[actions.Enter]\ncommand = ['mpv', '{url}']",
            "[actions.v]\ncommand = 'mpv {url}'",
            "[actions.v]\ncommand = []",
            "[actions.v]\ncommand = ['mpv']",
            "[actions.v]\ncommand = ['mpv', '--url={url}']",
            "[actions.v]\ncommand = ['{url}', '{url}']",
            "[actions.v]\ncommand = ['~/bin/open', '{url}']",
            "[actions.v]\ncommand = ['mpv', '{url}']\nmode = 'backgound'",
            "[actions.v]\ncommand = ['mpv', '{url}']\nmod = 'background'",
            "[action.v]\ncommand = ['mpv', '{url}']",
            "[actions.v]\ncommand = ['mpv', '{url}']\n[actions.v]\ncommand = ['vlc', '{url}']",
        ] {
            assert!(Config::parse(text).is_err(), "accepted {text}");
        }
    }

    #[test]
    fn missing_default_is_optional_but_explicit_paths_and_bad_files_fail() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(Config::load(&path, false).is_ok());
        assert!(Config::load(&path, true).is_err());
        std::fs::write(&path, "[actions.v]\ncommand = ['mpv', '{url}']").unwrap();
        assert!(
            Config::load(&path, true)
                .unwrap()
                .actions
                .contains_key(&'v')
        );
        std::fs::write(&path, "not = [valid").unwrap();
        assert!(format!("{:#}", Config::load(&path, false).err().unwrap()).contains("config.toml"));
        std::fs::write(&path, " ".repeat(MAX_CONFIG_BYTES as usize + 1)).unwrap();
        assert!(Config::load(&path, true).is_err());
    }
}
