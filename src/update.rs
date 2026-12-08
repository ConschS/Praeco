//! One updater at a time across the TUI and headless command.
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use fs2::FileExt;

use crate::{
    store::Store,
    subscriptions::{Subscription, display_source},
    web,
};

#[derive(Debug)]
pub struct Progress {
    pub current: usize,
    pub total: usize,
    pub source: String,
}

impl Progress {
    pub fn status(&self) -> String {
        format!("Fetching {}/{} · {}", self.current, self.total, self.source)
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub updated: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        format!("Updated {} feed(s); {} failed", self.updated, self.failed)
    }
}

fn lock_path(database: &Path) -> PathBuf {
    let mut path = database.as_os_str().to_owned();
    path.push(".update.lock");
    path.into()
}

fn lock(database: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path(database))
        .with_context(|| format!("Cannot open updater lock {}", lock_path(database).display()))?;
    FileExt::try_lock_exclusive(&file)
        .context("Another Praeco update is already running; try again later")?;
    Ok(file)
}

pub fn refresh(database: &Path, subscriptions: &[Subscription]) -> Result<Report> {
    refresh_with_progress(database, subscriptions, |_| {})
}

pub fn refresh_with_progress(
    database: &Path,
    subscriptions: &[Subscription],
    mut progress: impl FnMut(Progress),
) -> Result<Report> {
    let mut store = Store::open(database)?;
    let _lock = lock(database)?;
    let client = web::client()?;
    let mut report = Report::default();
    // Fetch and commit each source in subscription order before starting the next.
    for (index, subscription) in subscriptions.iter().enumerate() {
        let source = display_source(&subscription.url);
        progress(Progress {
            current: index + 1,
            total: subscriptions.len(),
            source: web::clean_text(
                &subscription
                    .name
                    .as_ref()
                    .map_or_else(|| source.clone(), |name| format!("{name} ({source})")),
            )
            .replace(['\n', '\t'], " "),
        });
        match web::fetch(&client, &subscription.url).and_then(|feed| store.merge(&feed)) {
            Ok(()) => report.updated += 1,
            Err(error) => {
                report.failed += 1;
                let error = web::clean_text(&format!("{error:#}"));
                let source = display_source(&subscription.url);
                report.errors.push(format!("{source}: {error}"));
                if let Err(save_error) = store.record_failure(&subscription.url, &error) {
                    // Keep reporting the original failure and try remaining sources,
                    // even if recording the diagnostic itself fails.
                    report.errors.push(web::clean_text(&format!(
                        "{source}: Could not save update failure to the cache: {save_error:#}"
                    )));
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    use tempfile::tempdir;

    #[test]
    fn overlapping_updaters_are_rejected_and_lock_releases() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cache");
        let first = lock(&path).unwrap();
        assert!(lock(&path).is_err());
        drop(first);
        assert!(lock(&path).is_ok());
    }

    #[test]
    fn failure_to_save_an_error_does_not_stop_the_remaining_sources() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        Store::open(&database).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let path = database.clone();
        let server = thread::spawn(move || {
            let mut lock = None;
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let _ = stream.read(&mut [0; 8192]);
                if lock.is_none() {
                    let connection = rusqlite::Connection::open(&path).unwrap();
                    connection.execute_batch("BEGIN IMMEDIATE").unwrap();
                    lock = Some(connection);
                }
                stream.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
            let _ = wait.recv();
            lock.unwrap().execute_batch("ROLLBACK").unwrap();
        });
        let sources =
            crate::subscriptions::parse(&format!("http://{address}/one\nhttp://{address}/two"))
                .unwrap();
        let result = refresh(&database, &sources);
        release.send(()).unwrap();
        server.join().unwrap();
        let report = result.unwrap();
        assert_eq!(report.updated, 0);
        assert_eq!(report.failed, 2);
        assert_eq!(report.errors.len(), 4);
        assert!(
            report
                .errors
                .iter()
                .any(|error| error.contains("Could not save update failure"))
        );
        assert!(report.summary().contains("2 failed"));
    }

    #[test]
    fn normalization_limit_failure_preserves_the_previous_body_and_read_state() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("feed.xml");
        let database = dir.path().join("cache");
        std::fs::write(&path, include_bytes!("../fixtures/atom/world-dispatch.xml")).unwrap();
        let url = url::Url::from_file_path(&path).unwrap().to_string();
        let sources = vec![Subscription {
            url: url.clone(),
            name: None,
            section: None,
        }];
        assert_eq!(refresh(&database, &sources).unwrap().updated, 1);
        let mut store = Store::open(&database).unwrap();
        let before = store.load(&sources).unwrap();
        let id = before[0].entries[0].id.clone();
        let body = store.article(&url, &id).unwrap().body;
        store.mark_read(&[(url.clone(), id.clone())]).unwrap();
        let oversized = format!(
            "<rss version='2.0'><channel><title>New</title><item><guid>bad</guid><description>{}</description></item></channel></rss>",
            "x".repeat(crate::content::MAX_ARTICLE_BYTES + 1)
        );
        std::fs::write(path, oversized).unwrap();
        let report = refresh(&database, &sources).unwrap();
        assert_eq!(report.failed, 1);
        assert_eq!(report.updated, 0);
        let after = store.load(&sources).unwrap();
        assert!(after[0].error.is_some());
        assert_eq!(after[0].entries.len(), before[0].entries.len());
        let retained = store.article(&url, &id).unwrap();
        assert_eq!(retained.body, body);
        assert!(retained.read);
    }

    #[test]
    fn local_update_retains_read_state_and_cache_when_files_break() {
        use std::fs;
        let dir = tempdir().unwrap();
        let sources_dir = dir.path().join("feeds");
        fs::create_dir(&sources_dir).unwrap();
        let first = sources_dir.join("notebook.xml");
        let second = sources_dir.join("dispatch.xml");
        let third = sources_dir.join("city desk.xml");
        fs::write(
            &first,
            include_bytes!("../fixtures/atom/systems-notebook.xml"),
        )
        .unwrap();
        fs::write(
            &second,
            include_bytes!("../fixtures/atom/world-dispatch.xml"),
        )
        .unwrap();
        fs::write(&third, include_bytes!("../fixtures/atom/city-desk.xml")).unwrap();
        let urls = dir.path().join("urls");
        fs::write(
            &urls,
            format!(
                "# Local\nfeeds/notebook.xml \"Notebook\"\n{}\n{}\n",
                second.display(),
                url::Url::from_file_path(&third).unwrap()
            ),
        )
        .unwrap();
        let subscriptions = crate::subscriptions::load(&urls).unwrap();
        let database = dir.path().join("cache");
        let report = refresh(&database, &subscriptions).unwrap();
        assert_eq!(report.updated, 3);
        assert!(report.errors.is_empty());
        let mut store = Store::open(&database).unwrap();
        let feeds = store.load(&subscriptions).unwrap();
        assert_eq!(feeds[0].entries.len(), 15);
        assert_eq!(feeds[0].title, "Notebook");
        let selected = feeds[0].entries[0].id.clone();
        store
            .mark_read(&[(feeds[0].id.clone(), selected.clone())])
            .unwrap();
        fs::write(
            &first,
            include_bytes!("../fixtures/atom/snapshots/systems-notebook-updated.xml"),
        )
        .unwrap();
        assert_eq!(refresh(&database, &subscriptions).unwrap().updated, 3);
        drop(store);
        let mut store = Store::open(&database).unwrap();
        let cached = store.load(&subscriptions).unwrap();
        assert_eq!(cached[0].entries.len(), 15);
        assert!(
            cached[0]
                .entries
                .iter()
                .find(|entry| entry.id == selected)
                .unwrap()
                .read
        );
        fs::remove_file(&first).unwrap();
        fs::write(&second, "not XML").unwrap();
        let report = refresh(&database, &subscriptions).unwrap();
        assert_eq!(report.updated, 1);
        assert_eq!(report.errors.len(), 2);
        let failed = store.load(&subscriptions).unwrap();
        for index in 0..2 {
            assert!(failed[index].error.is_some());
            assert_eq!(failed[index].entries.len(), cached[index].entries.len());
        }
        assert!(
            failed[0]
                .entries
                .iter()
                .find(|entry| entry.id == selected)
                .unwrap()
                .read
        );
        assert!(failed[2].error.is_none());
    }

    #[test]
    fn http_update_partial_failure_and_restart_offline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut request = [0; 8192];
                let count = stream.read(&mut request).unwrap();
                let good = String::from_utf8_lossy(&request[..count]).starts_with("GET /good ");
                let (status, body): (&str, &[u8]) = if good {
                    (
                        "200 OK",
                        include_bytes!("../fixtures/atom/world-dispatch.xml"),
                    )
                } else {
                    ("500 Internal Server Error", b"unavailable")
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        let sources = crate::subscriptions::parse(&format!(
            "http://{address}/bad\nhttp://{address}/good \"Live feed\""
        ))
        .unwrap();
        let dir = tempdir().unwrap();
        let path = dir.path().join("cache");
        let report = refresh(&path, &sources).unwrap();
        assert_eq!(report.updated, 1);
        assert_eq!(report.errors.len(), 1);
        server.join().unwrap();
        let mut store = Store::open(&path).unwrap();
        let feeds = store.load(&sources).unwrap();
        assert!(feeds[0].error.is_some());
        assert_eq!(feeds[1].title, "Live feed");
        assert!(!feeds[1].entries.is_empty());
        let selected = feeds[1].entries[0].id.clone();
        store
            .mark_read(&[(sources[1].url.clone(), selected)])
            .unwrap();
        drop(store);
        let mut reopened = Store::open(&path).unwrap();
        assert!(reopened.load(&sources).unwrap()[1].entries[0].read);
        // No listener is running: reading the cache requires no network.
        let report = refresh(&path, &sources).unwrap();
        assert_eq!(report.errors.len(), 2);
        assert_eq!(
            reopened.load(&sources).unwrap()[1].entries.len(),
            feeds[1].entries.len()
        );
    }
}
