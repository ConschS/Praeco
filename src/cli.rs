use std::{ffi::OsString, path::PathBuf};

use anyhow::{Result, bail, ensure};

pub const HELP: &str = "Praeco — local RSS/Atom reader

Usage: praeco [--images | --no-images] [--config FILE] [--urls FILE] [--cache FILE]
       praeco --update [--urls FILE] [--cache FILE]
       praeco --demo

--urls FILE    Subscription file (default: $XDG_CONFIG_HOME/praeco/urls
               or ~/.config/praeco/urls)
--config FILE  Link actions (default: $XDG_CONFIG_HOME/praeco/config.toml
               or ~/.config/praeco/config.toml; optional)
--cache FILE   SQLite cache (default: $XDG_DATA_HOME/praeco/cache.sqlite3
               or ~/.local/share/praeco/cache.sqlite3)
--no-images    Disable image downloads; keep alt text and links
--images       Enable inline images (the default in the live reader)
               Visible photos display in place within the article.
               Remote servers can see image download requests.
--update       Refresh all feeds without a terminal; suitable for cron
--demo         Offline synthetic UI; no network or persistent writes
-h, --help     Show this help

Subscriptions accept HTTP(S) URLs, file:// URLs, and local RSS/Atom paths.
Relative paths resolve from the subscription file's directory; quote paths with spaces.
Normal launch reads the cache without fetching. Press R to refresh all feeds.
j/k move, Enter opens, h goes back, r toggles read/unread, / searches this view, e shows errors,
? helps, q quits. o/O open the original URL; config.toml adds case-sensitive link keys.
";

#[derive(Debug, Default)]
pub struct Options {
    pub demo: bool,
    pub images: bool,
    pub inline_images: bool,
    pub update: bool,
    pub help: bool,
    pub urls: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self> {
        let mut options = Self::default();
        let mut image_setting = None;
        let mut args = args.into_iter();
        while let Some(argument) = args.next() {
            match argument.to_str() {
                Some("--demo") => options.demo = true,
                Some("--images" | "--no-images") => {
                    ensure!(
                        image_setting.is_none(),
                        "Specify only one of --images or --no-images"
                    );
                    image_setting = Some(argument == "--images");
                }
                Some("--update") => options.update = true,
                Some("--help" | "-h") => options.help = true,
                Some("--urls" | "--cache" | "--config") => {
                    let value = args.next().ok_or_else(|| {
                        anyhow::anyhow!("{} requires a file path", argument.to_string_lossy())
                    })?;
                    ensure!(
                        !value.is_empty() && !value.to_string_lossy().starts_with('-'),
                        "{} requires a file path",
                        argument.to_string_lossy()
                    );
                    let slot = match argument.to_str() {
                        Some("--urls") => &mut options.urls,
                        Some("--config") => &mut options.config,
                        _ => &mut options.cache,
                    };
                    ensure!(
                        slot.is_none(),
                        "{} was specified twice",
                        argument.to_string_lossy()
                    );
                    *slot = Some(value.into());
                }
                _ => bail!(
                    "Unknown argument {}; use --help",
                    argument.to_string_lossy()
                ),
            }
        }
        ensure!(
            !options.demo || (!options.update && options.urls.is_none() && options.cache.is_none()),
            "--demo cannot be combined with --update, --urls, or --cache"
        );
        ensure!(
            options.config.is_none() || (!options.demo && !options.update),
            "--config is only available in the live interactive reader, not --demo or --update"
        );
        options.images = image_setting != Some(false) && !options.demo && !options.update;
        options.inline_images = options.images;
        ensure!(
            image_setting != Some(true) || (!options.demo && !options.update),
            "--images is only available in the live interactive reader, not --demo or --update"
        );
        Ok(options)
    }

    pub fn config_path(&self) -> Result<PathBuf> {
        self.config.clone().map_or_else(
            || default_path("XDG_CONFIG_HOME", ".config", "config.toml"),
            Ok,
        )
    }

    pub fn paths(self) -> Result<(PathBuf, PathBuf)> {
        let urls = self
            .urls
            .map_or_else(|| default_path("XDG_CONFIG_HOME", ".config", "urls"), Ok)?;
        let cache = self.cache.map_or_else(
            || default_path("XDG_DATA_HOME", ".local/share", "cache.sqlite3"),
            Ok,
        )?;
        Ok((urls, cache))
    }
}

fn default_path(variable: &str, fallback: &str, file: &str) -> Result<PathBuf> {
    if let Some(base) = std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        return Ok(base.join("praeco").join(file));
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| anyhow::anyhow!("Set {variable} or HOME, or pass an explicit file path"))?;
    Ok(home.join(fallback).join("praeco").join(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options> {
        Options::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn modes_and_overrides() {
        assert!(parse(&[]).unwrap().images);
        assert!(parse(&[]).unwrap().inline_images);
        assert!(parse(&["--images"]).unwrap().inline_images);
        assert!(!parse(&["--no-images"]).unwrap().inline_images);
        assert!(!parse(&["--no-images"]).unwrap().images);
        assert!(!parse(&["--demo"]).unwrap().images);
        assert!(!parse(&["--update"]).unwrap().images);
        assert!(!parse(&["--demo"]).unwrap().inline_images);
        assert!(!parse(&["--update"]).unwrap().inline_images);
        assert!(parse(&["--demo"]).unwrap().demo);
        assert!(parse(&["--images"]).unwrap().images);
        let options = parse(&["--update", "--urls", "feeds", "--cache", "state.sqlite3"]).unwrap();
        assert!(options.update);
        assert_eq!(
            options.paths().unwrap(),
            ("feeds".into(), "state.sqlite3".into())
        );
        let custom = parse(&["--config", "my-settings.toml"]).unwrap();
        assert_eq!(
            custom.config_path().unwrap(),
            PathBuf::from("my-settings.toml")
        );
        for args in [
            vec!["--config"],
            vec!["--config", "a", "--config", "b"],
            vec!["--demo", "--config", "a"],
            vec!["--update", "--config", "a"],
            vec!["--images", "--no-images"],
            vec!["--urls"],
            vec!["--cache", "--update"],
            vec!["--demo", "--update"],
            vec!["--demo", "--images"],
            vec!["--update", "--images"],
            vec!["--demo", "--urls", "feeds"],
            vec!["--unknown"],
            vec!["--urls", "a", "--urls", "b"],
        ] {
            assert!(parse(&args).is_err(), "{args:?}");
        }
    }
}
