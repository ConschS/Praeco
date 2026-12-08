//! SQLite cache with short atomic writes. Network I/O never holds a transaction.
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::{
    model::{Article, Feed},
    subscriptions::Subscription,
    web::clean_text,
};

pub struct Store {
    connection: Connection,
}

const APPLICATION_ID: i64 = 0x5052_434f; // PRCO

/// Never adopt or modify an unrelated SQLite file. Legacy v1 is recognized by
/// its complete table/column/key shape, not merely by a user_version of 1.
fn validate_schema(connection: &Connection) -> Result<i64> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let owner: i64 = connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
    ensure!(
        (0..=3).contains(&version),
        "Unsupported cache schema {version}"
    );
    let mut query = connection.prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let tables = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if version == 0 {
        let objects: i64 = connection.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )?;
        ensure!(
            owner == 0 && objects == 0,
            "Not an empty Praeco cache; refusing to modify this database"
        );
        return Ok(0);
    }
    ensure!(
        tables
            == if version >= 3 {
                vec!["article_bodies", "entries", "feeds"]
            } else {
                vec!["entries", "feeds"]
            },
        "Not a recognized Praeco cache schema"
    );
    ensure!(
        (version == 1 && owner == 0) || owner == APPLICATION_ID,
        "Database belongs to another application"
    );
    let mut shapes = vec![
        (
            "feeds",
            vec![
                ("url", "TEXT", 0, 1),
                ("title", "TEXT", 1, 0),
                ("error", "TEXT", 0, 0),
            ],
        ),
        ("entries", {
            let mut columns = vec![
                ("feed", "TEXT", 1, 1),
                ("id", "TEXT", 1, 2),
                ("payload", "TEXT", 0, 0),
                ("sort_key", "INTEGER", 1, 0),
                ("read", "INTEGER", 1, 0),
            ];
            if version >= 2 {
                columns.push(("metadata", "TEXT", 0, 0));
            }
            columns
        }),
    ];
    if version >= 3 {
        shapes.push((
            "article_bodies",
            vec![
                ("feed", "TEXT", 1, 1),
                ("id", "TEXT", 1, 2),
                ("payload", "TEXT", 1, 0),
            ],
        ));
    }
    for (table, expected) in shapes {
        let mut query = connection.prepare(&format!("PRAGMA table_info({table})"))?;
        let columns = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i32>(3)?,
                    row.get::<_, i32>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ensure!(
            columns.len() == expected.len()
                && columns
                    .iter()
                    .zip(expected)
                    .all(|(actual, expected)| actual.0 == expected.0
                        && actual.1 == expected.1
                        && actual.2 == expected.2
                        && actual.3 == expected.3),
            "Invalid Praeco {table} schema"
        );
    }
    Ok(version)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_inner(path).with_context(|| format!("Cannot use cache {}. Check permissions, available disk space, and whether this is a Praeco SQLite database; the cache was not reset", path.display()))
    }

    fn open_inner(path: &Path) -> Result<Self> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("Cannot create cache directory {}", parent.display()))?;
        }
        let mut connection = Connection::open(path)
            .with_context(|| format!("Cannot open cache {}", path.display()))?;
        connection.busy_timeout(Duration::from_millis(250))?;
        if validate_schema(&connection)? < 3 {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Recheck after taking the migration lock: another process may have
            // initialized/upgraded this cache while this connection was waiting.
            let version = validate_schema(&transaction)?;
            match version {
                0 => transaction.execute_batch(
                    "CREATE TABLE feeds (url TEXT PRIMARY KEY, title TEXT NOT NULL, error TEXT);
                     CREATE TABLE entries (
                         feed TEXT NOT NULL, id TEXT NOT NULL, payload TEXT,
                         sort_key INTEGER NOT NULL, read INTEGER NOT NULL DEFAULT 0,
                         metadata TEXT, PRIMARY KEY(feed, id));
                     CREATE INDEX entry_order ON entries(feed, sort_key DESC, id);"
                )?,
                1 => transaction.execute_batch(
                    "ALTER TABLE entries ADD COLUMN metadata TEXT;
                     UPDATE entries SET metadata=json_set(payload, '$.body', '', '$.links', json('[]'), '$.images', json('[]'), '$.image_spans', json('[]'))
                     WHERE payload IS NOT NULL;"
                )?,
                _ => {}
            }
            if version < 3 {
                // Keep large payloads on separate pages. A metadata column after
                // a large SQLite TEXT would still traverse its overflow pages.
                transaction.execute_batch(
                    "CREATE TABLE article_bodies (feed TEXT NOT NULL, id TEXT NOT NULL, payload TEXT NOT NULL, PRIMARY KEY(feed,id));
                     INSERT INTO article_bodies SELECT feed,id,payload FROM entries WHERE payload IS NOT NULL;
                     UPDATE entries SET payload='1' WHERE payload IS NOT NULL;"
                )?;
            }
            transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
            transaction.pragma_update(None, "user_version", 3)?;
            transaction.commit()?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self { connection })
    }

    pub fn data_version(&self) -> Result<i64> {
        Ok(self
            .connection
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
    }

    pub fn load(&mut self, subscriptions: &[Subscription]) -> Result<Vec<Feed>> {
        // A consistent snapshot across all sources, even during a cron update.
        let transaction = self.connection.transaction()?;
        let mut feeds = Vec::new();
        for subscription in subscriptions {
            let metadata: Option<(String, Option<String>)> = transaction
                .query_row(
                    "SELECT title, error FROM feeds WHERE url = ?1",
                    [&subscription.url],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let (title, error) = metadata.unwrap_or_else(|| (subscription.url.clone(), None));
            let mut query = transaction.prepare(
                "SELECT metadata, read FROM entries WHERE feed = ?1 AND payload IS NOT NULL
                 ORDER BY sort_key DESC, id LIMIT 15",
            )?;
            let entries = query
                .query_map([&subscription.url], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
                })?
                .map(|row| {
                    let (payload, read) = row?;
                    let mut article: Article =
                        serde_json::from_str(&payload).context("Invalid cached article")?;
                    article.read = read;
                    article.body_loaded = false;
                    Ok(article)
                })
                .collect::<Result<Vec<_>>>()?;
            feeds.push(Feed {
                id: subscription.url.clone(),
                title: subscription.name.clone().unwrap_or(title),
                section: subscription.section.clone(),
                entries,
                error,
            });
        }
        transaction.commit()?;
        Ok(feeds)
    }

    /// Only the selected article is deserialized in full when opening the reader.
    pub fn article(&self, feed: &str, id: &str) -> Result<Article> {
        let record: Option<(Option<String>, bool)> = self
            .connection
            .query_row(
                "SELECT b.payload,e.read FROM article_bodies b JOIN entries e ON e.feed=b.feed AND e.id=b.id WHERE e.feed=?1 AND e.id=?2 AND e.payload IS NOT NULL",
                params![feed, id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (payload, read) =
            record.context("Article is no longer cached; return to the list and refresh")?;
        let payload =
            payload.context("Article is no longer cached; return to the list and refresh")?;
        let mut article: Article =
            serde_json::from_str(&payload).context("Invalid cached article")?;
        article.read = read;
        article.recover_linked_images();
        Ok(article)
    }

    pub fn merge(&mut self, feed: &Feed) -> Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_micros()
            .min(i64::MAX as u128) as i64;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO feeds(url, title) VALUES (?1, ?2)
             ON CONFLICT(url) DO UPDATE SET title=excluded.title, error=NULL",
            params![feed.id, feed.title],
        )?;
        // The legacy payload column is only a retention/presence marker now;
        // full JSON is physically separate from the small list metadata rows.
        for (index, entry) in feed.entries.iter().enumerate() {
            let sort_key = entry
                .published
                .as_deref()
                .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
                .map(|date| date.timestamp_micros());
            // Missing dates retain their original first-seen ordering on repeat refresh.
            transaction.execute(
                "INSERT INTO entries(feed, id, payload, sort_key, metadata) VALUES (?1, ?2, ?3, ?4, ?6)
                 ON CONFLICT(feed, id) DO UPDATE SET payload=excluded.payload,
                     metadata=excluded.metadata, sort_key=COALESCE(?5, entries.sort_key)",
                params![
                    feed.id,
                    entry.id,
                    "1",
                    sort_key.unwrap_or(now.saturating_sub(index as i64)),
                    sort_key,
                    serde_json::to_string(&serde_json::json!({
                        "id": entry.id, "title": entry.title, "url": entry.url,
                        "body": "", "published": entry.published,
                        "read": entry.read, "summary_only": entry.summary_only
                    }))?
                ],
            )?;
            transaction.execute(
                "INSERT INTO article_bodies(feed,id,payload) VALUES (?1,?2,?3)
                ON CONFLICT(feed,id) DO UPDATE SET payload=excluded.payload",
                params![feed.id, entry.id, serde_json::to_string(entry)?],
            )?;
        }
        // Keep lightweight identity/read/order metadata, but at most 15 article bodies.
        // Items absent from a new response remain available until displaced by newer ones.
        transaction.execute(
            "UPDATE entries SET payload=NULL, metadata=NULL WHERE feed=?1 AND payload IS NOT NULL
             AND id NOT IN (SELECT id FROM entries WHERE feed=?1 AND payload IS NOT NULL
                            ORDER BY sort_key DESC, id LIMIT 15)",
            [&feed.id],
        )?;
        transaction.execute(
            "DELETE FROM article_bodies WHERE feed=?1 AND id NOT IN (
            SELECT id FROM entries WHERE feed=?1 AND payload IS NOT NULL)",
            [&feed.id],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn record_failure(&mut self, url: &str, error: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO feeds(url, title, error) VALUES (?1, ?1, ?2)
             ON CONFLICT(url) DO UPDATE SET error=excluded.error",
            params![url, clean_text(error)],
        )?;
        Ok(())
    }

    /// Write only the entries changed by the user's action, in either direction.
    /// Refresh merges never overwrite these flags; explicit changes are last-commit-wins.
    pub fn set_read_states(&mut self, changes: &[(String, String, bool)]) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (feed, id, read) in changes {
            transaction.execute(
                "UPDATE entries SET read=?3 WHERE feed=?1 AND id=?2",
                params![feed, id, read],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub fn mark_read(&mut self, ids: &[(String, String)]) -> Result<()> {
        self.set_read_states(
            &ids.iter()
                .map(|(feed, id)| (feed.clone(), id.clone(), true))
                .collect::<Vec<_>>(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{subscriptions, web};
    use tempfile::tempdir;
    use url::Url;

    fn source() -> Vec<Subscription> {
        subscriptions::parse("https://example.org/feed \"Custom title\"").unwrap()
    }

    fn parsed(bytes: &[u8]) -> Feed {
        web::parse(
            bytes,
            &source()[0].url,
            &Url::parse(&source()[0].url).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn invalid_cache_is_explained_without_resetting_it() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        fs::write(&database, "not a SQLite database").unwrap();
        let error = match Store::open(&database) {
            Ok(_) => panic!("accepted invalid cache"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains(&database.display().to_string())
                && error.contains("cache was not reset")
        );
        assert_eq!(
            fs::read_to_string(&database).unwrap(),
            "not a SQLite database"
        );
        let error = match Store::open(&database.join("child")) {
            Ok(_) => panic!("accepted invalid parent"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains("Cannot create cache directory"));
    }

    #[test]
    fn durable_merge_read_state_retention_and_failures() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cache.sqlite3");
        let initial = parsed(include_bytes!("../fixtures/atom/systems-notebook.xml"));
        let snapshot = parsed(include_bytes!(
            "../fixtures/atom/snapshots/systems-notebook-updated.xml"
        ));
        let mut store = Store::open(&path).unwrap();
        store.merge(&initial).unwrap();
        let feed = store.load(&source()).unwrap().remove(0);
        assert_eq!(feed.entries.len(), 15);
        assert_eq!(feed.title, "Custom title");
        let selected = feed.entries[0].id.clone();
        let evicted = feed.entries.last().unwrap().id.clone();
        store
            .mark_read(&[
                (feed.id.clone(), selected.clone()),
                (feed.id.clone(), evicted.clone()),
            ])
            .unwrap();
        drop(store);
        let mut store = Store::open(&path).unwrap();
        assert!(store.load(&source()).unwrap()[0].entries[0].read);
        store.merge(&snapshot).unwrap();
        store.merge(&snapshot).unwrap();
        let feed = store.load(&source()).unwrap().remove(0);
        assert_eq!(feed.entries.len(), 15);
        assert!(
            feed.entries
                .iter()
                .find(|entry| entry.id == selected)
                .unwrap()
                .read
        );
        assert!(!feed.entries[0].read);
        assert_eq!(feed.entries[0].id, snapshot.entries[0].id);
        let evicted_state: (Option<String>, bool) = store
            .connection
            .query_row(
                "SELECT payload, read FROM entries WHERE feed=?1 AND id=?2",
                params![feed.id, evicted],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(evicted_state.0.is_none() && evicted_state.1);
        store.merge(&initial).unwrap();
        assert!(
            !store.load(&source()).unwrap()[0]
                .entries
                .iter()
                .any(|entry| entry.id == evicted)
        );
        store.record_failure(&feed.id, "broken feed").unwrap();
        let cached = store.load(&source()).unwrap().remove(0);
        assert_eq!(cached.entries.len(), 15);
        assert_eq!(cached.error.as_deref(), Some("broken feed"));
        store.merge(&snapshot).unwrap();
        assert!(store.load(&source()).unwrap()[0].error.is_none());
        let bodies: usize = store
            .connection
            .query_row(
                "SELECT count(*) FROM entries WHERE payload IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(bodies, 15);
        assert_eq!(
            store
                .connection
                .query_row("SELECT count(*) FROM article_bodies", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            15
        );
    }

    #[test]
    fn concurrent_connections_do_not_lose_read_state() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cache.sqlite3");
        let mut ui = Store::open(&path).unwrap();
        let mut updater = Store::open(&path).unwrap();
        let feed = parsed(include_bytes!("../fixtures/atom/world-dispatch.xml"));
        updater.merge(&feed).unwrap();
        let version = ui.data_version().unwrap();
        let id = feed.entries[0].id.clone();
        ui.mark_read(&[(feed.id.clone(), id.clone())]).unwrap();
        updater.merge(&feed).unwrap();
        assert_ne!(version, ui.data_version().unwrap());
        assert!(
            ui.load(&source()).unwrap()[0]
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .unwrap()
                .read
        );
    }

    #[test]
    fn undated_entries_keep_order_and_read_metadata_after_eviction() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("cache")).unwrap();
        let mut feed = parsed(include_bytes!("../fixtures/atom/systems-notebook.xml"));
        for entry in &mut feed.entries {
            entry.published = None;
        }
        store.merge(&feed).unwrap();
        let id = feed.entries[0].id.clone();
        store.mark_read(&[(feed.id.clone(), id.clone())]).unwrap();
        let before: Vec<_> = store.load(&source()).unwrap()[0]
            .entries
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        feed.entries.reverse();
        store.merge(&feed).unwrap();
        let after: Vec<_> = store.load(&source()).unwrap()[0]
            .entries
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        assert_eq!(before, after);
        assert!(store.load(&source()).unwrap()[0].entries[0].read);
    }

    #[test]
    fn version_one_migration_preserves_content_order_and_read_state() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("legacy.sqlite");
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TABLE feeds(url TEXT PRIMARY KEY, title TEXT NOT NULL, error TEXT);
            CREATE TABLE entries(feed TEXT NOT NULL, id TEXT NOT NULL, payload TEXT, sort_key INTEGER NOT NULL,
                read INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(feed,id));
            CREATE INDEX entry_order ON entries(feed,sort_key DESC,id);
            PRAGMA user_version=1;").unwrap();
        let feed = parsed(include_bytes!("../fixtures/atom/world-dispatch.xml"));
        let article = &feed.entries[0];
        connection
            .execute(
                "INSERT INTO feeds VALUES (?1,?2,NULL)",
                params![feed.id, feed.title],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO entries VALUES (?1,?2,?3,42,1)",
                params![feed.id, article.id, serde_json::to_string(article).unwrap()],
            )
            .unwrap();
        drop(connection);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(validate_schema(&store.connection).unwrap(), 3);
        let metadata = store.load(&source()).unwrap();
        assert!(metadata[0].entries[0].read);
        assert!(metadata[0].entries[0].body.is_empty());
        assert!(!metadata[0].entries[0].body_loaded);
        let full = store.article(&feed.id, &article.id).unwrap();
        assert_eq!(full.body, article.body);
        assert_eq!(full.links, article.links);
        assert!(full.read && full.body_loaded);
        drop(store);
        assert!(Store::open(&path).is_ok());
    }

    #[test]
    fn metadata_column_version_two_upgrades_to_physically_separate_bodies() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("v2.sqlite");
        let mut store = Store::open(&path).unwrap();
        let feed = parsed(include_bytes!("../fixtures/atom/world-dispatch.xml"));
        store.merge(&feed).unwrap();
        let id = feed.entries[0].id.clone();
        store.mark_read(&[(feed.id.clone(), id.clone())]).unwrap();
        store.connection.execute_batch("UPDATE entries SET payload=(SELECT payload FROM article_bodies b WHERE b.feed=entries.feed AND b.id=entries.id) WHERE payload IS NOT NULL;
            DROP TABLE article_bodies; PRAGMA user_version=2;").unwrap();
        drop(store);
        let mut upgraded = Store::open(&path).unwrap();
        assert_eq!(validate_schema(&upgraded.connection).unwrap(), 3);
        assert_eq!(
            upgraded.article(&feed.id, &id).unwrap().body,
            feed.entries[0].body
        );
        assert!(upgraded.article(&feed.id, &id).unwrap().read);
        assert!(!upgraded.load(&source()).unwrap()[0].entries[0].body_loaded);
        let markers: usize = upgraded
            .connection
            .query_row(
                "SELECT count(*) FROM entries WHERE payload='1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(markers, feed.entries.len());
    }

    #[test]
    fn unrelated_and_malformed_databases_are_not_modified() {
        for sql in [
            "CREATE TABLE unrelated(value TEXT);",
            "CREATE VIEW unrelated AS SELECT 1;",
            "CREATE TABLE feeds(url TEXT); CREATE TABLE entries(id TEXT); PRAGMA user_version=1;",
            "CREATE TABLE unrelated(value TEXT); PRAGMA user_version=2; PRAGMA application_id=123;",
        ] {
            let dir = tempdir().unwrap();
            let path = dir.path().join("wrong.sqlite");
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch(sql).unwrap();
            let version: i64 = connection
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            let schema: String = connection
                .query_row("SELECT group_concat(sql) FROM sqlite_schema", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert!(Store::open(&path).is_err());
            assert_eq!(
                connection
                    .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                version
            );
            assert_eq!(
                connection
                    .query_row("SELECT group_concat(sql) FROM sqlite_schema", [], |row| row
                        .get::<_, String>(0))
                    .unwrap(),
                schema
            );
            assert_eq!(
                connection
                    .pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))
                    .unwrap(),
                "delete"
            );
        }
    }

    #[test]
    fn metadata_snapshots_omit_payloads_and_lazy_body_uses_current_read_flag() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("cache")).unwrap();
        let feed = parsed(include_bytes!("../fixtures/atom/systems-notebook.xml"));
        store.merge(&feed).unwrap();
        let rows = store.load(&source()).unwrap();
        assert!(rows[0].entries.iter().all(|entry| !entry.body_loaded
            && entry.body.is_empty()
            && entry.links.is_empty()
            && entry.images.is_empty()));
        let id = &rows[0].entries[0].id;
        store.mark_read(&[(feed.id.clone(), id.clone())]).unwrap();
        let full = store.article(&feed.id, id).unwrap();
        assert!(full.read && full.body_loaded && !full.body.is_empty());
    }

    #[test]
    fn renamed_and_reordered_subscriptions_keep_cache_identity() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("cache")).unwrap();
        let feed = parsed(include_bytes!("../fixtures/atom/world-dispatch.xml"));
        store.merge(&feed).unwrap();
        let subscriptions = subscriptions::parse(
            "# Moved\nhttps://other.example/rss\nhttps://example.org/feed \"Renamed\"",
        )
        .unwrap();
        let loaded = store.load(&subscriptions).unwrap();
        assert!(loaded[0].entries.is_empty());
        assert_eq!(loaded[1].title, "Renamed");
        assert_eq!(loaded[1].entries.len(), feed.entries.len());
        assert_eq!(loaded[1].section.as_deref(), Some("Moved"));
    }
}
