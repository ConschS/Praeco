mod app;
mod cli;
mod config;
mod content;
mod demo;
mod external;
mod images;
mod input;
mod logo;
mod model;
mod search;
mod store;
mod subscriptions;
mod text_layout;
mod ui;
mod update;
mod web;
mod xml_base;

use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use crossterm::event::{self, Event};
use ratatui::DefaultTerminal;

use app::{Action, App, Screen};
use store::Store;
use subscriptions::Subscription;

fn main() -> ExitCode {
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", web::clean_text(&format!("Praeco: {error:#}")));
            ExitCode::FAILURE
        }
    }
}

fn start() -> Result<()> {
    let options = cli::Options::parse(std::env::args_os().skip(1))?;
    if options.help {
        print!("{}", cli::HELP);
        return Ok(());
    }
    if !options.update {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "An interactive terminal is required; use --update for a headless refresh or --help for usage"
        );
    }
    let config = if options.demo || options.update {
        config::Config::default()
    } else {
        config::Config::load(&options.config_path()?, options.config.is_some())?
    };
    let enable_images = options.images;
    let inline_images = options.inline_images;
    let (mut app, mut live) = if options.demo {
        (App::new(demo::data()), None)
    } else {
        let headless = options.update;
        let (urls, database) = options.paths()?;
        let subscriptions = subscriptions::load(&urls)?;
        if headless {
            let report = update::refresh(&database, &subscriptions)?;
            println!("{}", report.summary());
            for error in &report.errors {
                eprintln!("{error}");
            }
            ensure!(
                report.errors.is_empty(),
                "Some feeds failed; their previous cached content was preserved"
            );
            return Ok(());
        }
        let mut store = Store::open(&database)?;
        let version = store.data_version()?;
        let mut app = App::new(store.load(&subscriptions)?);
        let failed = app.feeds.iter().filter(|feed| feed.error.is_some()).count();
        if failed > 0 {
            app.notice =
                format!("{failed} source(s) failed their last update; e for details; R retries");
        } else if app.feeds.iter().all(|feed| feed.entries.is_empty()) {
            app.notice = "Cache is empty. Press R to fetch all feeds; ? for help".into();
        }
        (
            app,
            Some(Live {
                store,
                database,
                subscriptions,
                version,
                worker: None,
                reload: None,
                last_poll: Instant::now(),
            }),
        )
    };
    let mut terminal = ratatui::try_init().inspect_err(|_| ratatui::restore())?;
    let result = run(
        &mut terminal,
        &mut app,
        &mut live,
        enable_images,
        inline_images,
        &config,
    );
    ratatui::restore();
    result
}

enum UpdateEvent {
    Fetching(update::Progress),
    Finished(Result<update::Report>),
}

struct Reload {
    version: i64,
    read_revision: u64,
    receiver: Receiver<Result<Vec<model::Feed>>>,
}

struct Live {
    store: Store,
    reload: Option<Reload>,
    database: PathBuf,
    subscriptions: Vec<Subscription>,
    version: i64,
    worker: Option<Receiver<UpdateEvent>>,
    last_poll: Instant,
}

impl Live {
    fn refresh(&mut self, app: &mut App) -> Result<()> {
        if self.worker.is_some() {
            app.notice = "An update is already running".into();
            return Ok(());
        }
        let database = self.database.clone();
        let subscriptions = self.subscriptions.clone();
        let (sender, receiver) = mpsc::channel();
        // Dropping the handle never waits on network work when the user quits.
        thread::Builder::new()
            .name("praeco-update".into())
            .spawn(move || {
                let result = update::refresh_with_progress(&database, &subscriptions, |progress| {
                    let _ = sender.send(UpdateEvent::Fetching(progress));
                });
                let _ = sender.send(UpdateEvent::Finished(result));
            })?;
        self.worker = Some(receiver);
        app.fetch_status = Some("Preparing feed update…".into());
        Ok(())
    }

    fn tick(&mut self, app: &mut App) -> Result<bool> {
        let mut changed = false;
        // Drain queued progress so the bar describes the current request, rather
        // than lagging one feed behind per UI tick. Navigation never clears it.
        while let Some(receiver) = &self.worker {
            let event = match receiver.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Disconnected) => UpdateEvent::Finished(Err(anyhow::anyhow!(
                    "Update worker stopped unexpectedly"
                ))),
                Err(TryRecvError::Empty) => break,
            };
            match event {
                UpdateEvent::Fetching(progress) => {
                    app.fetch_status = Some(progress.status());
                    changed = true;
                }
                UpdateEvent::Finished(result) => {
                    self.worker = None;
                    app.fetch_status = None;
                    let notice = match result {
                        Ok(report) => {
                            for error in &report.errors {
                                app.record_error(error);
                            }
                            if report.errors.is_empty() {
                                report.summary()
                            } else {
                                format!("{} · e for details; R retries", report.summary())
                            }
                        }
                        Err(error) => {
                            app.record_error(&format!("Update failed: {error:#}"));
                            "Update failed; e for details; R retries".into()
                        }
                    };
                    app.notice = web::clean_text(&notice);
                    self.last_poll = Instant::now() - Duration::from_secs(1);
                    changed = true;
                }
            }
        }
        // Preserve the reader's in-memory snapshot until returning to a list.
        // Also avoid changing the origin of an in-progress find/count command.
        let can_reload = app.screen != Screen::Reader
            && app.find.is_none()
            && app.count.is_none()
            && !app.pending_g;
        if can_reload {
            if let Some(reload) = &self.reload {
                let result = match reload.receiver.try_recv() {
                    Ok(result) => Some(result),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                        "Cache reload worker stopped unexpectedly"
                    ))),
                };
                if let Some(result) = result {
                    let reload = self.reload.take().unwrap();
                    let feeds = result?;
                    // A read action may have committed after the worker took its
                    // snapshot. Never overwrite that action with stale flags.
                    if reload.read_revision == app.read_revision {
                        app.replace_feeds(feeds);
                        self.version = reload.version;
                        changed = true;
                    } else {
                        self.last_poll = Instant::now() - Duration::from_secs(1);
                    }
                }
            }
            if self.reload.is_none() && self.last_poll.elapsed() >= Duration::from_secs(1) {
                self.last_poll = Instant::now();
                let version = self.store.data_version()?;
                if version != self.version {
                    let database = self.database.clone();
                    let subscriptions = self.subscriptions.clone();
                    let (sender, receiver) = mpsc::channel();
                    thread::Builder::new()
                        .name("praeco-cache-reload".into())
                        .spawn(move || {
                            let result = Store::open(&database)
                                .and_then(|mut store| store.load(&subscriptions));
                            let _ = sender.send(result);
                        })?;
                    self.reload = Some(Reload {
                        version,
                        read_revision: app.read_revision,
                        receiver,
                    });
                }
            }
        }
        Ok(changed)
    }
}

/// Persist actual read-state changes in either direction, not a whole-library snapshot.
fn apply_action(app: &mut App, action: Action, store: Option<&mut Store>) -> Result<()> {
    let Some(store) = store else {
        app.update(action);
        return Ok(());
    };
    let previous_screen = app.screen;
    let previous_source = app.source_row;
    let previous_row = app.entry_row();
    let previous_scroll = app.reader_scroll;
    let previous_limit = app.reader_max_scroll;
    let changed = app.update(action);
    if app.screen == Screen::Reader
        && app
            .selected_article()
            .is_some_and(|entry| !entry.body_loaded)
    {
        let feed = app.selected_feed().unwrap().id.clone();
        let entry = app.selected_article().unwrap();
        match store.article(&feed, &entry.id) {
            Ok(mut article) => {
                article.read = entry.read;
                let row = app.entry_row();
                app.feeds[app.source_row].entries[row] = article;
                app.reader_revision = app.reader_revision.wrapping_add(1);
            }
            Err(error) => {
                app.rollback_reads(&changed);
                app.restore_position(
                    previous_screen,
                    previous_source,
                    previous_row,
                    previous_scroll,
                    previous_limit,
                );
                return Err(error);
            }
        }
    }
    if previous_screen == Screen::Reader
        && (app.screen != Screen::Reader
            || app.source_row != previous_source
            || app.entry_row() != previous_row)
        && let Some(entry) = app
            .feeds
            .get_mut(previous_source)
            .and_then(|feed| feed.entries.get_mut(previous_row))
    {
        entry.body = String::new();
        entry.links.clear();
        entry.images.clear();
        entry.image_spans.clear();
        entry.body_loaded = false;
    }
    if changed.is_empty() {
        return Ok(());
    }
    let writes = changed
        .iter()
        .map(|change| (change.feed.clone(), change.id.clone(), change.after))
        .collect::<Vec<_>>();
    if let Err(error) = store.set_read_states(&writes) {
        app.rollback_reads(&changed);
        if action == Action::MarkRead {
            app.restore_position(
                previous_screen,
                previous_source,
                previous_row,
                previous_scroll,
                previous_limit,
            );
        }
        bail!("Read state was not saved; try r again: {error:#}");
    }
    Ok(())
}

/// Fullscreen redraw without Terminal::clear's blocking cursor-position query.
/// Recreate diff buffers after another program has owned the screen.
fn redraw_terminal(terminal: &mut DefaultTerminal) -> Result<()> {
    crossterm::execute!(
        io::stdout(),
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
        crossterm::cursor::MoveTo(0, 0)
    )?;
    *terminal = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(io::stdout()))?;
    Ok(())
}

/// Give foreground tools the real terminal, then restore the reader even when
/// spawning or the program itself fails. Background tools never inherit TUI I/O.
fn launch_link(
    terminal: &mut DefaultTerminal,
    view: &mut ui::ViewState,
    launcher: &mut external::Launcher,
    action: &config::LinkAction,
    url: &str,
) -> Result<Result<()>> {
    if action.mode == config::Mode::Background {
        return Ok(launcher.background(action, url));
    }
    let mut command = match external::command(action, url) {
        Ok(command) => command,
        Err(error) => return Ok(Err(error)),
    };
    ratatui::try_restore()?;
    let result = (|| -> Result<()> {
        // The TUI notice would disappear with the alternate screen. Repeat it
        // on the program's terminal so it stays visible during silent startup.
        let mut output = io::stdout();
        writeln!(output, "{}", external::opening_notice(action))?;
        output.flush()?;
        external::foreground(&mut command)
    })();
    // Restore before propagating any child error. Failure to re-enter the TUI
    // is fatal; start() restores normal terminal state on the way out.
    crossterm::terminal::enable_raw_mode()?;
    crossterm::execute!(io::stdout(), crossterm::terminal::EnterAlternateScreen)?;
    redraw_terminal(terminal)?;
    view.images.reset_terminal();
    Ok(result)
}

fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    live: &mut Option<Live>,
    enable_images: bool,
    inline_images: bool,
    config: &config::Config,
) -> Result<()> {
    let mut view = ui::ViewState::default();
    view.inline_images = inline_images;
    view.link_help = config.help_lines();
    let mut launcher = external::Launcher::default();
    let mut dirty = true;
    while !app.quit {
        for error in launcher.tick() {
            app.report_error(&error);
            dirty = true;
        }
        dirty |= view.images.tick();
        if let Some(live) = live {
            match live.tick(app) {
                Ok(changed) => dirty |= changed,
                Err(error) => {
                    app.report_error(&format!("Cache reload failed: {error:#}"));
                    dirty = true;
                }
            }
        }
        if dirty {
            // Don't query terminal graphics capabilities until an image is requested.
            // Articles without images must not wait for terminal detection.
            if enable_images
                && !view.images.is_enabled()
                && app.screen == Screen::Reader
                && !app.show_help
                && !app.show_errors
                && inline_images
                && app
                    .selected_article()
                    .is_some_and(|entry| !entry.images.is_empty())
                && let Some(live) = live
            {
                let picker = ratatui_image::picker::Picker::from_query_stdio()
                    .unwrap_or_else(|_| ratatui_image::picker::Picker::halfblocks());
                view.images = images::Gallery::enabled(images::cache_path(&live.database), picker);
                // Capability queries can write into the alternate screen.
                redraw_terminal(terminal)?;
            }
            terminal.draw(|frame| ui::draw(frame, app, &mut view))?;
            dirty = false;
        }
        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        match event::read()? {
            Event::Key(key) => {
                if let Some(action) = input::configured_action(
                    key,
                    app.find.as_ref().is_some_and(|find| find.editing),
                    config,
                ) {
                    let result = if action == Action::Refresh
                        && !app.show_help
                        && app.find.is_none()
                        && let Some(live) = live
                    {
                        app.count = None;
                        app.pending_g = false;
                        live.refresh(app)
                    } else {
                        apply_action(app, action, live.as_mut().map(|live| &mut live.store))
                    };
                    if let Err(error) = result {
                        app.report_error(&format!("{error:#}"));
                    }
                    if let Some((key, url)) = app.pending_link.take() {
                        if live.is_none() {
                            app.notice = "External programs are disabled in --demo".into();
                        } else if let Some(action) = config.actions.get(&key) {
                            // Acknowledge the key immediately, before spawn/wait
                            // can block or the foreground tool takes the screen.
                            app.notice = external::opening_notice(action);
                            terminal.draw(|frame| ui::draw(frame, app, &mut view))?;
                            // A failed terminal handoff is fatal, while a child
                            // failure is reported after the UI is restored.
                            match launch_link(terminal, &mut view, &mut launcher, action, &url)? {
                                Ok(()) => app.notice = external::success_notice(action),
                                Err(error) => app.report_error(&format!("{error:#}")),
                            }
                        }
                    }
                    dirty = true;
                }
            }
            Event::Resize(_, _) => dirty = true,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod regressions;

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn finish_reload(live: &mut Live, app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while live.reload.is_some() && Instant::now() < deadline {
            live.tick(app).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(live.reload.is_none(), "cache reload did not finish");
    }

    #[test]
    fn all_worker_errors_remain_available_after_the_notice_disappears() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        let store = Store::open(&database).unwrap();
        let version = store.data_version().unwrap();
        let (sender, receiver) = mpsc::channel();
        sender
            .send(UpdateEvent::Finished(Ok(update::Report {
                updated: 1,
                failed: 2,
                errors: vec!["First source failed".into(), "Second source failed".into()],
            })))
            .unwrap();
        let mut live = Live {
            store,
            database,
            subscriptions: vec![],
            version,
            worker: Some(receiver),
            reload: None,
            last_poll: Instant::now(),
        };
        let mut app = App::new(vec![]);
        assert!(live.tick(&mut app).unwrap());
        assert!(app.notice.contains("e for details"));
        app.update(Action::Move(1));
        assert!(app.notice.is_empty());
        assert_eq!(app.error_messages().len(), 2);
        assert!(
            app.error_messages()
                .contains(&"Second source failed".to_owned())
        );
    }

    #[test]
    fn progress_events_are_drained_and_cleared_on_failure_or_disconnect() {
        for disconnect in [false, true] {
            let dir = tempdir().unwrap();
            let database = dir.path().join("cache");
            let store = Store::open(&database).unwrap();
            let version = store.data_version().unwrap();
            let (sender, receiver) = mpsc::channel();
            let mut live = Live {
                store,
                database,
                subscriptions: vec![],
                version,
                worker: Some(receiver),
                reload: None,
                last_poll: Instant::now(),
            };
            let mut app = App::new(demo::data());
            for current in [1, 2] {
                sender
                    .send(UpdateEvent::Fetching(update::Progress {
                        current,
                        total: 3,
                        source: format!("Source {current}"),
                    }))
                    .unwrap();
            }
            assert!(live.tick(&mut app).unwrap());
            assert_eq!(app.fetch_status.as_deref(), Some("Fetching 2/3 · Source 2"));
            app.update(Action::Move(1));
            live.refresh(&mut app).unwrap();
            assert_eq!(app.fetch_status.as_deref(), Some("Fetching 2/3 · Source 2"));
            assert!(app.notice.contains("already running"));
            if !disconnect {
                sender
                    .send(UpdateEvent::Finished(Err(anyhow::anyhow!("test failure"))))
                    .unwrap();
            }
            drop(sender);
            assert!(live.tick(&mut app).unwrap());
            assert!(live.worker.is_none());
            assert!(app.fetch_status.is_none());
            assert!(app.notice.contains("Update failed"));
        }
    }

    #[test]
    fn background_fetch_reports_each_active_feed_and_keeps_navigation_available() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let subscriptions = subscriptions::parse(&format!(
            "http://{address}/first \"First\"\nhttp://{address}/second \"Second\""
        ))
        .unwrap();
        let (accepted, requests) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let server = thread::spawn(move || {
            for (path, status, body) in [
                ("/first", "500 Internal Server Error", b"".as_slice()),
                (
                    "/second",
                    "200 OK",
                    include_bytes!("../fixtures/atom/world-dispatch.xml").as_slice(),
                ),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = [0; 8192];
                let count = stream.read(&mut request).unwrap();
                assert!(
                    String::from_utf8_lossy(&request[..count]).starts_with(&format!("GET {path} "))
                );
                accepted.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        let store = Store::open(&database).unwrap();
        let version = store.data_version().unwrap();
        let mut live = Live {
            store,
            database,
            subscriptions,
            version,
            worker: None,
            reload: None,
            last_poll: Instant::now(),
        };
        let mut app = App::new(demo::data());
        live.refresh(&mut app).unwrap();
        for (current, name) in [(1, "First"), (2, "Second")] {
            requests.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(live.tick(&mut app).unwrap());
            assert!(
                app.fetch_status
                    .as_ref()
                    .unwrap()
                    .starts_with(&format!("Fetching {current}/2 · {name}"))
            );
            app.update(Action::Move(1));
            assert_eq!(app.source_row, current);
            assert!(app.fetch_status.is_some());
            assert!(
                requests.try_recv().is_err(),
                "next feed must wait for this response"
            );
            release.send(()).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while live.worker.is_some() && Instant::now() < deadline {
            live.tick(&mut app).unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        server.join().unwrap();
        assert!(live.worker.is_none());
        assert!(app.fetch_status.is_none());
        assert!(app.notice.contains("Updated 1 feed(s); 1 failed"));
        finish_reload(&mut live, &mut app);
        assert!(app.feeds[0].error.is_some());
        assert!(!app.feeds[1].entries.is_empty());
    }

    #[test]
    fn external_updates_wait_for_reader_then_preserve_navigation() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        let subscriptions = subscriptions::parse("https://example.org/feed").unwrap();
        let mut store = Store::open(&database).unwrap();
        let mut feed = web::parse(
            include_bytes!("../fixtures/atom/world-dispatch.xml"),
            &subscriptions[0].url,
            &url::Url::parse(&subscriptions[0].url).unwrap(),
        )
        .unwrap();
        store.merge(&feed).unwrap();
        let version = store.data_version().unwrap();
        let mut app = App::new(store.load(&subscriptions).unwrap());
        app.update(Action::Open);
        app.update(Action::Open);
        let original = app.selected_article().unwrap().id.clone();
        let mut live = Live {
            store,
            database: database.clone(),
            subscriptions,
            version,
            worker: None,
            reload: None,
            last_poll: Instant::now() - Duration::from_secs(2),
        };
        let template = feed.entries[0].clone();
        feed.entries = (0..15)
            .map(|index| {
                let mut entry = template.clone();
                entry.id = format!("new-{index}");
                entry.published = Some("2099-01-01T00:00:00Z".into());
                entry
            })
            .collect();
        Store::open(&database).unwrap().merge(&feed).unwrap();
        assert!(!live.tick(&mut app).unwrap());
        assert_eq!(app.selected_article().unwrap().id, original);
        app.update(Action::Back);
        live.tick(&mut app).unwrap();
        assert!(live.reload.is_some());
        finish_reload(&mut live, &mut app);
        assert_eq!(app.screen, Screen::Entries);
        assert_ne!(app.selected_article().unwrap().id, original);
        assert_eq!(app.feeds[0].entries.len(), 15);
    }

    #[test]
    fn failed_read_write_does_not_claim_saved_state() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        let subscriptions = subscriptions::parse("https://example.org/feed").unwrap();
        let mut store = Store::open(&database).unwrap();
        let feed = web::parse(
            include_bytes!("../fixtures/atom/world-dispatch.xml"),
            &subscriptions[0].url,
            &url::Url::parse(&subscriptions[0].url).unwrap(),
        )
        .unwrap();
        store.merge(&feed).unwrap();
        let mut app = App::new(store.load(&subscriptions).unwrap());
        app.update(Action::Open);
        let lock = rusqlite::Connection::open(&database).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(apply_action(&mut app, Action::Open, Some(&mut store)).is_err());
        assert!(!app.selected_article().unwrap().read);
        lock.execute_batch("ROLLBACK").unwrap();
        apply_action(&mut app, Action::MarkRead, Some(&mut store)).unwrap();
        assert!(app.selected_article().unwrap().read);
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(apply_action(&mut app, Action::MarkRead, Some(&mut store)).is_err());
        assert!(app.selected_article().unwrap().read); // Failed unread write rolls back too.
        lock.execute_batch("ROLLBACK").unwrap();
        apply_action(&mut app, Action::MarkRead, Some(&mut store)).unwrap();
        assert!(!app.selected_article().unwrap().read);
        assert!(!store.load(&subscriptions).unwrap()[0].entries[0].read);
    }

    #[test]
    fn mark_read_advances_only_after_a_successful_save() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        let subscriptions = subscriptions::parse("https://example.org/feed").unwrap();
        let mut store = Store::open(&database).unwrap();
        let mut feed = web::parse(
            include_bytes!("../fixtures/atom/world-dispatch.xml"),
            &subscriptions[0].url,
            &url::Url::parse(&subscriptions[0].url).unwrap(),
        )
        .unwrap();
        feed.entries.truncate(1);
        let mut second = feed.entries[0].clone();
        second.id = "second-entry".into();
        feed.entries.push(second);
        store.merge(&feed).unwrap();
        let mut app = App::new(store.load(&subscriptions).unwrap());
        app.update(Action::Open);
        let id = app.selected_article().unwrap().id.clone();
        let lock = rusqlite::Connection::open(&database).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(apply_action(&mut app, Action::MarkRead, Some(&mut store)).is_err());
        assert_eq!(app.entry_row(), 0);
        assert!(!app.selected_article().unwrap().read);
        lock.execute_batch("ROLLBACK").unwrap();

        apply_action(&mut app, Action::MarkRead, Some(&mut store)).unwrap();
        assert_eq!(app.entry_row(), 1);
        assert!(!app.selected_article().unwrap().read);
        let saved = store.load(&subscriptions).unwrap();
        assert_eq!(saved[0].unread(), 1);
        assert!(
            saved[0]
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .unwrap()
                .read
        );
    }

    #[test]
    fn lazy_reader_hydrates_only_the_open_article_and_releases_closed_bodies() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cache");
        let sources = subscriptions::parse("https://example.org/feed").unwrap();
        let mut store = Store::open(&path).unwrap();
        let feed = web::parse(
            include_bytes!("../fixtures/atom/world-dispatch.xml"),
            &sources[0].url,
            &url::Url::parse(&sources[0].url).unwrap(),
        )
        .unwrap();
        store.merge(&feed).unwrap();
        let mut app = App::new(store.load(&sources).unwrap());
        assert!(app.feeds[0].entries.iter().all(|entry| !entry.body_loaded));
        apply_action(&mut app, Action::Open, Some(&mut store)).unwrap();
        apply_action(&mut app, Action::Open, Some(&mut store)).unwrap();
        assert!(app.selected_article().unwrap().body_loaded);
        assert!(!app.selected_article().unwrap().body.is_empty());
        let old = app.entry_row();
        apply_action(&mut app, Action::NextUnread(false), Some(&mut store)).unwrap();
        assert!(app.selected_article().unwrap().body_loaded);
        assert!(!app.feeds[0].entries[old].body_loaded);
        assert!(app.feeds[0].entries[old].body.is_empty());
        apply_action(&mut app, Action::Back, Some(&mut store)).unwrap();
        assert!(app.feeds[0].entries.iter().all(|entry| !entry.body_loaded));
        apply_action(&mut app, Action::Open, Some(&mut store)).unwrap();
        assert!(app.selected_article().unwrap().read);
        assert!(!app.selected_article().unwrap().body.is_empty());
    }

    #[test]
    fn eviction_during_lazy_open_restores_reader_selection_scroll_and_read_flags() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cache");
        let sources = subscriptions::parse("https://example.org/feed").unwrap();
        let mut store = Store::open(&path).unwrap();
        let feed = web::parse(
            include_bytes!("../fixtures/atom/world-dispatch.xml"),
            &sources[0].url,
            &url::Url::parse(&sources[0].url).unwrap(),
        )
        .unwrap();
        store.merge(&feed).unwrap();
        let mut app = App::new(store.load(&sources).unwrap());
        apply_action(&mut app, Action::Open, Some(&mut store)).unwrap();
        apply_action(&mut app, Action::Open, Some(&mut store)).unwrap();
        let original = app.selected_article().unwrap().id.clone();
        app.reader_scroll = 7;
        app.reader_max_scroll = 20;
        let evicted = app.feeds[0].entries[1].id.clone();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE entries SET payload=NULL, metadata=NULL WHERE feed=?1 AND id=?2",
                rusqlite::params![sources[0].url, evicted],
            )
            .unwrap();
        assert!(apply_action(&mut app, Action::NextUnread(false), Some(&mut store)).is_err());
        assert_eq!(app.selected_article().unwrap().id, original);
        assert!(app.selected_article().unwrap().body_loaded);
        assert_eq!(app.reader_scroll, 7);
        assert_eq!(app.reader_max_scroll, 20);
        assert!(!app.feeds[0].entries[1].read);
    }

    #[test]
    fn stale_background_snapshot_cannot_undo_a_read_action() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cache");
        let store = Store::open(&path).unwrap();
        let version = store.data_version().unwrap();
        let mut app = App::new(demo::data());
        let stale = app.feeds.clone();
        let read_revision = app.read_revision;
        app.update(Action::Open);
        app.update(Action::Open);
        app.update(Action::Back);
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(stale)).unwrap();
        let mut live = Live {
            store,
            database: path,
            subscriptions: vec![],
            version,
            worker: None,
            reload: Some(Reload {
                version: version + 1,
                read_revision,
                receiver,
            }),
            last_poll: Instant::now(),
        };
        live.tick(&mut app).unwrap();
        assert!(app.selected_article().unwrap().read);
        assert_eq!(live.version, version);
        assert!(live.reload.is_none());
    }

    #[test]
    fn read_actions_save_immediately_and_survive_restart() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache");
        let subscriptions = subscriptions::parse("https://example.org/feed").unwrap();
        let mut store = Store::open(&database).unwrap();
        let feed = web::parse(
            include_bytes!("../fixtures/atom/world-dispatch.xml"),
            &subscriptions[0].url,
            &url::Url::parse(&subscriptions[0].url).unwrap(),
        )
        .unwrap();
        store.merge(&feed).unwrap();
        let mut app = App::new(store.load(&subscriptions).unwrap());
        apply_action(&mut app, Action::Open, Some(&mut store)).unwrap();
        assert!(
            store.load(&subscriptions).unwrap()[0]
                .entries
                .iter()
                .all(|entry| !entry.read)
        );
        apply_action(&mut app, Action::Open, Some(&mut store)).unwrap();
        let id = app.selected_article().unwrap().id.clone();
        drop(store);
        let mut store = Store::open(&database).unwrap();
        assert!(
            store.load(&subscriptions).unwrap()[0]
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .unwrap()
                .read
        );
        apply_action(&mut app, Action::MarkRead, Some(&mut store)).unwrap();
        assert!(!app.selected_article().unwrap().read);
        drop(store);
        let mut store = Store::open(&database).unwrap();
        store.merge(&feed).unwrap(); // Refresh must not undo an explicit unread change.
        assert!(
            !store.load(&subscriptions).unwrap()[0]
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .unwrap()
                .read
        );
        apply_action(&mut app, Action::MarkRead, Some(&mut store)).unwrap();
        apply_action(&mut app, Action::NextUnread(false), Some(&mut store)).unwrap();
        assert_eq!(
            store.load(&subscriptions).unwrap()[0]
                .entries
                .iter()
                .filter(|entry| entry.read)
                .count(),
            2
        );
        apply_action(&mut app, Action::Back, Some(&mut store)).unwrap();
        apply_action(&mut app, Action::Back, Some(&mut store)).unwrap();
        apply_action(&mut app, Action::MarkRead, Some(&mut store)).unwrap();
        assert!(
            store.load(&subscriptions).unwrap()[0]
                .entries
                .iter()
                .all(|entry| entry.read)
        );
        apply_action(&mut app, Action::MarkRead, Some(&mut store)).unwrap();
        drop(store);
        let mut store = Store::open(&database).unwrap();
        store.merge(&feed).unwrap();
        assert!(
            store.load(&subscriptions).unwrap()[0]
                .entries
                .iter()
                .all(|entry| !entry.read)
        );
    }
}
