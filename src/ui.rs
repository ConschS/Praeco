use std::collections::HashMap;

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Cell, Clear, Paragraph, Row, Table, TableState, Wrap},
};

use crate::{
    app::{App, Screen},
    images::Gallery,
    logo, text_layout,
};

// Parchment, warm stone, terracotta, and ochre; preserve transparent reading surfaces.
const INK: Color = Color::Rgb(222, 208, 183);
const MUTED: Color = Color::Rgb(151, 131, 108);
const ACCENT: Color = Color::Rgb(198, 108, 57);
const HEADING: Color = Color::Rgb(242, 218, 171);
const ERROR: Color = Color::Rgb(194, 88, 64);
const SEARCH_BG: Color = Color::Rgb(95, 52, 29);

#[derive(Default)]
pub struct ViewState {
    sources: TableState,
    entries: HashMap<String, TableState>,
    reader: Option<ReaderLayout>,
    pub images: Gallery,
    pub inline_images: bool,
    pub link_help: Vec<String>,
}

struct ReaderLayout {
    feed: String,
    id: String,
    revision: u64,
    width: u16,
    inline: bool,
    masthead_height: u16,
    lines: Vec<Line<'static>>,
    images: Vec<InlineImage>,
    search: Option<(String, Vec<crate::search::Match>)>,
}

struct InlineImage {
    row: usize,
    height: u16,
    image: usize,
}

fn centered(area: Rect, max_width: u16) -> Rect {
    let width = area.width.saturating_sub(4).min(max_width);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y,
        width,
        area.height,
    )
}

fn muted() -> Style {
    Style::default().fg(MUTED)
}
fn accent() -> Style {
    Style::default().fg(ACCENT)
}
fn heading_style() -> Style {
    Style::default().fg(HEADING).bold()
}

fn masthead_height(area: Rect) -> u16 {
    if area.width >= logo::WIDTH + 4 && area.height >= 24 {
        logo::HEIGHT
    } else {
        1
    }
}

pub fn draw(frame: &mut Frame, app: &mut App, view: &mut ViewState) {
    view.images.begin_frame();
    let area = frame.area();
    if area.width < 20 || area.height < 6 {
        frame.render_widget(
            Paragraph::new("PRAECO\n\nResize to 20 × 6.\nq / Ctrl-C quits")
                .style(muted())
                .wrap(Wrap { trim: false }),
            area,
        );
        return;
    }
    // Reserve a dedicated bottom row on every screen, including help/errors.
    // Find prompts and action notices get their own row and cannot hide progress.
    let [area, fetching] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(u16::from(app.fetch_status.is_some())),
    ])
    .areas(area);
    if let Some(status) = &app.fetch_status {
        frame.render_widget(Paragraph::new(status.as_str()).style(accent()), fetching);
    }
    if app.show_errors {
        draw_errors(frame, area, app);
        return;
    }
    let status_height = u16::from(
        app.find.is_some() || !app.notice.is_empty() || app.count.is_some() || app.pending_g,
    );
    let (masthead, workspace, status) = if app.screen == Screen::Reader {
        let [masthead, workspace, _, status, _] = Layout::vertical([
            Constraint::Length(0),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(status_height),
            Constraint::Length(1),
        ])
        .areas(centered(area, area.width));
        (masthead, workspace, status)
    } else {
        // No permanent status/hint bar: reserve a row only while entering a command or showing a notice.
        let bounds = Rect::new(area.x + 1, area.y, area.width - 2, area.height);
        let [masthead, workspace, status] = Layout::vertical([
            Constraint::Length(masthead_height(area)),
            Constraint::Min(1),
            Constraint::Length(status_height),
        ])
        .areas(bounds);
        (masthead, workspace, status)
    };
    if app.screen != Screen::Reader {
        logo::draw(frame, masthead, heading_style());
    }
    match app.screen {
        Screen::Sources => draw_sources(frame, workspace, app, view),
        Screen::Entries => draw_entries(frame, workspace, app, view),
        Screen::Reader => draw_reader(frame, workspace, masthead_height(area), app, view),
    }
    if status_height > 0 {
        draw_status(frame, status, app);
    }
    if app.show_help {
        draw_help(frame, area, app, &view.link_help);
    }
}

/// Absolute on selection, relative everywhere else; visual headings never enter this calculation.
pub fn number(row: usize, selected: usize) -> String {
    if row == selected {
        (row + 1).to_string()
    } else {
        row.abs_diff(selected).to_string()
    }
}

fn number_cell(row: usize, selected: usize) -> Cell<'static> {
    Cell::from(
        Line::styled(
            number(row, selected),
            if row == selected {
                accent().bold()
            } else {
                muted()
            },
        )
        .right_aligned(),
    )
}

fn display_date(published: Option<&str>) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(published?)
        .ok()
        .map(|date| date.format("%b %d").to_string())
}

fn table(rows: Vec<Row<'static>>, metadata_width: u16, searching: bool) -> Table<'static> {
    Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(metadata_width),
            Constraint::Min(8),
        ],
    )
    .column_spacing(1)
    // Table applies selection styling after rendering cell spans. During search
    // it must not overwrite the foreground of highlighted text.
    .row_highlight_style(if searching {
        Style::default().bold()
    } else {
        accent().bold()
    })
}

/// Highlight only matched UTF-8 ranges, retaining all original span styles and
/// alignment. The active occurrence is distinct from other search hits.
fn highlight_search(mut line: Line<'static>, app: &App, row: usize) -> Line<'static> {
    let Some(find) = &app.find else { return line };
    let active = find.current.and_then(|index| find.matches.get(index));
    let start = find.matches.partition_point(|item| item.row < row);
    let end = find.matches.partition_point(|item| item.row <= row);
    let matches = &find.matches[start..end];
    if matches.is_empty() {
        return line;
    }
    let mut spans = Vec::new();
    let mut offset = 0;
    for span in line.spans {
        let end = offset + span.content.len();
        let mut cursor = offset;
        for hit in matches {
            let start = hit.range.start.max(offset);
            let stop = hit.range.end.min(end);
            if start >= stop {
                continue;
            }
            if cursor < start {
                spans.push(Span::styled(
                    span.content[cursor - offset..start - offset].to_owned(),
                    span.style,
                ));
            }
            let style = if active == Some(hit) {
                Style::default().fg(HEADING).bg(ACCENT).bold().underlined()
            } else {
                Style::default().fg(HEADING).bg(SEARCH_BG).bold()
            };
            spans.push(Span::styled(
                span.content[start - offset..stop - offset].to_owned(),
                span.style.patch(style),
            ));
            cursor = stop;
        }
        if cursor < end {
            spans.push(Span::styled(
                span.content[cursor - offset..].to_owned(),
                span.style,
            ));
        }
        offset = end;
    }
    line.spans = spans;
    line
}

fn draw_sources(frame: &mut Frame, area: Rect, app: &App, view: &mut ViewState) {
    let body = area;
    if app.feeds.is_empty() {
        frame.render_widget(
            Paragraph::new(
                "No sources yet.\nYour subscription file will define their order and sections.",
            )
            .style(muted())
            .wrap(Wrap { trim: false }),
            body,
        );
        return;
    }
    let mut rows = Vec::new();
    let mut previous: Option<&str> = None;
    let mut selected_visual_row = 0;
    for (index, feed) in app.feeds.iter().enumerate() {
        if feed.section.as_deref() != previous
            && let Some(section) = &feed.section
        {
            rows.push(Row::new(vec![
                Cell::new(
                    Line::from(Span::styled(section.clone(), heading_style().underlined()))
                        .right_aligned(),
                )
                .column_span(5),
            ]));
        }
        let selected = index == app.source_row;
        if selected {
            selected_visual_row = rows.len();
        }
        let unread = feed.unread();

        rows.push(Row::new(vec![
            number_cell(index, app.source_row),
            Cell::from(if selected { "›" } else { " " }).style(accent()),
            Cell::from(if feed.error.is_some() {
                "!"
            } else if unread > 0 {
                "●"
            } else {
                " "
            })
            .style(if feed.error.is_some() {
                Style::default().fg(ERROR)
            } else {
                accent()
            }),
            Cell::from(
                Line::styled(format!("({}/{})", unread, feed.entries.len()), muted())
                    .right_aligned(),
            ),
            Cell::from(highlight_search(
                Line::styled(
                    feed.title.clone(),
                    if selected {
                        Style::default().fg(INK).bold()
                    } else if unread > 0 {
                        Style::default().fg(INK)
                    } else {
                        muted()
                    },
                ),
                app,
                index,
            )),
        ]));
        previous = feed.section.as_deref();
    }
    view.sources.select(Some(selected_visual_row));
    frame.render_stateful_widget(table(rows, 9, app.find.is_some()), body, &mut view.sources);
}

fn draw_entries(frame: &mut Frame, area: Rect, app: &App, view: &mut ViewState) {
    let Some(feed) = app.selected_feed() else {
        return;
    };
    let body = area;
    if feed.entries.is_empty() {
        frame.render_widget(
            Paragraph::new(if let Some(error) = &feed.error {
                format!("Last update failed: {error}\n\nNo cached entries. R retries all feeds; h returns to sources.")
            } else {
                "No cached entries.\n\nR refreshes all feeds; h returns to your sources.".into()
            }).style(muted()).wrap(Wrap { trim: false }),
            body,
        );
        return;
    }
    let rows = feed
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let selected = index == app.entry_row();
            let date = display_date(entry.published.as_deref()).unwrap_or_else(|| "—".into());
            Row::new(vec![
                number_cell(index, app.entry_row()),
                Cell::from(if selected { "›" } else { " " }).style(accent()),
                Cell::from(if entry.read { " " } else { "●" }).style(accent()),
                Cell::from(Line::styled(date, muted()).right_aligned()),
                Cell::from(highlight_search(
                    Line::styled(
                        entry.title.clone(),
                        if selected {
                            Style::default().fg(INK).bold()
                        } else if entry.read {
                            muted()
                        } else {
                            Style::default().fg(INK)
                        },
                    ),
                    app,
                    index,
                )),
            ])
        })
        .collect();
    let state = view.entries.entry(feed.id.clone()).or_default();
    state.select(Some(app.entry_row()));
    frame.render_stateful_widget(table(rows, 6, app.find.is_some()), body, state);
}

fn reader_header(
    entry: &crate::model::Article,
    width: u16,
    masthead_height: u16,
) -> Vec<Line<'static>> {
    let mut lines = logo::lines(Rect::new(0, 0, width, masthead_height), heading_style());
    if masthead_height == 1 {
        lines.extend((0..3).map(|_| Line::raw("")));
    }
    lines.extend(
        text_layout::plain(&entry.title, width, heading_style().underlined())
            .into_iter()
            .take(3)
            .map(|line| {
                Line::styled(
                    line.to_string().trim_end().to_owned(),
                    heading_style().underlined(),
                )
                .centered()
            }),
    );
    let published = entry
        .published
        .as_deref()
        .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
        .map(|date| date.format("%b %d, %Y").to_string())
        .unwrap_or_else(|| "Undated".into());
    lines.push(Line::styled(published, muted()).centered());
    lines.push(Line::raw(""));
    lines
}

fn draw_reader(
    frame: &mut Frame,
    area: Rect,
    masthead_height: u16,
    app: &mut App,
    view: &mut ViewState,
) {
    let Some(entry) = app.selected_article() else {
        return;
    };
    let body = area;
    let feed = &app.selected_feed().unwrap().id;
    let inline = view.inline_images && view.images.is_enabled();
    if view.reader.as_ref().is_none_or(|cache| {
        cache.feed != *feed
            || cache.id != entry.id
            || cache.revision != app.reader_revision
            || cache.width != body.width
            || cache.inline != inline
            || cache.masthead_height != masthead_height
    }) {
        let mut lines = reader_header(entry, body.width, masthead_height);
        let (body_lines, mut images) = reader_body(entry, body.width, inline);
        for image in &mut images {
            image.row += lines.len();
        }
        lines.extend(body_lines);
        let links = if entry.links.is_empty() {
            std::slice::from_ref(&entry.url)
        } else {
            entry.links.as_slice()
        };
        // Inline photos replace their resource links, but keep the original URL
        // and other links with their existing reference numbers.
        let visible_link = |url: &String| {
            !url.is_empty()
                && (!inline
                    || *url == entry.url
                    || !entry.images.iter().any(|image| image.url == *url))
        };
        if links.iter().any(visible_link) {
            lines.push(Line::raw(""));
            lines.push(Line::styled("Links:", heading_style()));
            for (index, url) in links
                .iter()
                .enumerate()
                .filter(|(_, url)| visible_link(url))
            {
                text_layout::wrap_line(
                    &format!("[{}]: {}", index + 1, url),
                    body.width,
                    muted(),
                    &mut lines,
                );
            }
        }
        view.reader = Some(ReaderLayout {
            feed: feed.clone(),
            id: entry.id.clone(),
            revision: app.reader_revision,
            width: body.width,
            inline,
            masthead_height,
            lines,
            images,
            search: None,
        });
    }
    let cache = view.reader.as_mut().unwrap();
    app.set_reader_limit(cache.lines.len().saturating_sub(body.height as usize));
    if let Some(find) = &app.find {
        let changed = cache
            .search
            .as_ref()
            .is_none_or(|(query, _)| *query != find.query);
        if changed {
            let text = cache.lines.iter().map(Line::to_string).collect::<Vec<_>>();
            cache.search = Some((
                find.query.clone(),
                crate::search::matches(text.iter().map(String::as_str), &find.query),
            ));
        }
        if changed || find.matches.is_empty() {
            app.set_find_matches(cache.search.as_ref().unwrap().1.clone());
        }
    }
    let visible = cache
        .lines
        .iter()
        .enumerate()
        .skip(app.reader_scroll)
        .take(body.height as usize)
        .map(|(row, line)| highlight_search(line.clone(), app, row))
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(visible), body);
    if !app.show_help {
        let entry = app.selected_article().unwrap();
        for image in &cache.images {
            let start = image.row.max(app.reader_scroll);
            let end = (image.row + usize::from(image.height))
                .min(app.reader_scroll + usize::from(body.height));
            if start < end {
                let visible = Rect::new(
                    body.x,
                    body.y + (start - app.reader_scroll) as u16,
                    body.width,
                    (end - start) as u16,
                );
                view.images.render_inline(
                    frame,
                    visible,
                    &entry.images[image.image].url,
                    image.height,
                    (start - image.row) as u16,
                );
            }
        }
    }
}

fn reader_body(
    entry: &crate::model::Article,
    width: u16,
    inline: bool,
) -> (Vec<Line<'static>>, Vec<InlineImage>) {
    fn prose(text: &str, width: u16, lines: &mut Vec<Line<'static>>) {
        for text in text.lines() {
            let (text, style) = if let Some(heading) = text.strip_prefix("## ") {
                (heading, heading_style())
            } else if text.starts_with("[Image:") {
                (text, muted().italic())
            } else {
                (text, Style::default().fg(INK))
            };
            text_layout::wrap_line(text, width, style, lines);
        }
    }
    let mut lines = Vec::new();
    let mut images = Vec::new();
    if !inline {
        prose(&entry.body, width, &mut lines);
        return (lines, images);
    }
    let mut placed = vec![false; entry.images.len()];
    let mut cursor = 0;
    {
        let mut insert = |index: usize, lines: &mut Vec<Line<'static>>| {
            let height = Gallery::inline_height(width);
            images.push(InlineImage {
                row: lines.len(),
                height,
                image: index,
            });
            lines.extend((0..height).map(|_| Line::raw("")));
            placed[index] = true;
        };
        for span in entry.inline_images() {
            prose(&entry.body[cursor..span.start], width, &mut lines);
            insert(span.image, &mut lines);
            cursor = span.end;
        }
    }
    prose(&entry.body[cursor..], width, &mut lines);
    // Image enclosures/thumbnails have no HTML position: put them after the body.
    for (index, is_placed) in placed.iter().enumerate().take(64) {
        if !is_placed {
            lines.push(Line::raw(""));
            let height = Gallery::inline_height(width);
            images.push(InlineImage {
                row: lines.len(),
                height,
                image: index,
            });
            lines.extend((0..height).map(|_| Line::raw("")));
        }
    }
    (lines, images)
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    if let Some(find) = &app.find {
        let progress = format!(
            "{}/{}",
            find.current.map_or(0, |index| index + 1),
            find.matches.len()
        );
        let hint = if !find.matched {
            if find.editing {
                "No matches · Enter / Esc".to_owned()
            } else {
                "No matches · / edit · Esc exit".to_owned()
            }
        } else if find.editing {
            format!("{progress} · Enter confirm · Esc cancel")
        } else {
            format!("{progress} · n / N matches · Esc exit")
        };
        let [input, hint_area] = Layout::horizontal([
            Constraint::Min(1),
            Constraint::Length(hint.len() as u16 + 1),
        ])
        .areas(area);
        let text = format!("/{}", find.query);
        let width = Line::raw(text.as_str()).width().min(u16::MAX as usize) as u16;
        let overflow = width.saturating_sub(input.width.saturating_sub(1));
        frame.render_widget(
            Paragraph::new(text)
                .style(if find.matched {
                    accent()
                } else {
                    Style::default().fg(ERROR)
                })
                .scroll((0, overflow)),
            input,
        );
        if find.editing && !input.is_empty() {
            frame
                .set_cursor_position((input.x + width.min(input.width.saturating_sub(1)), input.y));
        }
        frame.render_widget(
            Paragraph::new(hint).style(muted()).right_aligned(),
            hint_area,
        );
        return;
    }
    let message = if !app.notice.is_empty() {
        app.notice.clone()
    } else if app.pending_g {
        "g…".into()
    } else {
        app.count
            .map_or_else(String::new, |count| format!("{count}…"))
    };
    frame.render_widget(Paragraph::new(message).style(muted()), area);
}

fn draw_errors(frame: &mut Frame, area: Rect, app: &mut App) {
    let [header, _, body, _, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(2),
    ])
    .areas(centered(area, 100));
    frame.render_widget(
        Paragraph::new("Praeco · Errors")
            .style(heading_style())
            .centered(),
        header,
    );
    let messages = app.error_messages();
    let mut lines = vec![
        Line::styled("Current feed failures and recent session errors", muted()),
        Line::raw(""),
    ];
    if messages.is_empty() {
        lines.push(Line::styled("No errors reported.", muted()));
    }
    for (index, message) in messages.iter().enumerate() {
        lines.push(Line::styled(
            format!("Error {}", index + 1),
            heading_style(),
        ));
        lines.extend(
            message
                .lines()
                .map(|line| Line::styled(line.to_owned(), Style::default().fg(ERROR))),
        );
        lines.push(Line::raw(""));
    }
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
    app.error_max_scroll = paragraph
        .line_count(body.width)
        .saturating_sub(body.height as usize)
        .min(u16::MAX as usize) as u16;
    app.error_scroll = app.error_scroll.min(app.error_max_scroll);
    frame.render_widget(paragraph.scroll((app.error_scroll, 0)), body);
    frame.render_widget(Paragraph::new("j/k · PgUp/PgDn scroll · R retries all feeds\nh/Esc/e back · q quits · cached articles remain available").style(muted()).wrap(Wrap { trim: false }), footer);
}

fn draw_help(frame: &mut Frame, area: Rect, app: &mut App, link_help: &[String]) {
    frame.render_widget(Clear, area);
    let bounds = centered(area, 76);
    let [_, header, _, body, footer, _] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(bounds);
    frame.render_widget(
        Paragraph::new("Praeco").style(heading_style()).centered(),
        header,
    );
    let help = "Keys\n\nj / k, arrows     Move through entries or scroll text\nl / Enter         Open a source or read an entry\nh / Esc           Back one level\nq                 Quit directly from any screen\nr                 Toggle read/unread; move down in lists\nR                 Refresh all feeds (live mode)\ne                 View scrollable error details\n/                 Search this list or article; highlight matches\nn / N             Search matches while active; otherwise unread items\n3j / 2k           Counted movement (draft binding)\ngg / G            First / last row or top / bottom\nCtrl-D / Ctrl-U   Scroll/move eight rows\nPgDn / PgUp       Scroll/move ten rows\no / O             Open original URL (configurable link actions)\n\nOpening marks read; highlighting does not.\nWhile entering a search query, keys type text; Esc cancels.\nEnter confirms; n/N cycle matches; Esc clears highlights/exits.\nEnter again opens the selected list item; Ctrl-C always quits.\nLive mode saves content/read state immediately; R fetches feeds.\n--demo is offline and never saves. Images display inline; no separate image mode.\nPhotos display in place as you scroll the article by default.\n--no-images disables all image downloads. --demo stays offline.\nLink keys use the selected entry's original URL. In articles, 2v sends link [2] to action v.\nForeground tools return here on exit; background tools leave reading active.";
    let help = format!(
        "{help}\n\nConfigured link actions (config.toml):\n{}\n\nExternal programs are disabled in --demo.",
        link_help.join("\n")
    );
    let lines = text_layout::plain(&help, body.width, Style::default().fg(INK));
    app.help_max_scroll = lines.len().saturating_sub(body.height as usize);
    app.help_scroll = app.help_scroll.min(app.help_max_scroll);
    frame.render_widget(
        Paragraph::new(
            lines
                .into_iter()
                .skip(app.help_scroll)
                .take(body.height as usize)
                .collect::<Vec<_>>(),
        ),
        body,
    );
    frame.render_widget(
        Paragraph::new("j/k · PgUp/PgDn scroll · h/Esc back · q quit").style(muted()),
        footer,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Action, demo};
    use ratatui::{Terminal, backend::TestBackend};

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, &mut ViewState::default()))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .chunks(width.max(1) as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn inline_layout_recovers_older_cache_positions_and_keeps_attachments_at_the_end() {
        let feed = crate::web::parse(br#"<rss version="2.0"><channel><title>Images</title><item><guid>one</guid>
            <description><![CDATA[<p>Before</p><img src="https://example.test/first.png" alt="First"/><p>After</p>]]></description>
            <enclosure url="https://example.test/attached.png" type="image/png" length="10"/>
            </item></channel></rss>"#, "https://example.test/feed", &url::Url::parse("https://example.test/feed").unwrap()).unwrap();
        let mut article = feed.entries[0].clone();
        let (new_lines, new_images) = reader_body(&article, 60, true);
        assert_eq!(new_images.len(), 2);
        assert_eq!(new_images[0].image, 0);
        assert_eq!(new_images[1].image, 1);
        let after = new_lines
            .iter()
            .position(|line| line.to_string() == "After")
            .unwrap();
        assert!(new_images[0].row < after && after < new_images[1].row);
        article.image_spans.clear();
        let (old_lines, old_images) = reader_body(&article, 60, true);
        assert_eq!(new_lines, old_lines);
        assert_eq!(
            old_images.iter().map(|image| image.row).collect::<Vec<_>>(),
            new_images.iter().map(|image| image.row).collect::<Vec<_>>()
        );
        let (_, text_only_images) = reader_body(&article, 60, false);
        assert!(text_only_images.is_empty());
        // Corrupt range metadata must never cause a UTF-8 slicing panic.
        article.image_spans = vec![crate::model::ImageSpan {
            start: usize::MAX,
            end: usize::MAX,
            image: 0,
        }];
        let (_, images) = reader_body(&article, 60, true);
        assert_eq!(images.len(), 2);
    }

    #[test]
    fn linked_image_wrappers_reserve_one_slot_and_keep_distinct_photos() {
        let feed = crate::web::parse(br#"<rss version="2.0"><channel><title>Images</title><item><guid>one</guid>
            <description><![CDATA[<p>Before</p>
            <a href="https://example.test/full.png"><div><img src="https://example.test/sized.png"/></div><div><img/><img/></div></a>
            <p>Between</p><img src="https://example.test/other.png"/>
            <p>After</p><a href="https://example.test/full.png"><img src="https://example.test/sized.png"/></a>
            ]]></description></item></channel></rss>"#, "https://example.test/feed", &url::Url::parse("https://example.test/feed").unwrap()).unwrap();
        let article = &feed.entries[0];
        let (lines, images) = reader_body(article, 60, true);
        assert_eq!(images.len(), 3, "{article:#?}");
        assert_eq!(images[0].image, images[2].image);
        assert_ne!(images[0].image, images[1].image);
        let row = |text: &str| {
            lines
                .iter()
                .position(|line| line.to_string() == text)
                .unwrap()
        };
        assert!(row("Before") < images[0].row);
        assert!(images[0].row < row("Between") && row("Between") < images[1].row);
        assert!(images[1].row < row("After") && row("After") < images[2].row);
        assert!(
            !lines
                .iter()
                .any(|line| line.to_string().contains("[Image:"))
        );
    }

    #[test]
    fn article_key_path_ignores_i_and_searches_the_article() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = App::new(demo::data());
        app.feeds[0].entries[0].body = "Inline photo\n\nText below the inline photo".into();
        app.feeds[0].entries[0].images = vec![crate::model::ArticleImage {
            url: "https://example.test/image.png".into(),
            alt: "A garden in spring".into(),
        }];
        app.update(Action::Open);
        app.update(Action::Open);
        let revision = app.read_revision;
        let mut view = ViewState::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        let scroll = app.reader_scroll;
        for code in [
            KeyCode::Char('i'),
            KeyCode::Char('/'),
            KeyCode::Char('i'),
            KeyCode::Char('n'),
            KeyCode::Char('l'),
            KeyCode::Char('i'),
            KeyCode::Char('n'),
            KeyCode::Char('e'),
            KeyCode::Enter,
            KeyCode::Char('n'),
            KeyCode::Char('N'),
            KeyCode::Esc,
        ] {
            let editing = app.find.as_ref().is_some_and(|find| find.editing);
            let action = crate::input::action(KeyEvent::new(code, KeyModifiers::NONE), editing);
            if code == KeyCode::Char('i') && !editing {
                assert!(action.is_none());
                assert_eq!(app.reader_scroll, scroll);
            }
            if let Some(action) = action {
                app.update(action);
            }
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            assert_eq!(app.screen, Screen::Reader);
            if code == KeyCode::Enter {
                let find = app.find.as_ref().unwrap();
                assert_eq!(find.query, "inline");
                assert_eq!(find.matches.len(), 2);
                assert!(!find.editing);
                assert!(
                    terminal
                        .backend()
                        .buffer()
                        .content
                        .iter()
                        .any(|cell| cell.bg == SEARCH_BG)
                );
            }
        }
        assert!(app.find.is_none());
        assert_eq!(app.read_revision, revision);
        let output = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(!output.contains("(i)") && !output.contains("Image 1/1"));
        assert!(!output.contains("previous/next image"));
    }

    #[test]
    fn screens_preserve_transparency_outside_opaque_logo_pixels() {
        let mut app = App::new(demo::data());
        let mut view = ViewState::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 32)).unwrap();
        for action in [
            None,
            Some(Action::Open),
            Some(Action::Open),
            Some(Action::Help),
            Some(Action::Back),
            Some(Action::Back),
            Some(Action::Find),
            Some(Action::Text('q')),
            Some(Action::CancelFind),
            Some(Action::Back),
            Some(Action::Errors),
            Some(Action::Back),
        ] {
            if let Some(action) = action {
                app.update(action);
            }
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            for (index, cell) in terminal.backend().buffer().content.iter().enumerate() {
                if app.find.is_some() && [SEARCH_BG, ACCENT].contains(&cell.bg) {
                    assert_eq!(cell.fg, HEADING);
                    assert_ne!(cell.symbol(), " ");
                } else if cell.bg != Color::Reset {
                    // A half-block can encode two opaque logo pixels of different colors.
                    // Background colors are never used for actual empty terminal space.
                    assert!(!app.show_help && index / 100 < logo::HEIGHT as usize);
                    assert_eq!(cell.symbol(), "▀");
                    assert!(
                        (cell.fg == logo::SHADOW && logo::FACE_COLORS.contains(&cell.bg))
                            || (cell.bg == logo::SHADOW && logo::FACE_COLORS.contains(&cell.fg))
                    );
                }
                assert!(!cell.modifier.contains(ratatui::style::Modifier::REVERSED));
            }
        }
    }

    #[test]
    fn error_view_wraps_all_failures_and_scrolls_to_the_end() {
        let mut app = App::new(demo::data());
        app.feeds[0].error = Some("A persisted source failure".into());
        app.report_error(&format!(
            "A long diagnostic: {}\nEND OF DIAGNOSTIC",
            "details ".repeat(200)
        ));
        app.update(Action::Errors);
        let first = render(&mut app, 60, 18);
        assert!(first.contains("Errors") && first.contains("persisted source failure"));
        assert!(app.error_max_scroll > 0);
        assert!(!first.contains("END OF DIAGNOSTIC"));
        app.update(Action::Last);
        assert!(render(&mut app, 60, 18).contains("END OF DIAGNOSTIC"));
        app.update(Action::Back);
        assert!(!app.show_errors);
        let mut empty = App::new(vec![]);
        empty.update(Action::Errors);
        assert!(render(&mut empty, 80, 24).contains("No errors reported"));
    }

    #[test]
    fn dates_use_abbreviated_month_and_zero_padded_day() {
        for (timestamp, expected) in [
            ("2026-12-02T12:00:00Z", "Dec 02"),
            ("2026-12-25T12:00:00Z", "Dec 25"),
            ("2024-02-29T12:00:00Z", "Feb 29"),
            ("2026-10-21T12:00:00Z", "Oct 21"),
            ("2026-12-25T00:30:00+14:00", "Dec 25"),
        ] {
            assert_eq!(display_date(Some(timestamp)).as_deref(), Some(expected));
        }
        for timestamp in [
            None,
            Some(""),
            Some("invalid"),
            Some("2026-02-30T12:00:00Z"),
        ] {
            assert_eq!(display_date(timestamp), None);
        }
    }

    #[test]
    fn entries_show_formatted_dates_with_missing_date_fallbacks() {
        for (published, list_date) in [
            (Some("2026-12-02T12:00:00Z"), "Dec 02"),
            (None, "—"),
            (Some("invalid"), "—"),
        ] {
            let mut app = App::new(demo::data());
            app.feeds[0].entries[0].published = published.map(str::to_owned);
            app.update(Action::Open);
            let output = render(&mut app, 120, 24);
            assert!(output.contains(list_date));
            assert!(!output.contains("12-02"));
        }
    }

    #[test]
    fn hybrid_numbering_uses_selectable_rows_only() {
        assert_eq!(number(2, 2), "3");
        assert_eq!(number(0, 2), "2");
        assert_eq!(number(7, 2), "5");
    }

    #[test]
    fn sources_have_sections_counts_and_no_simultaneous_reader() {
        let output = render(&mut App::new(demo::data()), 120, 40);
        for text in [
            "World",
            "Tech",
            "UBC",
            "(6/8)",
            "Systems Notebook – Blog",
            "The Workshop – Video",
            "Other",
        ] {
            assert!(output.contains(text), "missing {text}:\n{output}");
        }
        assert!(!output.contains("One key to quit"));
    }

    #[test]
    fn wordmark_is_centered_and_normal_screens_have_no_metadata_or_footer() {
        for width in [80, 101, 120] {
            let mut app = App::new(demo::data());
            for _ in 0..3 {
                let output = render(&mut app, width, 30);
                let lines = output.lines().collect::<Vec<_>>();
                assert!(lines[0].trim().starts_with("▀██▀█▄ ▀██▀█▄"));
                assert_eq!(
                    lines[0].find('▀').unwrap(),
                    (width as usize - logo::WIDTH as usize).div_ceil(2)
                );
                if app.screen != Screen::Sources {
                    assert!(lines.last().unwrap().trim().is_empty());
                }
                for removed in [
                    "Sources",
                    "172 unread",
                    "40 sources",
                    "j/k move",
                    "j/k scroll",
                    "draft ·",
                    "OFFLINE DRAFT",
                ] {
                    assert!(!output.contains(removed), "unexpected chrome: {removed}");
                }
                app.update(Action::Open);
            }
        }
    }

    #[test]
    fn section_headings_are_bright_and_not_dimmed() {
        let mut app = App::new(demo::data());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| draw(frame, &mut app, &mut ViewState::default()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        for (text, row) in [
            ("World", logo::HEIGHT),
            ("Tech", logo::HEIGHT + 3),
            ("UBC", logo::HEIGHT + 7),
            ("Other", logo::HEIGHT + 10),
        ] {
            let start = 79 - text.len();
            for column in start..start + text.len() {
                let cell = &buffer[(column as u16, row)];
                assert_eq!(cell.fg, HEADING);
                assert!(cell.modifier.contains(ratatui::style::Modifier::BOLD));
                assert!(cell.modifier.contains(ratatui::style::Modifier::UNDERLINED));
                assert!(!cell.modifier.contains(ratatui::style::Modifier::DIM));
                assert_eq!(cell.bg, Color::Reset);
            }
            for column in [start - 1, start + text.len()] {
                assert!(
                    !buffer[(column as u16, row)]
                        .modifier
                        .contains(ratatui::style::Modifier::UNDERLINED)
                );
            }
        }
    }

    #[test]
    fn all_screens_use_the_warm_foreground_palette() {
        let mut app = App::new(demo::data());
        let mut view = ViewState::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 32)).unwrap();
        for action in [
            None,
            Some(Action::Open),
            Some(Action::Open),
            Some(Action::Help),
            Some(Action::Back),
            Some(Action::Back),
            Some(Action::Find),
            Some(Action::Text('z')),
        ] {
            if let Some(action) = action {
                app.update(action);
            }
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            assert!(terminal.backend().buffer().content.iter().all(|cell| {
                [Color::Reset, INK, MUTED, ACCENT, HEADING, ERROR].contains(&cell.fg)
                    || logo::FACE_COLORS.contains(&cell.fg)
                    || cell.fg == logo::SHADOW
            }));
        }
    }

    #[test]
    fn source_mark_read_updates_its_unread_count_and_advances_selection() {
        let mut app = App::new(demo::data());
        app.update(Action::MarkRead);
        let output = render(&mut app, 100, 32);
        let feed = &app.feeds[0];
        let row = output
            .lines()
            .find(|line| line.contains(&feed.title))
            .unwrap();
        assert!(row.contains(&format!("(0/{})", feed.entries.len())));
        assert_eq!(app.source_row, 1);
        assert!(output.contains("Feed marked read"));
        app.update(Action::Move(-1));
        app.update(Action::MarkRead);
        let output = render(&mut app, 100, 32);
        let feed = &app.feeds[0];
        let row = output
            .lines()
            .find(|line| line.contains(&feed.title))
            .unwrap();
        assert!(row.contains(&format!("({}/{})", feed.entries.len(), feed.entries.len())));
        assert!(output.contains("Feed marked unread"));
        assert_eq!(app.source_row, 1);
    }

    #[test]
    fn source_rows_are_dense_and_headings_are_right_aligned() {
        for width in [80, 120] {
            let mut app = App::new(demo::data());
            let output = render(&mut app, width, 24);
            let lines = output.lines().collect::<Vec<_>>();
            let source_lines = [2, 3, 5, 6, 7, 9, 10, 12];
            let mut title_column = None;
            for (feed, row) in app.feeds.iter().zip(source_lines) {
                let row = row + logo::HEIGHT as usize - 1;
                let offset = lines[row].find(&feed.title).unwrap();
                let column = Line::raw(&lines[row][..offset]).width();
                assert_eq!(*title_column.get_or_insert(column), column);
                assert!(lines[row].contains(&format!(
                    "({}/{})",
                    feed.unread(),
                    feed.entries.len()
                )));
            }
            for (heading, row) in [("World", 1), ("Tech", 4), ("UBC", 8), ("Other", 11)] {
                let row = row + logo::HEIGHT as usize - 1;
                assert_eq!(lines[row].trim(), heading);
                assert_eq!(
                    lines[row].find(heading).unwrap(),
                    width as usize - 1 - heading.len()
                );
                // Underline is a text attribute, not a separate rule or spacer row.
                assert!(!lines[row + 1].trim().is_empty());
                assert!(!lines[row + 1].contains('─'));
            }
            assert!(!output.contains("OFFLINE DRAFT"));
            assert!(!output.contains("___"));
        }
    }

    #[test]
    fn compact_full_wordmark_is_used_on_all_roomy_screens() {
        for (width, height, large) in [
            (80, 24, true),
            (60, 24, true),
            (50, 24, true),
            (80, 23, false),
            (50, 14, false),
        ] {
            let mut app = App::new(demo::data());
            for _ in 0..3 {
                let output = render(&mut app, width, height);
                assert_eq!(output.contains("▀██▀█▄ ▀██▀█▄"), large);
                assert_eq!(output.lines().next().unwrap().trim() == "Praeco", !large);
                assert!(!output.contains("█████████╗"));
                app.update(Action::Open);
            }
        }
    }

    #[test]
    fn entry_rows_are_consecutive_and_titles_align() {
        let mut app = App::new(demo::data());
        app.update(Action::Move(2));
        app.update(Action::Open);
        let output = render(&mut app, 100, 24);
        let lines = output.lines().collect::<Vec<_>>();
        let mut title_column = None;
        for (index, entry) in app.selected_feed().unwrap().entries.iter().enumerate() {
            let row = index + logo::HEIGHT as usize;
            let offset = lines[row].find(&entry.title).unwrap();
            let column = Line::raw(&lines[row][..offset]).width();
            assert_eq!(*title_column.get_or_insert(column), column);
        }
    }

    #[test]
    fn entry_and_reader_screens_are_dedicated() {
        let mut app = App::new(demo::data());
        app.update(Action::Move(2));
        app.update(Action::Open);
        let output = render(&mut app, 100, 30);
        assert!(output.contains("One key to quit"));
        assert!(output.contains("Relative numbers belong beside the list"));
        assert!(!output.contains("World Dispatch"));
        app.update(Action::Open);
        let output = render(&mut app, 100, 30);
        assert!(output.contains("One key to quit, one key to go back"));
        assert!(output.contains("A small, predictable interaction"));
        assert!(!output.contains("Relative numbers belong beside the list"));
    }

    #[test]
    fn reader_uses_available_width_with_only_two_column_gutters() {
        for width in [50, 80, 120, 200] {
            let mut app = App::new(demo::data());
            app.feeds[0].entries[0].body = "x".repeat(usize::from(width - 4));
            app.update(Action::Open);
            app.update(Action::Open);
            let output = render(&mut app, width, 24);
            let body = output.lines().find(|line| line.contains("xxx")).unwrap();
            assert_eq!(body, format!("  {}  ", "x".repeat(usize::from(width - 4))));
        }
    }

    #[test]
    fn reader_title_is_centered_and_underlined_including_wrapped_lines() {
        use ratatui::style::Modifier;

        for width in [50, 80, 120] {
            let mut app = App::new(demo::data());
            app.feeds[0].entries[0].title =
                "A quiet article title that wraps on a narrow terminal".into();
            app.feeds[0].entries[0].body = "The article begins here.".into();
            app.update(Action::Open);
            app.update(Action::Open);
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            terminal
                .draw(|frame| draw(frame, &mut app, &mut ViewState::default()))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let mut title_rows = 0;
            for row in buffer.content.chunks(width as usize) {
                let underlined = row
                    .iter()
                    .enumerate()
                    .filter(|(_, cell)| cell.modifier.contains(Modifier::UNDERLINED))
                    .map(|(column, _)| column)
                    .collect::<Vec<_>>();
                if let (Some(&first), Some(&last)) = (underlined.first(), underlined.last()) {
                    title_rows += 1;
                    let right_margin = width as usize - last - 1;
                    assert!(first.abs_diff(right_margin) <= 1);
                    for cell in &row[first..=last] {
                        assert!(cell.modifier.contains(Modifier::UNDERLINED));
                        assert!(cell.modifier.contains(Modifier::BOLD));
                        assert_eq!(cell.fg, HEADING);
                    }
                }
                let text = row.iter().map(|cell| cell.symbol()).collect::<String>();
                if text.contains("The article begins here.") {
                    assert!(underlined.is_empty(), "body must not be underlined");
                }
            }
            assert_eq!(title_rows, if width == 50 { 2 } else { 1 });
        }
    }

    #[test]
    fn reader_header_shows_the_date_beneath_the_centered_title_and_links_only_below() {
        for width in [50, 80, 120] {
            for summary_only in [false, true] {
                let mut app = App::new(demo::data());
                let entry = &mut app.feeds[0].entries[0];
                entry.title = "A quiet article title that wraps on a narrow terminal".into();
                entry.body = "The article begins here.".into();
                entry.url = "https://example.test/article".into();
                entry.links = vec![entry.url.clone()];
                entry.summary_only = summary_only;
                entry.published = Some("2026-10-30T12:00:00Z".into());
                app.update(Action::Open);
                app.update(Action::Open);
                let output = render(&mut app, width, 24);
                let lines = output.lines().collect::<Vec<_>>();
                assert!(lines[0].trim().starts_with("▀██▀█▄ ▀██▀█▄"));
                assert!(
                    lines[logo::HEIGHT as usize]
                        .trim()
                        .starts_with("A quiet article title")
                );
                let body_row = lines
                    .iter()
                    .position(|line| line.contains("The article begins here."))
                    .unwrap();
                assert!(lines[body_row - 1].trim().is_empty());
                let date_row = logo::HEIGHT as usize + if width == 50 { 2 } else { 1 };
                assert_eq!(lines[date_row].trim(), "Oct 30, 2026");
                let left = lines[date_row].find("Oct 30, 2026").unwrap();
                let right = width as usize - left - "Oct 30, 2026".len();
                assert!(left.abs_diff(right) <= 1);
                assert_eq!(body_row, date_row + 2);
                assert!(
                    !lines[..body_row]
                        .iter()
                        .any(|line| line.contains("https://"))
                );
                assert_eq!(output.matches("https://example.test/article").count(), 1);
                for removed in [
                    "World Dispatch",
                    "Oct 09",
                    "undated",
                    "feed summary",
                    "feed content",
                    "────",
                ] {
                    assert!(
                        !output.contains(removed),
                        "unexpected reader chrome: {removed}"
                    );
                }
            }
        }
    }

    #[test]
    fn reader_reuses_visual_lines_and_invalidates_on_width_or_content_revision() {
        let mut app = App::new(demo::data());
        app.feeds[0].entries[0].body = "cached paragraph words ".repeat(10_000);
        app.update(Action::Open);
        app.update(Action::Open);
        let mut view = ViewState::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        let cached = view.reader.as_ref().unwrap().lines.as_ptr();
        app.update(Action::Move(1));
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert_eq!(view.reader.as_ref().unwrap().lines.as_ptr(), cached);
        let mut narrow = Terminal::new(TestBackend::new(50, 24)).unwrap();
        narrow
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert_ne!(view.reader.as_ref().unwrap().lines.as_ptr(), cached);
        let mut replacement = app.feeds.clone();
        replacement[0].entries[0].body = "CONTENT_REVISION_SENTINEL".into();
        app.replace_feeds(replacement);
        app.reader_scroll = 0;
        narrow
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(
            view.reader
                .as_ref()
                .unwrap()
                .lines
                .iter()
                .any(|line| line.to_string().contains("CONTENT_REVISION_SENTINEL"))
        );
    }

    #[test]
    fn help_reaches_both_ends_at_every_supported_size() {
        for (width, height) in [(50, 14), (80, 24), (120, 40)] {
            let mut app = App::new(demo::data());
            app.update(Action::Help);
            render(&mut app, width, height);
            app.update(Action::Last);
            let end = render(&mut app, width, height);
            assert!(end.contains("External programs are disabled in --demo."));
            app.update(Action::First);
            assert!(render(&mut app, width, height).contains("Keys"));
        }
    }

    #[test]
    fn reader_dates_have_safe_fallbacks() {
        for published in [None, Some("not a date")] {
            let mut app = App::new(demo::data());
            app.feeds[0].entries[0].published = published.map(str::to_owned);
            app.update(Action::Open);
            app.update(Action::Open);
            let output = render(&mut app, 80, 24);
            assert!(output.contains("Undated"));
            assert!(!output.contains("not a date"));
        }
    }

    #[test]
    fn imported_prose_reflows_like_an_unbroken_paragraph_at_different_widths() {
        let prose = "Scientific tool use for complex life sciences research. ".repeat(12);
        let rss = format!(
            "<rss version='2.0'><channel><title>News</title><item><guid>one</guid>\
             <title>Research</title><description><![CDATA[<p>{prose}</p>]]></description>\
             </item></channel></rss>"
        );
        let feed = crate::web::parse(
            rss.as_bytes(),
            "https://example.test/feed",
            &url::Url::parse("https://example.test/feed").unwrap(),
        )
        .unwrap();
        let mut reference = feed.clone();
        reference.entries[0].body = prose.trim_end().to_owned();
        let mut actual = App::new(vec![feed]);
        let mut expected = App::new(vec![reference]);
        for app in [&mut actual, &mut expected] {
            app.update(Action::Open);
            app.update(Action::Open);
        }
        for width in [50, 80, 120, 50] {
            assert_eq!(
                render(&mut actual, width, 40),
                render(&mut expected, width, 40)
            );
        }
    }

    #[test]
    fn link_launch_feedback_is_visible_in_entries_and_articles() {
        let mut app = App::new(demo::data());
        app.update(Action::Open);
        let mut action = crate::config::LinkAction {
            command: vec!["mpv".into(), "{url}".into()],
            mode: crate::config::Mode::Background,
        };
        for screen in [Screen::Entries, Screen::Reader] {
            app.screen = screen;
            for notice in [
                crate::external::opening_notice(&action),
                crate::external::success_notice(&action),
            ] {
                app.notice = notice.clone();
                assert!(render(&mut app, 100, 32).contains(&notice));
            }
            action.mode = crate::config::Mode::Foreground;
            app.notice = crate::external::success_notice(&action);
            assert!(render(&mut app, 100, 32).contains("Returned from mpv"));
            action.mode = crate::config::Mode::Background;
        }
    }

    #[test]
    fn fetch_bar_survives_navigation_find_notices_help_and_errors() {
        let status = "Fetching 2/40 · Science Daily";
        for (width, height) in [(50, 14), (80, 24), (120, 40)] {
            let mut app = App::new(demo::data());
            app.fetch_status = Some(status.into());
            for action in [
                Action::Move(1),
                Action::Open,
                Action::Find,
                Action::Text('a'),
                Action::CancelFind,
                Action::Open,
                Action::Move(1),
                Action::MarkRead,
                Action::Help,
                Action::Back,
                Action::Errors,
                Action::Back,
            ] {
                app.update(action);
                let output = render(&mut app, width, height);
                assert_eq!(output.lines().last().unwrap().trim(), status, "{action:?}");
                assert_eq!(output.matches(status).count(), 1);
                if let Some(find) = &app.find {
                    assert!(output.contains(&format!("/{}", find.query)));
                }
            }
            app.fetch_status = None;
            assert!(!render(&mut app, width, height).contains("Fetching"));
        }
    }

    #[test]
    fn reader_links_are_at_the_end_and_header_scrolls_away() {
        for width in [50, 80, 120] {
            let mut app = App::new(demo::data());
            let entry = &mut app.feeds[0].entries[0];
            entry.title = "An article with links".into();
            entry.url = "https://example.test/article".into();
            let attachment = "https://media.example.test/video.mp4";
            let long_url = format!(
                "https://example.test/{}end-of-long-link",
                "path/".repeat(20)
            );
            entry.links = vec![entry.url.clone(), attachment.into(), long_url];
            entry.body = (1..=45).map(|n| format!("Body paragraph {n}.\n")).collect();
            app.update(Action::Open);
            app.update(Action::Open);
            let mut view = ViewState::default();
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            let snapshot = |terminal: &Terminal<TestBackend>| {
                terminal
                    .backend()
                    .buffer()
                    .content
                    .chunks(width as usize)
                    .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            let top = snapshot(&terminal);
            assert!(top.contains("Body paragraph 1."));
            assert!(!top.contains("Links:"));
            assert_eq!(top.matches("https://example.test/article").count(), 0);
            app.update(Action::Last);
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            let bottom = snapshot(&terminal);
            assert!(app.reader_scroll > 0);
            assert!(!bottom.contains("An article with links"));
            assert!(!bottom.contains("▀██▀█▄ ▀██▀█▄"));
            assert!(!bottom.contains("Praeco"));
            assert!(bottom.contains("Links:"));
            assert!(bottom.contains("[1]: https://example.test/article"));
            assert!(bottom.contains(&format!("[2]: {attachment}")));
            assert!(bottom.contains("end-of-long-link"));
            assert_eq!(bottom.matches("https://example.test/article").count(), 1);
            app.update(Action::First);
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            assert!(snapshot(&terminal).contains("Body paragraph 1."));
        }
    }

    #[test]
    fn reader_header_scrolls_line_by_line_and_returns_at_the_top() {
        for (width, height) in [(50, 14), (50, 24), (80, 24), (120, 40)] {
            let mut app = App::new(demo::data());
            let entry = &mut app.feeds[0].entries[0];
            entry.title = "A distinctive reader title".into();
            entry.published = Some("2026-10-30T12:00:00Z".into());
            entry.body = (1..=100).map(|n| format!("Article line {n}.\n")).collect();
            app.update(Action::Open);
            app.update(Action::Open);
            let mut view = ViewState::default();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            let top = terminal.backend().buffer().clone();
            let header_height = reader_header(
                app.selected_article().unwrap(),
                width - 4,
                masthead_height(Rect::new(0, 0, width, height)),
            )
            .len();

            app.update(Action::Move(1));
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            assert_eq!(app.reader_scroll, 1);
            let scrolled = terminal.backend().buffer();
            for y in 0..height - 4 {
                for x in 0..width {
                    assert_eq!(scrolled[(x, y)], top[(x, y + 1)]);
                }
            }

            app.reader_scroll = header_height;
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            let scrolled = terminal.backend().buffer();
            let text = scrolled
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(!text.contains("A distinctive reader title"));
            assert!(!text.contains("Oct 30, 2026"));
            assert!(
                scrolled.content[..width as usize]
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
                    .contains("Article line 1.")
            );

            app.update(Action::First);
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            assert_eq!(terminal.backend().buffer(), &top);
        }
    }

    #[test]
    fn very_long_original_urls_leave_body_space_and_can_be_read_at_the_end() {
        let mut app = App::new(demo::data());
        let entry = &mut app.feeds[0].entries[0];
        entry.title = "A short title".into();
        entry.url = format!(
            "https://example.test/{}end-of-original",
            "path/".repeat(100)
        );
        entry.links.clear();
        entry.body = "Body stays readable.".into();
        app.update(Action::Open);
        app.update(Action::Open);
        let mut terminal = Terminal::new(TestBackend::new(50, 14)).unwrap();
        let mut view = ViewState::default();
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("Body stays readable."));
        app.update(Action::Last);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("end-of-original"));
    }

    #[test]
    fn reader_without_extra_links_still_lists_the_original_once_at_the_bottom() {
        let mut app = App::new(demo::data());
        let entry = &mut app.feeds[0].entries[0];
        entry.url = "https://example.test/article".into();
        entry.links.clear();
        entry.body = "A short article.".into();
        app.update(Action::Open);
        app.update(Action::Open);
        let output = render(&mut app, 100, 24);
        assert!(output.contains("Links:"));
        assert!(output.contains("[1]: https://example.test/article"));
        assert_eq!(output.matches("https://example.test/article").count(), 1);
    }

    #[test]
    fn small_terminals_render_screens_instead_of_a_resize_message() {
        for (width, height) in [(20, 6), (30, 8), (40, 10), (49, 14), (50, 13)] {
            let mut app = App::new(demo::data());
            for _ in 0..3 {
                let output = render(&mut app, width, height);
                assert!(!output.contains("Resize"), "{width} × {height}");
                assert!(!output.trim().is_empty(), "{width} × {height}");
                app.update(Action::Open);
            }
            app.update(Action::Help);
            let output = render(&mut app, width, height);
            assert!(!output.contains("Resize"));
            assert!(app.help_max_scroll > 0);
            app.update(Action::Back);
            app.show_errors = true;
            let output = render(&mut app, width, height);
            assert!(output.contains("Errors"));
        }
    }

    #[test]
    fn only_extremely_small_terminals_show_the_resize_message() {
        for (width, height) in [(19, 14), (50, 5)] {
            let output = render(&mut App::new(demo::data()), width, height);
            assert!(output.contains("Resize to 20 × 6."));
        }
    }

    #[test]
    fn tiny_empty_and_resized_screens_do_not_panic() {
        for (width, height) in [
            (0, 0),
            (1, 1),
            (19, 6),
            (20, 5),
            (20, 6),
            (40, 10),
            (50, 14),
            (80, 24),
            (140, 40),
        ] {
            let mut app = App::new(demo::data());
            for _ in 0..3 {
                render(&mut app, width, height);
                app.update(Action::Open);
            }
            app.update(Action::Help);
            render(&mut app, width, height);
        }
        assert!(render(&mut App::new(vec![]), 80, 24).contains("No sources yet"));
        let mut app = App::new(demo::data());
        app.update(Action::Last);
        app.update(Action::Open);
        assert!(render(&mut app, 80, 24).contains("No cached entries"));
    }

    #[test]
    fn large_library_scrolls_finds_offscreen_and_preserves_source_viewport() {
        let mut app = App::new(demo::data());
        let mut view = ViewState::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let snapshot = |terminal: &Terminal<TestBackend>| {
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(!snapshot(&terminal).contains("The Closed Gallery"));
        app.update(Action::Last);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(view.sources.offset() > 0);
        assert!(snapshot(&terminal).contains("The Closed Gallery – Newsletter"));
        assert!(!snapshot(&terminal).contains("World Dispatch"));
        app.update(Action::First);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(!snapshot(&terminal).contains("Letters from Elsewhere"));

        app.update(Action::Find);
        for character in "Letters from Elsewhere".chars() {
            app.update(Action::Text(character));
        }
        app.update(Action::AcceptFind);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert_eq!(app.selected_feed().unwrap().id, "letters-abroad");
        // Wide glyphs have a trailing spacer cell in TestBackend's buffer.
        assert!(snapshot(&terminal).contains("café, 雨"));
        assert!(snapshot(&terminal).contains("& Δ – Blog"));
        let offset = view.sources.offset();
        app.update(Action::Open);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        app.update(Action::Back);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert_eq!(view.sources.offset(), offset);
        assert!(snapshot(&terminal).contains("café, 雨"));
        assert!(snapshot(&terminal).contains("& Δ – Blog"));

        app.update(Action::First);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(view.sources.offset() <= 1);
        assert!(snapshot(&terminal).contains("World Dispatch – News"));
    }

    #[test]
    fn search_highlights_all_title_occurrences_and_distinguishes_the_active_hit() {
        let mut app = App::new(demo::data());
        app.feeds.truncate(3);
        app.feeds[0].title = "xx Café CAFÉ yy".into();
        app.feeds[1].title = "café".into();
        app.feeds[2].title = "No matching accent: CAFE".into();
        let mut view = ViewState::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.update(Action::Find);
        for ch in "café".chars() {
            app.update(Action::Text(ch));
        }
        for step in 0..3 {
            terminal
                .draw(|frame| draw(frame, &mut app, &mut view))
                .unwrap();
            let cells = &terminal.backend().buffer().content;
            assert_eq!(
                cells
                    .iter()
                    .filter(|cell| cell.bg == ACCENT && cell.fg == HEADING)
                    .count(),
                4
            );
            assert_eq!(cells.iter().filter(|cell| cell.bg == SEARCH_BG).count(), 8);
            if step == 0 {
                app.update(Action::AcceptFind);
            }
            app.update(Action::NextUnread(false));
        }
        app.update(Action::Back);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(
            !terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.bg == SEARCH_BG)
        );
        assert!(app.find.is_none());
    }

    #[test]
    fn reader_search_cycles_within_the_article_and_scrolls_to_offscreen_hits() {
        let mut app = App::new(demo::data());
        app.feeds[0].entries[0].title = "Searchable article".into();
        app.feeds[0].entries[0].body = format!(
            "Before\nneedle NEEDLE\n{}\nlast needle",
            "ordinary line\n".repeat(60)
        );
        app.update(Action::Open);
        app.update(Action::Open);
        let entry = app.entry_row();
        let revision = app.read_revision;
        let mut terminal = Terminal::new(TestBackend::new(60, 18)).unwrap();
        let mut view = ViewState::default();
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        app.update(Action::Find);
        for ch in "needle".chars() {
            app.update(Action::Text(ch));
        }
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert_eq!(app.find.as_ref().unwrap().matches.len(), 3);
        app.update(Action::AcceptFind);
        app.update(Action::NextUnread(false));
        app.update(Action::NextUnread(false));
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(app.reader_scroll > 40);
        let output = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(output.contains("last needle") && output.contains("3/3"));
        assert_eq!(app.entry_row(), entry);
        assert_eq!(app.read_revision, revision);
        terminal.backend_mut().resize(45, 14);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert_eq!(app.find.as_ref().unwrap().matches.len(), 3);
        app.update(Action::NextUnread(false));
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(app.reader_scroll < 20);
        app.update(Action::Back);
        assert_eq!(app.screen, Screen::Reader);
        terminal
            .draw(|frame| draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(
            !terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.bg == SEARCH_BG)
        );
    }

    #[test]
    fn local_find_and_help_render() {
        let mut app = App::new(demo::data());
        app.update(Action::Find);
        for character in "zzzz".chars() {
            app.update(Action::Text(character));
        }
        assert!(render(&mut app, 80, 24).contains("No matches"));
        app.update(Action::CancelFind);
        app.update(Action::Help);
        assert!(render(&mut app, 80, 30).contains("Toggle read/unread; move down in lists"));
    }
}
