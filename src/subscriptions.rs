//! User-owned subscription order; no shell expansion or implicit imports.
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use url::Url;

use crate::web::clean_text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subscription {
    pub url: String,
    pub name: Option<String>,
    pub section: Option<String>,
}

pub fn http_url(input: &str) -> Result<Url> {
    let url = Url::parse(input).context("expected an absolute HTTP(S) URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
        "only HTTP(S) URLs are supported"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "URL credentials are not supported"
    );
    Ok(url)
}

/// Validate explicit local file URLs. HTTP redirects and article links do not use this.
pub fn local_path(url: &Url) -> Result<PathBuf> {
    ensure!(url.scheme() == "file", "expected a file:// URL");
    ensure!(
        url.host_str().is_none_or(|host| host == "localhost"),
        "file URLs must be local (no remote host)"
    );
    ensure!(
        url.query().is_none(),
        "file URLs cannot have a query string"
    );
    url.to_file_path()
        .map_err(|_| anyhow::anyhow!("expected an absolute local file URL"))
}

pub fn display_source(source: &str) -> String {
    Url::parse(source)
        .ok()
        .and_then(|url| local_path(&url).ok())
        .map_or_else(|| source.to_owned(), |path| path.display().to_string())
}

fn normalized_file_url(path: &Path) -> Result<Url> {
    // Lexical normalization: missing files are per-source update failures, not
    // configuration failures. Do not canonicalize symlinks or require existence.
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    Url::from_file_path(normalized)
        .map_err(|_| anyhow::anyhow!("expected an absolute local file path"))
}

fn source_url(source: &str, directory: &Path) -> Result<Url> {
    ensure!(!source.is_empty(), "source must not be empty");
    ensure!(
        !source.starts_with("~/") && !source.starts_with('$'),
        "paths do not expand ~ or environment variables; use an absolute path such as /home/you/feeds/news.xml"
    );
    match Url::parse(source) {
        Ok(url) => match url.scheme() {
            "http" | "https" => http_url(source),
            "file" => normalized_file_url(&local_path(&url)?),
            _ => bail!("only HTTP(S) URLs, file:// URLs, or local file paths are supported"),
        },
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            normalized_file_url(&directory.join(source))
        }
        Err(error) => Err(error).context("invalid source URL"),
    }
}

/// The first field can be a bare source or a JSON-quoted source (paths with spaces).
fn source_field(line: &str) -> Result<(String, &str)> {
    if line.starts_with('"') {
        let mut stream = serde_json::Deserializer::from_str(line).into_iter::<String>();
        let source = stream
            .next()
            .transpose()?
            .context("expected a quoted source")?;
        let rest = &line[stream.byte_offset()..];
        ensure!(
            rest.is_empty() || rest.starts_with(char::is_whitespace),
            "expected whitespace after quoted source"
        );
        Ok((source, rest.trim()))
    } else {
        let (source, rest) = line
            .find(char::is_whitespace)
            .map_or((line, ""), |split| (&line[..split], line[split..].trim()));
        Ok((source.to_owned(), rest))
    }
}

pub fn load(path: &Path) -> Result<Vec<Subscription>> {
    let input = fs::read_to_string(path).with_context(|| format!(
        "Cannot read {}. Create it with one HTTP(S) feed URL or local feed path per line, optional quoted names, and # Heading sections (or use --demo).", path.display()
    ))?;
    let absolute = std::env::current_dir()?.join(path);
    let directory = absolute
        .parent()
        .context("subscription file has no parent directory")?;
    parse_at(&input, directory)
        .with_context(|| format!("Invalid subscription file {}", path.display()))
}

#[cfg(test)]
pub fn parse(input: &str) -> Result<Vec<Subscription>> {
    parse_at(input, &std::env::current_dir()?)
}

fn parse_at(input: &str, directory: &Path) -> Result<Vec<Subscription>> {
    let mut subscriptions = Vec::new();
    let mut section = None;
    let mut seen = HashMap::new();
    for (index, line) in input.lines().enumerate() {
        let line_number = index + 1;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(heading) = line.strip_prefix('#') {
            ensure!(
                line.starts_with("# ") && !heading.trim().is_empty(),
                "line {line_number}: use # Heading, not nested or empty headings"
            );
            ensure!(
                !heading.trim().starts_with('#'),
                "line {line_number}: nested headings are not supported"
            );
            section = Some(clean_text(heading.trim()).replace('\n', " "));
            continue;
        }
        let (source, suffix) = source_field(line)
            .with_context(|| format!("line {line_number}: invalid source field"))?;
        let mut url =
            source_url(&source, directory).with_context(|| format!("line {line_number}"))?;
        url.set_fragment(None);
        let url = url.to_string();
        if let Some(previous) = seen.insert(url.clone(), line_number) {
            bail!("line {line_number}: duplicate source (first on line {previous})");
        }
        // JSON string escaping gives quoted names a small, explicit grammar.
        let name = if suffix.is_empty() {
            None
        } else {
            let value: String = serde_json::from_str(suffix).with_context(|| {
                format!(
                    "line {line_number}: expected one double-quoted name (JSON escapes allowed); quote the entire source path if it contains spaces"
                )
            })?;
            ensure!(
                !value.trim().is_empty(),
                "line {line_number}: display name must not be empty"
            );
            Some(clean_text(&value).replace('\n', " "))
        };
        subscriptions.push(Subscription {
            url,
            name,
            section: section.clone(),
        });
    }
    ensure!(
        !subscriptions.is_empty(),
        "No feeds configured. Add an HTTP(S) feed URL or local feed path, then run praeco --update."
    );
    Ok(subscriptions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_sections_names_and_order() {
        let feeds = parse("https://example.org/feed\n\n# Tech\nhttps://example.org/rss \"A \\\"Blog\\\"\"\nhttps://example.net/feed#part\n").unwrap();
        assert!(feeds[0].section.is_none());
        assert_eq!(feeds[1].section.as_deref(), Some("Tech"));
        assert_eq!(feeds[1].name.as_deref(), Some("A \"Blog\""));
        assert_eq!(feeds[2].url, "https://example.net/feed");
    }

    #[test]
    fn local_paths_resolve_from_the_subscription_directory() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        fs::create_dir(&config).unwrap();
        let urls = config.join("urls");
        let absolute = dir.path().join("absolute.xml");
        let file_url = Url::from_file_path(dir.path().join("url feed.xml")).unwrap();
        fs::write(&urls, format!(
            "# Local\n../feeds/first.xml \"First\"\n\"../feeds/feed with spaces # café.xml\" \"Second\"\n{}\n{}\n", absolute.display(), file_url
        )).unwrap();
        // Sources need not exist yet: a missing file is an update failure.
        let feeds = load(&urls).unwrap();
        assert_eq!(
            feeds[0].url,
            Url::from_file_path(dir.path().join("feeds/first.xml"))
                .unwrap()
                .to_string()
        );
        assert_eq!(
            feeds[1].url,
            Url::from_file_path(dir.path().join("feeds/feed with spaces # café.xml"))
                .unwrap()
                .to_string()
        );
        assert_eq!(feeds[1].name.as_deref(), Some("Second"));
        assert_eq!(feeds[1].section.as_deref(), Some("Local"));
        assert_eq!(
            feeds[2].url,
            Url::from_file_path(absolute).unwrap().to_string()
        );
        assert_eq!(feeds[3].url, file_url.to_string());
    }

    #[test]
    fn paths_and_file_urls_share_identity_and_duplicate_validation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("feed.xml");
        let url = Url::from_file_path(&path).unwrap().to_string();
        for spelling in [
            "./feed.xml".to_owned(),
            "nested/../feed.xml".to_owned(),
            path.display().to_string(),
            url.clone(),
            url.replacen("file:///", "file://localhost/", 1),
        ] {
            let feeds = parse_at(&spelling, dir.path()).unwrap();
            assert_eq!(feeds[0].url, url);
            let error = parse_at(&format!("{spelling}\n{url}"), dir.path())
                .unwrap_err()
                .to_string();
            assert!(error.contains("line 2") && error.contains("line 1"));
        }
        let feeds = parse_at("\"./a\\\"b.xml\" \"Quoted\"", dir.path()).unwrap();
        assert_eq!(
            local_path(&Url::parse(&feeds[0].url).unwrap()).unwrap(),
            dir.path().join("a\"b.xml")
        );
    }

    #[test]
    fn common_path_mistakes_have_actionable_diagnostics() {
        for source in ["~/feeds/news.xml", "$HOME/feeds/news.xml"] {
            let error = format!("{:#}", parse(source).unwrap_err());
            assert!(error.contains("line 1") && error.contains("absolute path"));
        }
        let error = format!("{:#}", parse("/tmp/my feed.xml").unwrap_err());
        assert!(error.contains("quote the entire source path"));
    }

    #[test]
    fn rejects_invalid_files_with_line_numbers() {
        for input in [
            "## Tech",
            "#",
            "# # Nested",
            "file://remote.example/tmp/feed",
            "file:///tmp/feed?query=1",
            "\"unterminated",
            "\"\"",
            "\"feed.xml\"\"name\"",
            "https://",
            "feed:unknown",
            "ftp://example.org/feed",
            "https://u:p@example.org/",
            "https://example.org/ unquoted",
            "https://example.org/ \"name\" extra",
            "https://example.org/ \"\"",
        ] {
            assert!(
                parse(input).unwrap_err().to_string().contains("line 1"),
                "{input}"
            );
        }
        let error = parse("https://example.org/feed\nhttps://example.org/feed#x")
            .unwrap_err()
            .to_string();
        assert!(error.contains("line 2") && error.contains("line 1"));
        assert!(parse("\n# Empty\n").is_err());
    }
}
