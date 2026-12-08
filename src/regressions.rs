//! Permanent correctness regressions from the code audit. Timings are diagnostic;
//! cache-reuse and lazy-loading invariants are tested in the owning modules.
use crate::{
    app::{Action, App},
    model::Feed,
    store::Store,
    ui, web,
};
use ratatui::{Terminal, backend::TestBackend};
use std::time::Instant;
use url::Url;

fn rss(item: &str) -> Feed {
    let xml = format!(
        "<rss version='2.0'><channel><title>News</title><item><guid>one</guid><title>Story</title><link>https://example.test/story</link>{item}</item></channel></rss>"
    );
    web::parse(
        xml.as_bytes(),
        "https://example.test/feed",
        &Url::parse("https://example.test/feed").unwrap(),
    )
    .unwrap()
}
fn atom(content: &str) -> Feed {
    let xml = format!(
        "<feed xmlns='http://www.w3.org/2005/Atom' xml:base='https://example.test/root/'><id>feed</id><title>News</title><updated>2026-01-01T00:00:00Z</updated><entry xml:base='posts/'><id>one</id><title>Story</title><updated>2026-01-01T00:00:00Z</updated><link href='story.html'/>{content}</entry></feed>"
    );
    web::parse(
        xml.as_bytes(),
        "https://example.test/feed",
        &Url::parse("https://example.test/feed").unwrap(),
    )
    .unwrap()
}
fn snapshot(
    app: &mut App,
    terminal: &mut Terminal<TestBackend>,
    view: &mut ui::ViewState,
) -> String {
    terminal.draw(|f| ui::draw(f, app, view)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect()
}
fn reader(feed: Feed) -> App {
    let mut app = App::new(vec![feed]);
    app.update(Action::Open);
    app.update(Action::Open);
    app
}

#[test]
fn rss_enclosure_is_retained() {
    let feed = rss(
        "<description>Podcast</description><enclosure url='https://media.example.test/episode.mp3' type='audio/mpeg' length='123'/>",
    );
    assert!(
        feed.entries[0]
            .links
            .iter()
            .any(|l| l.ends_with("episode.mp3")),
        "links={:?}",
        feed.entries[0].links
    );
}
#[test]
fn image_url_is_retained() {
    let feed = rss(
        "<description><![CDATA[<p>Photo</p><img src='https://images.example.test/photo.jpg' alt='A photo'>]]></description>",
    );
    assert!(
        feed.entries[0]
            .links
            .iter()
            .any(|l| l.ends_with("photo.jpg")),
        "entry={:?}",
        feed.entries[0]
    );
}
#[test]
fn external_content_url_is_retained_without_fetching() {
    let feed = atom("<content src='https://example.test/full.txt' type='text/plain'/>");
    assert!(
        feed.entries[0]
            .links
            .iter()
            .any(|l| l.ends_with("full.txt")),
        "links={:?}",
        feed.entries[0].links
    );
}
#[test]
fn inherited_relative_xml_base_is_resolved() {
    let feed = atom(
        "<content type='html' xml:base='assets/'>&lt;p&gt;&lt;a href='notes.html'&gt;Notes&lt;/a&gt;&lt;/p&gt;</content>",
    );
    assert!(
        feed.entries[0]
            .links
            .iter()
            .any(|l| l == "https://example.test/root/posts/assets/notes.html"),
        "links={:?}",
        feed.entries[0].links
    );
}
#[test]
fn literal_footnotes_are_not_removed_or_trusted_as_links() {
    let feed =
        rss("<description><![CDATA[<p>Opening</p><p>[1]: javascript:alert(1)</p>]]></description>");
    assert!(
        feed.entries[0].body.contains("[1]: javascript:alert(1)"),
        "body={:?}; links={:?}",
        feed.entries[0].body,
        feed.entries[0].links
    );
}
#[test]
fn help_can_reach_its_last_instructions() {
    let mut app = App::new(crate::demo::data());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut view = ui::ViewState::default();
    app.update(Action::Help);
    snapshot(&mut app, &mut terminal, &mut view);
    app.update(Action::Last);
    let text = snapshot(&mut app, &mut terminal, &mut view);
    assert!(
        text.contains("Ctrl-C always quits"),
        "last help instructions are inaccessible"
    );
}
#[test]
fn article_end_is_reachable_after_65535_rows() {
    let mut feed = rss("<description>Placeholder</description>");
    feed.entries[0].body = format!("{}FINAL_ARTICLE_SENTINEL", "line\n".repeat(70_000));
    let mut app = reader(feed);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut view = ui::ViewState::default();
    snapshot(&mut app, &mut terminal, &mut view);
    app.update(Action::Last);
    let text = snapshot(&mut app, &mut terminal, &mut view);
    assert!(
        text.contains("FINAL_ARTICLE_SENTINEL"),
        "scroll={} max={}",
        app.reader_scroll,
        app.reader_max_scroll
    );
}
#[test]
fn ordinary_table_does_not_expand_output_by_100_times() {
    let markup = format!(
        "<table><tr><td>{}</td><td>value</td></tr>{}</table>",
        "a".repeat(10_000),
        "<tr><td>x</td><td>y</td></tr>".repeat(200)
    );
    let input = format!("<description><![CDATA[{markup}]]></description>");
    let start = Instant::now();
    let feed = rss(&input);
    println!(
        "TABLE: input={} rendered={} elapsed={:?}",
        input.len(),
        feed.entries[0].body.len(),
        start.elapsed()
    );
    assert!(feed.entries[0].body.len() < input.len() * 100);
}
#[test]
fn repeated_html_links_are_deduplicated() {
    let feed = rss(
        "<description><![CDATA[<p><a href='/about'>About</a> and <a href='/about'>again</a></p>]]></description>",
    );
    let count = feed.entries[0]
        .links
        .iter()
        .filter(|link| link.ends_with("/about"))
        .count();
    assert_eq!(count, 1, "links={:?}", feed.entries[0].links);
}
#[test]
fn plain_text_urls_are_in_the_link_list() {
    let feed =
        atom("<content type='text'>See https://example.test/reference for details.</content>");
    assert!(
        feed.entries[0]
            .links
            .iter()
            .any(|l| l == "https://example.test/reference"),
        "links={:?}",
        feed.entries[0].links
    );
}
#[test]
fn unrelated_sqlite_database_is_rejected_without_modification() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE unrelated(value TEXT); INSERT INTO unrelated VALUES ('keep me');",
    )
    .unwrap();
    drop(db);
    let result = Store::open(&path);
    assert!(
        result.is_err(),
        "an unrelated SQLite database was accepted and its schema modified"
    );
}

#[test]
fn performance_measurements() {
    let mut feed = rss("<description>Placeholder</description>");
    feed.entries[0].body = "scientific research prose ".repeat(40_000);
    let mut app = reader(feed);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut view = ui::ViewState::default();
    let start = Instant::now();
    snapshot(&mut app, &mut terminal, &mut view);
    println!("RENDER: cold_layout={:?}", start.elapsed());
    let start = Instant::now();
    for _ in 0..20 {
        snapshot(&mut app, &mut terminal, &mut view);
    }
    println!(
        "RENDER: body_bytes={} cached_top_draw_avg={:?}",
        app.feeds[0].entries[0].body.len(),
        start.elapsed() / 20
    );
    app.update(Action::Last);
    let start = Instant::now();
    for _ in 0..20 {
        snapshot(&mut app, &mut terminal, &mut view);
    }
    println!("RENDER: cached_bottom_draw_avg={:?}", start.elapsed() / 20);

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("cache")).unwrap();
    let template = rss("<description>Small body</description>");
    let feeds = (0..500)
        .map(|n| {
            let mut f = template.clone();
            f.id = format!("https://example.test/{n}/{}", "source".repeat(20));
            f.entries = (0..15)
                .map(|i| {
                    let mut a = template.entries[0].clone();
                    a.id = format!("{i}:{}", "entry".repeat(30));
                    a
                })
                .collect();
            f
        })
        .collect();
    let mut app = App::new(feeds);
    let start = Instant::now();
    for _ in 0..100 {
        super::apply_action(&mut app, Action::Move(1), Some(&mut store)).unwrap();
    }
    println!("ACTION: 7500 entries avg={:?}", start.elapsed() / 100);
    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(&mut app).update(Action::Move(-1));
    }
    println!("ACTION: direct update avg={:?}", start.elapsed() / 100);

    let mut subscriptions = Vec::new();
    let payload = "Article text goes here. ".repeat(900);
    for n in 0..100 {
        let mut feed = template.clone();
        feed.id = format!("https://example.test/feed/{n}");
        feed.entries = (0..15)
            .map(|i| {
                let mut article = template.entries[0].clone();
                article.id = i.to_string();
                article.body = payload.clone();
                article
            })
            .collect();
        subscriptions.push(crate::subscriptions::Subscription {
            url: feed.id.clone(),
            name: None,
            section: None,
        });
        store.merge(&feed).unwrap();
    }
    let start = Instant::now();
    for _ in 0..3 {
        let metadata = store.load(&subscriptions).unwrap();
        assert!(
            metadata
                .iter()
                .flat_map(|feed| &feed.entries)
                .all(|entry| !entry.body_loaded && entry.body.is_empty())
        );
        std::hint::black_box(metadata);
    }
    println!(
        "LOAD: metadata_only feeds=100 entries=1500 omitted_body_bytes={} avg={:?}",
        payload.len() * 1500,
        start.elapsed() / 3
    );
}
