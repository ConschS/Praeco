use crate::model::{Article, Feed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Sources,
    Entries,
    Reader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quit,
    Help,
    Errors,
    Back,
    Open,
    Move(i32),
    First,
    Last,
    TopPrefix,
    Digit(u8),
    /// Explicit read/unread toggle (opening an entry still only marks it read).
    MarkRead,
    Refresh,
    Link(char),
    Find,
    Text(char),
    Erase,
    AcceptFind,
    CancelFind,
    NextUnread(bool),
}

pub struct Find {
    pub query: String,
    pub origin: usize,
    pub matched: bool,
    pub editing: bool,
    pub matches: Vec<crate::search::Match>,
    pub current: Option<usize>,
}

pub struct ReadChange {
    pub feed: String,
    pub id: String,
    pub before: bool,
    pub after: bool,
    source_row: usize,
    entry_row: usize,
}

pub struct App {
    pub feeds: Vec<Feed>,
    pub screen: Screen,
    pub source_row: usize,
    entry_rows: Vec<usize>,
    pub reader_scroll: usize,
    pub reader_max_scroll: usize,
    pub reader_revision: u64,
    pub read_revision: u64,
    read_changes: Vec<ReadChange>,
    pub show_help: bool,
    pub help_scroll: usize,
    pub help_max_scroll: usize,
    pub show_errors: bool,
    pub error_scroll: u16,
    pub error_max_scroll: u16,
    recent_errors: Vec<String>,
    pub find: Option<Find>,
    pub count: Option<u16>,
    pub pending_g: bool,
    pub notice: String,
    /// Background work is independent of transient navigation/input notices.
    pub fetch_status: Option<String>,
    /// One-shot external action; handled by the runtime, never by navigation.
    pub pending_link: Option<(char, String)>,
    pub quit: bool,
}

impl App {
    pub fn new(feeds: Vec<Feed>) -> Self {
        Self {
            entry_rows: vec![0; feeds.len()],
            feeds,
            screen: Screen::Sources,
            source_row: 0,
            reader_scroll: 0,
            reader_max_scroll: 0,
            reader_revision: 0,
            read_revision: 0,
            read_changes: Vec::new(),
            show_help: false,
            help_scroll: 0,
            help_max_scroll: 0,
            show_errors: false,
            error_scroll: 0,
            error_max_scroll: 0,
            recent_errors: Vec::new(),
            find: None,
            count: None,
            pending_g: false,
            notice: String::new(),
            fetch_status: None,
            pending_link: None,
            quit: false,
        }
    }

    /// Refresh list data by stable identity. The runtime defers this while reading
    /// or typing, so an evicted open article remains readable until going back.
    pub fn replace_feeds(&mut self, feeds: Vec<Feed>) {
        let source_id = self.selected_feed().map(|feed| feed.id.clone());
        let selections: std::collections::HashMap<_, _> = self
            .feeds
            .iter()
            .enumerate()
            .map(|(index, feed)| {
                let row = self.entry_rows[index];
                (
                    feed.id.clone(),
                    (feed.entries.get(row).map(|entry| entry.id.clone()), row),
                )
            })
            .collect();
        self.entry_rows = feeds
            .iter()
            .map(|feed| {
                let Some((id, row)) = selections.get(&feed.id) else {
                    return 0;
                };
                id.as_ref()
                    .and_then(|id| feed.entries.iter().position(|entry| &entry.id == id))
                    .unwrap_or(*row)
                    .min(feed.entries.len().saturating_sub(1))
            })
            .collect();
        self.source_row = source_id
            .and_then(|id| feeds.iter().position(|feed| feed.id == id))
            .unwrap_or(self.source_row)
            .min(feeds.len().saturating_sub(1));
        self.feeds = feeds;
        self.reader_revision = self.reader_revision.wrapping_add(1);
    }

    /// Keep diagnostics accessible after a temporary status message disappears.
    pub fn record_error(&mut self, message: &str) {
        let message = crate::web::clean_text(message);
        if !self.recent_errors.contains(&message) {
            self.recent_errors.push(message);
            if self.recent_errors.len() > 100 {
                self.recent_errors.remove(0);
            }
        }
    }

    pub fn report_error(&mut self, message: &str) {
        self.record_error(message);
        self.notice = "An error occurred; press e for details".into();
    }

    pub fn error_messages(&self) -> Vec<String> {
        let mut messages: Vec<_> = self
            .feeds
            .iter()
            .filter_map(|feed| {
                feed.error.as_ref().map(|error| {
                    crate::web::clean_text(&format!(
                        "{}: {error}",
                        crate::subscriptions::display_source(&feed.id)
                    ))
                })
            })
            .collect();
        for message in self.recent_errors.iter().rev() {
            if !messages.contains(message) {
                messages.push(message.clone());
            }
        }
        messages
    }

    pub fn selected_feed(&self) -> Option<&Feed> {
        self.feeds.get(self.source_row)
    }

    pub fn entry_row(&self) -> usize {
        self.entry_rows.get(self.source_row).copied().unwrap_or(0)
    }

    pub fn selected_article(&self) -> Option<&Article> {
        self.selected_feed()?.entries.get(self.entry_row())
    }

    #[cfg(test)]
    fn unread(&self) -> usize {
        self.feeds.iter().map(Feed::unread).sum()
    }

    pub fn restore_position(
        &mut self,
        screen: Screen,
        source: usize,
        row: usize,
        scroll: usize,
        limit: usize,
    ) {
        self.screen = screen;
        self.source_row = source;
        if let Some(selected) = self.entry_rows.get_mut(source) {
            *selected = row;
        }
        self.reader_scroll = scroll;
        self.reader_max_scroll = limit;
    }

    pub fn set_reader_limit(&mut self, limit: usize) {
        self.reader_max_scroll = limit;
        self.reader_scroll = self.reader_scroll.min(limit);
    }

    fn row(&self) -> usize {
        match self.screen {
            Screen::Sources => self.source_row,
            Screen::Entries => self.entry_row(),
            Screen::Reader => self.reader_scroll,
        }
    }

    fn len(&self) -> usize {
        match self.screen {
            Screen::Sources => self.feeds.len(),
            Screen::Entries => self.selected_feed().map_or(0, |feed| feed.entries.len()),
            Screen::Reader => self.reader_max_scroll.saturating_add(1),
        }
    }

    fn select(&mut self, row: usize) {
        let row = row.min(self.len().saturating_sub(1));
        match self.screen {
            Screen::Sources => self.source_row = row,
            Screen::Entries => {
                if let Some(selected) = self.entry_rows.get_mut(self.source_row) {
                    *selected = row;
                }
            }
            Screen::Reader => self.reader_scroll = row,
        }
    }

    fn set_read(&mut self, row: usize, read: bool) {
        let Some(feed) = self.feeds.get_mut(self.source_row) else {
            return;
        };
        let Some(entry) = feed.entries.get_mut(row) else {
            return;
        };
        if entry.read != read {
            self.read_changes.push(ReadChange {
                feed: feed.id.clone(),
                id: entry.id.clone(),
                before: entry.read,
                after: read,
                source_row: self.source_row,
                entry_row: row,
            });
            entry.read = read;
            self.read_revision = self.read_revision.wrapping_add(1);
        }
    }

    pub fn rollback_reads(&mut self, changes: &[ReadChange]) {
        for change in changes {
            if let Some(entry) = self
                .feeds
                .get_mut(change.source_row)
                .filter(|feed| feed.id == change.feed)
                .and_then(|feed| feed.entries.get_mut(change.entry_row))
                .filter(|entry| entry.id == change.id)
            {
                entry.read = change.before;
            }
        }
        self.read_revision = self.read_revision.wrapping_add(1);
    }

    fn mark_read(&mut self) {
        self.set_read(self.entry_row(), true);
    }

    fn move_to_unread(&mut self, backwards: bool) -> bool {
        let unread: Vec<bool> = match self.screen {
            Screen::Sources => self.feeds.iter().map(|feed| feed.unread() > 0).collect(),
            Screen::Entries | Screen::Reader => {
                self.selected_feed().map_or_else(Vec::new, |feed| {
                    feed.entries.iter().map(|entry| !entry.read).collect()
                })
            }
        };
        let len = unread.len();
        if len < 2 {
            return false;
        }
        let current = if self.screen == Screen::Sources {
            self.source_row
        } else {
            self.entry_row()
        };
        // Wrap once, skipping the currently selected item even if it is unread.
        let destination = (1..len)
            .map(|distance| {
                if backwards {
                    (current + len - distance) % len
                } else {
                    (current + distance) % len
                }
            })
            .find(|&row| unread[row]);
        let Some(row) = destination else { return false };
        if self.screen == Screen::Sources {
            self.source_row = row;
        } else {
            self.entry_rows[self.source_row] = row;
            if self.screen == Screen::Reader {
                // In the reader, this is an actual open, not merely list navigation.
                self.mark_read();
                self.reader_scroll = 0;
                self.reader_max_scroll = 0;
            }
        }
        true
    }

    fn titles(&self) -> Vec<&str> {
        match self.screen {
            Screen::Sources => self.feeds.iter().map(|feed| feed.title.as_str()).collect(),
            Screen::Entries => self.selected_feed().map_or_else(Vec::new, |feed| {
                feed.entries
                    .iter()
                    .map(|entry| entry.title.as_str())
                    .collect()
            }),
            Screen::Reader => Vec::new(),
        }
    }

    /// The reader supplies matches from its cached visual layout; lists use
    /// titles. Selection never opens an entry or changes read state.
    pub fn set_find_matches(&mut self, matches: Vec<crate::search::Match>) {
        let Some(find) = &mut self.find else { return };
        if find.matches == matches && find.current.is_some() {
            return;
        }
        let previous = find
            .current
            .and_then(|index| find.matches.get(index))
            .cloned();
        find.current = previous
            .and_then(|current| matches.iter().position(|item| *item == current))
            .or_else(|| matches.iter().position(|item| item.row >= find.origin))
            .or_else(|| (!matches.is_empty()).then_some(0));
        find.matched = find.query.is_empty() || !matches.is_empty();
        let row = find.current.map_or(find.origin, |index| matches[index].row);
        find.matches = matches;
        self.select(row);
    }

    fn edit_find(&mut self, action: Action) {
        let Some(mut find) = self.find.take() else {
            return;
        };
        let mut changed = false;
        match action {
            Action::Text(character) if find.editing => {
                find.query.push(character);
                changed = true;
            }
            Action::Erase if find.editing => {
                find.query.pop();
                changed = true;
            }
            Action::AcceptFind => {
                if find.query.is_empty() {
                    return;
                }
                find.editing = false;
            }
            Action::CancelFind | Action::Back => {
                if find.editing {
                    self.select(find.origin);
                }
                return;
            }
            Action::NextUnread(backwards) if !find.editing => {
                if !find.matches.is_empty() {
                    let len = find.matches.len();
                    let current = find.current.unwrap_or(0);
                    let next = if backwards {
                        (current + len - 1) % len
                    } else {
                        (current + 1) % len
                    };
                    find.current = Some(next);
                    self.select(find.matches[next].row);
                }
            }
            Action::Find if !find.editing => {
                find.editing = true;
                find.origin = self.row();
                find.query.clear();
                changed = true;
            }
            Action::Open if !find.editing => {
                self.update_inner(Action::Open);
                return;
            }
            Action::Move(delta) if !find.editing => {
                self.select(self.row().saturating_add_signed(delta as isize))
            }
            Action::First | Action::TopPrefix if !find.editing => self.select(0),
            Action::Last if !find.editing => self.select(self.len().saturating_sub(1)),
            _ => {}
        }
        if changed {
            find.matches.clear();
            find.current = None;
            find.matched = find.query.is_empty();
        }
        self.find = Some(find);
        if changed {
            if self.screen == Screen::Reader {
                // Updated by draw_reader once its wrapped layout is available.
                let origin = self.find.as_ref().unwrap().origin;
                self.select(origin);
            } else {
                let matches =
                    crate::search::matches(self.titles(), &self.find.as_ref().unwrap().query);
                self.set_find_matches(matches);
            }
        }
    }

    pub fn update(&mut self, action: Action) -> Vec<ReadChange> {
        self.pending_link = None;
        self.update_inner(action);
        std::mem::take(&mut self.read_changes)
    }

    fn update_inner(&mut self, action: Action) {
        if action == Action::Quit {
            self.quit = true;
            return;
        }
        if self.show_errors {
            match action {
                Action::Back | Action::Errors | Action::Open => self.show_errors = false,
                Action::Move(delta) => {
                    self.error_scroll = self
                        .error_scroll
                        .saturating_add_signed(delta.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
                        .min(self.error_max_scroll)
                }
                Action::First | Action::TopPrefix => self.error_scroll = 0,
                Action::Last => self.error_scroll = self.error_max_scroll,
                Action::Help => {
                    self.show_errors = false;
                    self.show_help = true;
                }
                _ => {}
            }
            return;
        }
        if self.show_help {
            match action {
                Action::Help | Action::Back | Action::Open => self.show_help = false,
                Action::Move(delta) => {
                    self.help_scroll = self
                        .help_scroll
                        .saturating_add_signed(delta as isize)
                        .min(self.help_max_scroll)
                }
                Action::First | Action::TopPrefix => self.help_scroll = 0,
                Action::Last => self.help_scroll = self.help_max_scroll,
                _ => {}
            }
            return;
        }
        if self.find.is_some() {
            self.edit_find(action);
            return;
        }
        if let Action::Digit(digit) = action {
            self.count =
                Some((self.count.unwrap_or(0).saturating_mul(10) + u16::from(digit)).min(999));
            self.pending_g = false;
            return;
        }
        if action == Action::TopPrefix && !self.pending_g {
            self.pending_g = true;
            return;
        }
        self.pending_g = false;
        let link_number = self.count;
        let count = self.count.take().unwrap_or(1).max(1);
        self.notice.clear();
        match action {
            Action::Quit | Action::Digit(_) => unreachable!(),
            Action::Help => {
                self.show_help = true;
                self.help_scroll = 0;
            }
            Action::Errors => {
                self.show_errors = true;
                self.error_scroll = 0;
            }
            Action::Back => {
                self.screen = match self.screen {
                    Screen::Sources => Screen::Sources,
                    Screen::Entries => Screen::Sources,
                    Screen::Reader => Screen::Entries,
                };
            }
            Action::Open => match self.screen {
                Screen::Sources if self.selected_feed().is_some() => {
                    self.screen = Screen::Entries;
                    if self.selected_feed().unwrap().error.is_some() {
                        self.notice = "Last update failed; cached entries remain available. e for details; R retries".into();
                    }
                }
                Screen::Entries if self.selected_article().is_some() => {
                    self.mark_read();
                    self.reader_scroll = 0;
                    self.reader_max_scroll = 0;
                    self.screen = Screen::Reader;
                }
                _ => {}
            },
            Action::Move(delta) => {
                self.select(
                    self.row()
                        .saturating_add_signed((delta * i32::from(count)) as isize),
                );
            }
            Action::First | Action::TopPrefix => self.select(0),
            Action::Last => self.select(self.len().saturating_sub(1)),
            Action::MarkRead => match self.screen {
                Screen::Sources => {
                    if let Some(feed) = self.feeds.get_mut(self.source_row) {
                        if feed.entries.is_empty() {
                            self.notice = "No cached entries to mark".into();
                        } else {
                            let read = feed.unread() > 0;
                            let len = feed.entries.len();
                            for row in 0..len {
                                self.set_read(row, read);
                            }
                            self.notice = if read {
                                "Feed marked read"
                            } else {
                                "Feed marked unread"
                            }
                            .into();
                            self.select(self.source_row.saturating_add(1));
                        }
                    }
                }
                Screen::Entries | Screen::Reader => {
                    let row = self.entry_row();
                    if let Some(read) = self.selected_article().map(|entry| !entry.read) {
                        self.set_read(row, read);
                        self.notice = if read { "Marked read" } else { "Marked unread" }.into();
                        if self.screen == Screen::Entries {
                            self.select(row.saturating_add(1));
                        }
                    }
                }
            },
            Action::Refresh => self.notice = "Refresh is unavailable in --demo mode".into(),
            Action::Link(key) => {
                if self.screen == Screen::Sources {
                    self.notice = "Open a source and select an entry first".into();
                } else if let Some(entry) = self.selected_article() {
                    let url = match link_number {
                        None => Some(&entry.url),
                        Some(number) if self.screen == Screen::Reader && number > 0 => {
                            entry.links.get(usize::from(number - 1)).or_else(|| {
                                (number == 1 && entry.links.is_empty()).then_some(&entry.url)
                            })
                        }
                        _ => None,
                    };
                    if let Some(url) = url.filter(|url| !url.is_empty()) {
                        self.pending_link = Some((key, url.clone()));
                    } else {
                        self.notice = "No such link; use a numbered article link or select an entry with a URL".into();
                    }
                } else {
                    self.notice = "No entry selected".into();
                }
            }
            Action::Find => {
                self.find = Some(Find {
                    query: String::new(),
                    origin: self.row(),
                    matched: true,
                    editing: true,
                    matches: Vec::new(),
                    current: None,
                });
            }
            Action::NextUnread(backwards) => {
                if !self.move_to_unread(backwards) {
                    self.notice = match self.screen {
                        Screen::Sources => "No other unread feeds",
                        Screen::Entries | Screen::Reader => "No other unread articles in this feed",
                    }
                    .into();
                }
            }
            Action::CancelFind => {}
            Action::Text(_) | Action::Erase | Action::AcceptFind => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    fn app() -> App {
        App::new(demo::data())
    }

    #[test]
    fn actions_report_only_actual_read_mutations_and_support_targeted_rollback() {
        let mut app = app();
        assert!(app.update(Action::Open).is_empty());
        assert!(app.update(Action::Move(0)).is_empty());
        let changes = app.update(Action::Open);
        assert_eq!(changes.len(), 1);
        assert!(!changes[0].before && changes[0].after);
        assert_eq!(changes[0].id, app.selected_article().unwrap().id);
        app.rollback_reads(&changes);
        assert!(!app.selected_article().unwrap().read);
        assert!(app.update(Action::Help).is_empty());
        assert!(app.update(Action::Back).is_empty());
        assert!(app.update(Action::Move(1)).is_empty());
        let changes = app.update(Action::MarkRead);
        assert_eq!(changes.len(), 1);
        assert!(!changes[0].before && changes[0].after);
        app.rollback_reads(&changes);
        assert!(!app.selected_article().unwrap().read);
    }

    fn query(app: &mut App, text: &str) {
        app.update(Action::Find);
        for character in text.chars() {
            app.update(Action::Text(character));
        }
    }

    #[test]
    fn error_view_is_scrollable_and_preserves_the_reading_location() {
        let mut app = app();
        app.update(Action::Open);
        app.update(Action::Open);
        let article = app.selected_article().unwrap().id.clone();
        let unread = app.unread();
        app.reader_scroll = 3;
        app.update(Action::Errors);
        assert!(app.show_errors);
        app.error_max_scroll = 30;
        app.update(Action::Move(10));
        assert_eq!(app.error_scroll, 10);
        app.update(Action::Last);
        assert_eq!(app.error_scroll, 30);
        app.update(Action::Move(10));
        assert_eq!(app.error_scroll, 30);
        app.update(Action::First);
        assert_eq!(app.error_scroll, 0);
        app.update(Action::MarkRead);
        app.update(Action::NextUnread(false));
        assert_eq!(app.selected_article().unwrap().id, article);
        assert_eq!(app.unread(), unread);
        app.update(Action::Back);
        assert!(!app.show_errors);
        assert_eq!(app.screen, Screen::Reader);
        assert_eq!(app.reader_scroll, 3);
        app.update(Action::Errors);
        app.update(Action::Quit);
        assert!(app.quit);
    }

    #[test]
    fn error_details_survive_navigation_and_are_sanitized_bounded_and_deduplicated() {
        let mut app = app();
        app.feeds[0].error = Some("Missing file".into());
        let persisted = app.error_messages()[0].clone();
        app.record_error(&persisted);
        assert_eq!(app.error_messages().len(), 1);
        app.report_error("Read failed\x1b\x07");
        app.update(Action::Move(1));
        assert!(app.notice.is_empty());
        assert!(app.error_messages().contains(&"Read failed".to_owned()));
        for index in 0..120 {
            app.record_error(&format!("Failure {index}"));
        }
        assert_eq!(app.recent_errors.len(), 100);
        assert_eq!(app.error_messages().len(), 101);
        assert!(app.error_messages().contains(&persisted));
    }

    #[test]
    fn reload_preserves_identity_and_clamps_evicted_selection() {
        let mut app = app();
        app.update(Action::Move(2));
        app.update(Action::Open);
        app.update(Action::Move(4));
        let selected_feed = app.selected_feed().unwrap().id.clone();
        let selected_entry = app.selected_article().unwrap().id.clone();
        let mut feeds = app.feeds.clone();
        feeds.rotate_left(1);
        let feed = feeds
            .iter_mut()
            .find(|feed| feed.id == selected_feed)
            .unwrap();
        feed.entries.rotate_right(2);
        app.replace_feeds(feeds);
        assert_eq!(app.selected_feed().unwrap().id, selected_feed);
        assert_eq!(app.selected_article().unwrap().id, selected_entry);
        let mut feeds = app.feeds.clone();
        feeds[app.source_row].entries.clear();
        app.replace_feeds(feeds);
        assert_eq!(app.entry_row(), 0);
        assert!(app.selected_article().is_none());
        app.replace_feeds(vec![]);
        assert_eq!(app.source_row, 0);
    }

    #[test]
    fn opens_hierarchically_and_only_opening_marks_read() {
        let mut app = app();
        let unread = app.unread();
        assert_eq!(app.screen, Screen::Sources);
        app.update(Action::Move(2));
        app.update(Action::Open);
        assert_eq!(app.screen, Screen::Entries);
        assert_eq!(app.unread(), unread);
        assert!(!app.selected_article().unwrap().read);
        app.update(Action::Open);
        assert_eq!(app.screen, Screen::Reader);
        assert!(app.selected_article().unwrap().read);
        assert_eq!(app.unread(), unread - 1);
        app.update(Action::Back);
        assert_eq!(app.screen, Screen::Entries);
        app.update(Action::Back);
        assert_eq!(app.screen, Screen::Sources);
        assert_eq!(app.source_row, 2);
        app.update(Action::Back);
        assert!(!app.quit);
    }

    #[test]
    fn read_toggle_advances_in_lists_but_preserves_reader_position() {
        let mut app = app();
        let unread = app.unread();
        app.update(Action::Open);
        app.update(Action::MarkRead);
        assert_eq!(app.unread(), unread - 1);
        assert_eq!(app.notice, "Marked read");
        assert_eq!(app.entry_row(), 1);
        assert!(app.feeds[0].entries[0].read);
        app.update(Action::Move(-1));
        app.update(Action::MarkRead);
        assert_eq!(app.unread(), unread);
        assert_eq!(app.notice, "Marked unread");
        assert_eq!(app.entry_row(), 1);
        assert!(!app.feeds[0].entries[0].read);
        app.update(Action::Move(-1));
        app.update(Action::Open);
        assert!(app.selected_article().unwrap().read);
        app.set_reader_limit(20);
        app.update(Action::Move(7));
        app.update(Action::MarkRead);
        assert!(!app.selected_article().unwrap().read);
        assert_eq!(app.reader_scroll, 7);
        assert_eq!(app.screen, Screen::Reader);
        app.update(Action::MarkRead);
        assert!(app.selected_article().unwrap().read);
        assert_eq!(app.reader_scroll, 7);
        assert_eq!(app.entry_row(), 0);
    }

    #[test]
    fn source_mark_read_affects_only_that_feed_and_advances_one_row() {
        let mut app = app();
        app.update(Action::Move(2));
        app.update(Action::Open);
        app.update(Action::Move(3));
        app.update(Action::Back);
        let selected = app.source_row;
        let before = app
            .feeds
            .iter()
            .map(|feed| {
                feed.entries
                    .iter()
                    .map(|entry| entry.read)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let expected_unread = app.unread() - app.selected_feed().unwrap().unread();

        app.update(Action::MarkRead);

        assert_eq!(app.screen, Screen::Sources);
        assert_eq!(app.source_row, selected + 1);
        app.update(Action::Move(-1));
        assert_eq!(app.entry_row(), 3);
        assert_eq!(app.selected_feed().unwrap().unread(), 0);
        assert!(
            app.selected_feed()
                .unwrap()
                .entries
                .iter()
                .all(|entry| entry.read)
        );
        assert_eq!(app.unread(), expected_unread);
        for (index, feed) in app.feeds.iter().enumerate() {
            if index != selected {
                assert_eq!(
                    feed.entries
                        .iter()
                        .map(|entry| entry.read)
                        .collect::<Vec<_>>(),
                    before[index]
                );
            }
        }
        app.update(Action::MarkRead);
        assert_eq!(app.notice, "Feed marked unread");
        assert_eq!(app.source_row, selected + 1);
        app.update(Action::Move(-1));
        assert_eq!(
            app.selected_feed().unwrap().unread(),
            app.selected_feed().unwrap().entries.len()
        );
        assert_eq!(app.entry_row(), 3);
        for (index, feed) in app.feeds.iter().enumerate() {
            if index != selected {
                assert_eq!(
                    feed.entries
                        .iter()
                        .map(|entry| entry.read)
                        .collect::<Vec<_>>(),
                    before[index]
                );
            }
        }
        app.update(Action::Open);
        assert_eq!(app.entry_row(), 3);
    }

    #[test]
    fn read_toggle_stops_at_the_last_row() {
        let mut app = app();
        // Keep a nonempty feed last so both list boundaries can be exercised.
        app.feeds.truncate(1);
        app.update(Action::MarkRead);
        assert_eq!(app.source_row, 0);
        assert_eq!(app.selected_feed().unwrap().unread(), 0);
        app.update(Action::Open);
        app.update(Action::Last);
        let last = app.entry_row();
        let read = app.selected_article().unwrap().read;
        app.update(Action::MarkRead);
        assert_eq!(app.entry_row(), last);
        assert_eq!(app.selected_article().unwrap().read, !read);
        app.update(Action::MarkRead);
        assert_eq!(app.entry_row(), last);
        assert_eq!(app.selected_article().unwrap().read, read);
    }

    #[test]
    fn source_mark_read_handles_empty_feeds_and_an_empty_library() {
        let mut empty = App::new(vec![]);
        empty.update(Action::MarkRead);
        assert_eq!(empty.screen, Screen::Sources);
        assert_eq!(empty.unread(), 0);
        let mut app = app();
        let row = app
            .feeds
            .iter()
            .position(|feed| feed.entries.is_empty())
            .unwrap();
        app.update(Action::Move(row as i32));
        let unread = app.unread();
        app.update(Action::MarkRead);
        assert_eq!(app.source_row, row);
        assert_eq!(app.unread(), unread);
    }

    #[test]
    fn preserves_each_sources_entry_selection() {
        let mut app = app();
        app.update(Action::Open);
        app.update(Action::Move(3));
        app.update(Action::Back);
        app.update(Action::Move(1));
        app.update(Action::Open);
        assert_eq!(app.entry_row(), 0);
        app.update(Action::Back);
        app.update(Action::Move(-1));
        app.update(Action::Open);
        assert_eq!(app.entry_row(), 3);
    }

    #[test]
    fn count_motion_and_gg_work_on_source_rows_not_headings() {
        let mut app = app();
        app.update(Action::Digit(3));
        app.update(Action::Move(1));
        assert_eq!(app.source_row, 3);
        app.update(Action::TopPrefix);
        assert_eq!(app.source_row, 3);
        app.update(Action::TopPrefix);
        assert_eq!(app.source_row, 0);
        app.update(Action::Last);
        app.update(Action::Move(100));
        assert_eq!(app.source_row, app.feeds.len() - 1);
    }

    #[test]
    fn find_is_local_case_insensitive_and_cancellable() {
        let mut app = app();
        query(&mut app, "SYSTEMS");
        assert_eq!(app.source_row, 2);
        app.update(Action::CancelFind);
        assert_eq!(app.source_row, 0);
        query(&mut app, "Relative numbers");
        assert!(!app.find.as_ref().unwrap().matched); // Article title, not a source.
        assert_eq!(app.source_row, 0);
    }

    #[test]
    fn accepts_find_selection_without_searching_other_sources_or_marking_read() {
        let mut app = app();
        query(&mut app, "World");
        app.update(Action::AcceptFind);
        assert!(!app.find.as_ref().unwrap().editing);
        assert_eq!(app.source_row, 0);
        app.update(Action::Open);
        query(&mut app, "Relative numbers");
        assert!(!app.find.as_ref().unwrap().matched);
        app.update(Action::CancelFind);
        let unread = app.unread();
        query(&mut app, "warning");
        app.update(Action::AcceptFind);
        assert!(!app.find.as_ref().unwrap().editing);
        assert!(app.selected_article().unwrap().title.contains("warning"));
        assert_eq!(app.unread(), unread);
    }

    #[test]
    fn confirmed_search_cycles_occurrences_and_escape_keeps_the_selection() {
        let mut app = app();
        app.feeds[0].title = "Cat cat".into();
        app.feeds[1].title = "Unrelated".into();
        app.feeds[2].title = "CAT".into();
        for feed in &mut app.feeds[3..] {
            feed.title = "Other".into();
        }
        let unread = app.unread();
        query(&mut app, "cat");
        assert_eq!(app.find.as_ref().unwrap().matches.len(), 3);
        assert_eq!(app.find.as_ref().unwrap().current, Some(0));
        app.update(Action::AcceptFind);
        assert!(!app.find.as_ref().unwrap().editing);
        app.update(Action::NextUnread(false));
        assert_eq!(app.source_row, 0); // Second occurrence in the same title.
        assert_eq!(app.find.as_ref().unwrap().current, Some(1));
        app.update(Action::NextUnread(false));
        assert_eq!(app.source_row, 2); // Skip the non-matching title.
        app.update(Action::NextUnread(false));
        assert_eq!(app.source_row, 0); // Wrap forward.
        app.update(Action::NextUnread(true));
        assert_eq!(app.source_row, 2); // Wrap backward.
        assert_eq!(app.unread(), unread);
        assert_eq!(app.screen, Screen::Sources);
        app.update(Action::Back);
        assert!(app.find.is_none());
        assert_eq!(app.source_row, 2);
        // n is unread navigation again after leaving search mode.
        let mut expected = App::new(app.feeds.clone());
        expected.source_row = 2;
        expected.update(Action::NextUnread(false));
        app.update(Action::NextUnread(false));
        assert_eq!(app.source_row, expected.source_row);
    }

    #[test]
    fn empty_and_missing_searches_can_be_edited_and_exited() {
        let mut app = App::new(Vec::new());
        query(&mut app, "nothing");
        assert!(!app.find.as_ref().unwrap().matched);
        app.update(Action::AcceptFind);
        for backwards in [false, true] {
            app.update(Action::NextUnread(backwards));
        }
        assert!(app.find.as_ref().unwrap().matches.is_empty());
        app.update(Action::Find);
        assert!(app.find.as_ref().unwrap().editing);
        assert!(app.find.as_ref().unwrap().query.is_empty());
        app.update(Action::Erase);
        app.update(Action::AcceptFind);
        assert!(app.find.is_none());
        assert!(!app.quit);
    }

    #[test]
    fn link_actions_select_original_or_numbered_links_without_changing_read_state() {
        let mut app = app();
        app.update(Action::Link('V'));
        assert!(app.pending_link.is_none());
        app.update(Action::Open);
        let original = app.selected_article().unwrap().url.clone();
        let revision = app.read_revision;
        assert!(app.update(Action::Link('V')).is_empty());
        assert_eq!(app.pending_link, Some(('V', original.clone())));
        assert_eq!(app.read_revision, revision);
        // Query text and confirmed search navigation cannot dispatch programs.
        query(&mut app, "warning");
        app.update(Action::Link('V'));
        assert!(app.pending_link.is_none());
        app.update(Action::AcceptFind);
        app.update(Action::Link('V'));
        assert!(app.pending_link.is_none());
        app.update(Action::Back);
        app.update(Action::Open);
        let revision = app.read_revision;
        let row = app.entry_row();
        app.feeds[0].entries[row].links = vec![original, "https://example.test/video".into()];
        app.reader_scroll = 3;
        app.update(Action::Digit(2));
        assert!(app.update(Action::Link('v')).is_empty());
        assert_eq!(
            app.pending_link,
            Some(('v', "https://example.test/video".into()))
        );
        assert_eq!(app.reader_scroll, 3);
        assert_eq!(app.read_revision, revision);
        assert!(app.count.is_none());
        app.update(Action::Digit(9));
        app.update(Action::Link('v'));
        assert!(app.pending_link.is_none());
        assert!(app.notice.contains("No such link"));
        app.update(Action::Help);
        app.update(Action::Link('v'));
        assert!(app.pending_link.is_none());
    }

    fn clear_unread(app: &mut App) {
        for feed in &mut app.feeds {
            for entry in &mut feed.entries {
                entry.read = true;
            }
        }
    }

    #[test]
    fn unread_feed_navigation_skips_read_feeds_and_wraps_without_opening() {
        let mut app = app();
        clear_unread(&mut app);
        for row in [0, 2, 4] {
            app.feeds[row].entries[0].read = false;
        }
        for expected in [2, 4, 0] {
            app.update(Action::NextUnread(false));
            assert_eq!(app.source_row, expected);
            assert_eq!(app.screen, Screen::Sources);
            assert_eq!(app.unread(), 3);
        }
        app.update(Action::NextUnread(true));
        assert_eq!(app.source_row, 4);
    }

    #[test]
    fn unread_article_navigation_stays_within_the_feed_and_does_not_mark_read() {
        let mut app = app();
        clear_unread(&mut app);
        for row in [1, 3, 6] {
            app.feeds[0].entries[row].read = false;
        }
        app.update(Action::Open);
        for (backwards, expected) in [(false, 1), (false, 3), (true, 1), (true, 6), (false, 1)] {
            app.update(Action::NextUnread(backwards));
            assert_eq!(app.entry_row(), expected);
            assert_eq!(app.source_row, 0);
            assert_eq!(app.screen, Screen::Entries);
            assert_eq!(app.unread(), 3);
        }
        app.update(Action::MarkRead);
        app.update(Action::NextUnread(false));
        assert_eq!(app.entry_row(), 3);
    }

    #[test]
    fn unread_navigation_in_reader_opens_marks_read_and_resets_scroll() {
        let mut app = app();
        clear_unread(&mut app);
        for row in [1, 3] {
            app.feeds[0].entries[row].read = false;
        }
        app.update(Action::Open);
        app.update(Action::Open);
        app.set_reader_limit(20);
        app.update(Action::Move(12));
        app.update(Action::NextUnread(false));
        assert_eq!(app.screen, Screen::Reader);
        assert_eq!(app.entry_row(), 1);
        assert!(app.selected_article().unwrap().read);
        assert_eq!(app.reader_scroll, 0);
        assert_eq!(app.reader_max_scroll, 0);
        assert_eq!(app.unread(), 1);
        app.update(Action::NextUnread(false));
        assert_eq!(app.entry_row(), 3);
        assert_eq!(app.unread(), 0);
        app.update(Action::NextUnread(false));
        assert_eq!(app.entry_row(), 3);
        assert!(app.notice.contains("No other unread"));
    }

    #[test]
    fn unread_navigation_with_no_other_target_or_no_data_preserves_selection() {
        let mut app = app();
        clear_unread(&mut app);
        app.feeds[0].entries[0].read = false;
        app.update(Action::NextUnread(false));
        assert_eq!(app.source_row, 0);
        assert_eq!(app.unread(), 1);
        assert!(app.notice.contains("No other unread feeds"));
        app.update(Action::Open);
        app.update(Action::NextUnread(false));
        assert_eq!(app.entry_row(), 0);
        assert_eq!(app.unread(), 1);
        let empty_feed = app
            .feeds
            .iter()
            .position(|feed| feed.entries.is_empty())
            .unwrap();
        app.update(Action::Back);
        app.update(Action::Move(empty_feed as i32));
        app.update(Action::Open);
        app.update(Action::NextUnread(false));
        assert_eq!(app.source_row, empty_feed);
        assert!(app.selected_article().is_none());
        let mut empty = App::new(vec![]);
        empty.update(Action::NextUnread(false));
        empty.update(Action::NextUnread(true));
        assert_eq!(empty.source_row, 0);
    }

    #[test]
    fn empty_library_and_empty_source_are_safe() {
        for mut app in [App::new(vec![]), app()] {
            app.update(Action::Last);
            app.update(Action::Open);
            for action in [
                Action::Open,
                Action::MarkRead,
                Action::Move(20),
                Action::First,
                Action::Last,
            ] {
                app.update(action);
            }
            assert!(app.selected_article().is_none());
            app.update(Action::Back);
            app.update(Action::Quit);
            assert!(app.quit);
        }
    }

    #[test]
    fn scroll_is_clamped_and_open_resets_it() {
        let mut app = app();
        app.update(Action::Open);
        app.update(Action::Open);
        app.set_reader_limit(12);
        app.update(Action::Last);
        assert_eq!(app.reader_scroll, 12);
        app.set_reader_limit(5);
        assert_eq!(app.reader_scroll, 5);
        app.update(Action::Back);
        app.update(Action::Open);
        assert_eq!(app.reader_scroll, 0);
    }

    #[test]
    fn quits_from_every_screen_and_help() {
        for opens in 0..3 {
            let mut app = app();
            for _ in 0..opens {
                app.update(Action::Open);
            }
            app.update(Action::Quit);
            assert!(app.quit);
        }
        let mut app = app();
        let unread = app.unread();
        app.update(Action::Help);
        app.update(Action::MarkRead);
        assert_eq!(app.unread(), unread);
        app.update(Action::Quit);
        assert!(app.quit);
    }
}
