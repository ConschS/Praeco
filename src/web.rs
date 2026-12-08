//! Bounded HTTP/local-file loading and feed-only text normalization. Never scrapes pages.
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use feed_rs::{model::Text, parser};
use reqwest::{blocking::Client, redirect::Policy};
use url::Url;

use crate::{
    content::{self, Links, MAX_ARTICLE_BYTES, MAX_FEED_BYTES},
    model::{Article, Feed},
    subscriptions::{display_source, http_url, local_path},
    xml_base,
};

pub const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("Praeco/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("too many redirects")
            } else if http_url(attempt.url().as_str()).is_err() {
                attempt.error("redirect must use HTTP(S) without credentials")
            } else {
                attempt.follow()
            }
        }))
        .build()?)
}

pub fn fetch(client: &Client, url: &str) -> Result<Feed> {
    load_feed(client, url).with_context(|| format!("Cannot load feed {}", display_source(url)))
}

fn local_error(path: &Path, error: io::Error) -> anyhow::Error {
    let hint = match error.kind() {
        io::ErrorKind::NotFound => "File not found; check the path in your subscription file",
        io::ErrorKind::PermissionDenied => {
            "Permission denied; check file and parent-directory access"
        }
        _ => "Cannot read local feed",
    };
    anyhow::Error::new(error).context(format!("{hint}: {}", path.display()))
}

fn load_feed(client: &Client, url: &str) -> Result<Feed> {
    let source = Url::parse(url)?;
    if source.scheme() == "file" {
        let path = local_path(&source)?;
        let metadata = fs::metadata(&path).map_err(|error| local_error(&path, error))?;
        ensure!(
            metadata.is_file(),
            "local feed must be a regular file, not a directory or device: {}",
            path.display()
        );
        ensure!(
            metadata.len() <= MAX_RESPONSE_BYTES,
            "feed exceeds the 4 MiB response limit"
        );
        let file = File::open(&path).map_err(|error| local_error(&path, error))?;
        let bytes = read_bytes(file)
            .with_context(|| format!("Cannot read local feed {}", path.display()))?;
        return parse(&bytes, url, &source);
    }
    http_url(url)?;
    let response = client.get(url).send()?.error_for_status()?;
    ensure!(
        response
            .content_length()
            .is_none_or(|length| length <= MAX_RESPONSE_BYTES),
        "feed exceeds the 4 MiB response limit"
    );
    let base = response.url().clone();
    parse(&read_bytes(response)?, url, &base)
}

fn read_bytes(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_RESPONSE_BYTES,
        "feed exceeds the 4 MiB response limit"
    );
    Ok(bytes)
}

/// Remove terminal controls, including ESC/C1 and bidi overrides, before display/storage.
pub fn clean_text(text: &str) -> String {
    text.chars()
        .filter(|&c| {
            (!c.is_control() || c == '\n' || c == '\t')
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn resolve(base: &Url, value: &str) -> Option<String> {
    let url = base.join(value).ok()?;
    http_url(url.as_str()).ok().map(|url| url.to_string())
}

fn html(input: &str, base: &Url) -> Result<(String, Vec<String>)> {
    let links = std::rc::Rc::new(std::cell::RefCell::new(Links::default()));
    let body = content::html(input, base, links.clone())?;
    let urls = links.borrow().urls.clone();
    Ok((body, urls))
}

fn text(value: &Text, base: &Url) -> Result<(String, Vec<String>)> {
    if value.content_type.as_str() == "text/plain" {
        Ok((clean_text(&value.content), Vec::new()))
    } else {
        html(&value.content, base)
    }
}

pub fn parse(bytes: &[u8], source: &str, base: &Url) -> Result<Feed> {
    ensure!(
        !bytes.iter().all(u8::is_ascii_whitespace),
        "Feed is empty. Supply an RSS/Atom document, then refresh again"
    );
    ensure!(
        bytes.len() as u64 <= MAX_RESPONSE_BYTES,
        "feed exceeds the 4 MiB response limit"
    );
    let bases = xml_base::read(bytes, base).context("Invalid feed XML/base URI")?;
    // GUID/Atom ID first. Missing IDs use a stable link (not a mutable title),
    // then title. Untitled, linkless items have no reliable identity and are skipped.
    let parsed = parser::Builder::new()
        .base_uri(Some(base.as_str()))
        .id_generator(|links, title, _| {
            links
                .iter()
                .find(|link| link.rel.as_deref().is_none_or(|rel| rel == "alternate"))
                .or_else(|| links.first())
                .map(|link| format!("link:{}", link.href))
                .or_else(|| {
                    title
                        .as_ref()
                        .map(|title| format!("title:{}", title.content))
                })
                .unwrap_or_default()
        })
        .build()
        .parse(bytes)
        .context("Not a valid RSS/Atom feed. Expected feed XML, not an HTML page, article, or subscription list")?;
    let title = parsed
        .title
        .as_ref()
        .map(|title| text(title, &bases.title.content_url(base.as_str())))
        .transpose()?
        .map(|(title, _)| title.replace('\n', " "))
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| source.to_owned());
    ensure!(
        title.len() <= 16 * 1024,
        "Feed title exceeds the 16 KiB limit"
    );
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut normalized_bytes = title.len();
    for (index, entry) in parsed.entries.into_iter().enumerate() {
        if entry.id.is_empty() || !seen.insert(entry.id.clone()) {
            continue;
        }
        let entry_base = base.clone();
        let url = entry
            .links
            .iter()
            .find(|link| link.rel.as_deref().is_none_or(|rel| rel == "alternate"))
            .and_then(|link| resolve(&entry_base, &link.href))
            .unwrap_or_default();
        let entry_bases = bases.entries.get(index);
        let content_base = entry_bases
            .map(|b| b.content.content_url(&url))
            .unwrap_or_else(|| Url::parse(&url).unwrap_or_else(|_| base.clone()));
        let summary_base = entry_bases
            .map(|b| b.summary.content_url(&url))
            .unwrap_or_else(|| content_base.clone());
        let title_base = entry_bases
            .map(|b| b.title.content_url(&url))
            .unwrap_or_else(|| content_base.clone());
        let links = std::rc::Rc::new(std::cell::RefCell::new(Links::default()));
        links.borrow_mut().add(base, &url);
        let content = entry.content.as_ref().filter(|content| {
            matches!(
                content.content_type.as_str(),
                "text/plain" | "text/html" | "application/xhtml+xml"
            ) && content
                .body
                .as_ref()
                .is_some_and(|body| !body.trim().is_empty())
        });
        let mut body = if let Some(content) = content {
            if content.content_type.as_str() == "text/plain" {
                let body = clean_text(content.body.as_deref().unwrap());
                links.borrow_mut().extract(&body, &content_base);
                body
            } else {
                content::html(
                    content.body.as_deref().unwrap(),
                    &content_base,
                    links.clone(),
                )?
            }
        } else if let Some(summary) = &entry.summary {
            if summary.content_type.as_str() == "text/plain" {
                let body = clean_text(&summary.content);
                links.borrow_mut().extract(&body, &summary_base);
                body
            } else {
                content::html(&summary.content, &summary_base, links.clone())?
            }
        } else {
            String::new()
        };
        for link in &entry.links {
            links.borrow_mut().add(base, &link.href);
            if link
                .media_type
                .as_deref()
                .is_some_and(|mime| mime.starts_with("image/"))
            {
                links
                    .borrow_mut()
                    .add_image(base, &link.href, link.title.as_deref().unwrap_or(""));
            }
        }
        if let Some(resource) = &entry.content
            && let Some(src) = &resource.src
        {
            links.borrow_mut().add(&content_base, &src.href);
            if resource.content_type.as_str().starts_with("image/") {
                links.borrow_mut().add_image(&content_base, &src.href, "");
            }
        }
        for media in &entry.media {
            let alt = media
                .title
                .as_ref()
                .map_or("", |title| title.content.as_str());
            for item in &media.content {
                if let Some(url) = &item.url {
                    links.borrow_mut().add(base, url.as_str());
                    if item
                        .content_type
                        .as_ref()
                        .is_some_and(|mime| mime.as_str().starts_with("image/"))
                    {
                        links.borrow_mut().add_image(base, url.as_str(), alt);
                    }
                }
            }
            for image in &media.thumbnails {
                links.borrow_mut().add_image(
                    base,
                    &image.image.uri,
                    image.image.title.as_deref().unwrap_or(alt),
                );
            }
        }
        links.borrow().check()?;
        let images = links.borrow().images.clone();
        let image_spans = links.borrow().image_spans.clone();
        let links = links.borrow().urls.clone();
        if body.trim().is_empty() {
            body = "No text supplied by this feed. See the original URL or attachments.".into();
        }
        let title = entry
            .title
            .as_ref()
            .map(|value| text(value, &title_base))
            .transpose()?
            .map(|(value, _)| value.replace('\n', " "))
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "Untitled entry".into());
        ensure!(
            title.len() <= 16 * 1024,
            "Article title exceeds the 16 KiB limit"
        );
        ensure!(
            body.lines().count() <= 100_000,
            "Article exceeds the logical line limit"
        );
        let mut article = Article {
            id: entry.id,
            title,
            url,
            links,
            body,
            images,
            image_spans,
            published: entry
                .published
                .or(entry.updated)
                .map(|date| date.to_rfc3339()),
            read: false,
            summary_only: content.is_none(),
            body_loaded: true,
        };
        article.recover_linked_images();
        let size = article.body.len()
            + article.title.len()
            + article.id.len()
            + article.url.len()
            + article.links.iter().map(String::len).sum::<usize>()
            + article.image_spans.len() * 24
            + article
                .images
                .iter()
                .map(|image| image.url.len() + image.alt.len())
                .sum::<usize>();
        ensure!(
            size <= MAX_ARTICLE_BYTES,
            "Normalized article exceeds the 2 MiB limit"
        );
        normalized_bytes += size;
        ensure!(
            normalized_bytes <= MAX_FEED_BYTES,
            "Normalized feed exceeds the 8 MiB limit"
        );
        entries.push(article);
    }
    Ok(Feed {
        id: source.into(),
        title,
        section: None,
        entries,
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_sample(bytes: &[u8]) -> Feed {
        parse(
            bytes,
            "https://example.org/feed",
            &Url::parse("https://example.org/feed").unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn atom_full_html_and_xhtml_and_plain_text() {
        for bytes in [
            include_bytes!("../fixtures/atom/systems-notebook.xml").as_slice(),
            include_bytes!("../fixtures/atom/small-web.xml").as_slice(),
            include_bytes!("../fixtures/atom/campus-bulletin.xml").as_slice(),
        ] {
            let feed = parse_sample(bytes);
            assert!(!feed.entries.is_empty());
            assert!(
                feed.entries
                    .iter()
                    .all(|entry| !entry.body.is_empty() && !entry.read)
            );
            assert!(feed.entries.iter().any(|entry| !entry.summary_only));
            assert!(!feed.entries[0].body.contains("<p>"));
        }
    }

    #[test]
    fn html_prose_is_not_hard_wrapped_but_structural_breaks_are_preserved() {
        let prose = "A long paragraph with inline text and Unicode 日本語. ".repeat(30);
        let code = format!("    {}\n    second line", "code ".repeat(35));
        let (body, links) = html(
            &format!(
                "<p>{prose}<a href='/more'>Read more</a></p>\n\
                 <p>Another\n paragraph<br>Explicit break</p>\
                 <ul><li>First item</li><li>Second item</li></ul>\
                 <pre>{code}</pre>"
            ),
            &Url::parse("https://example.org/story").unwrap(),
        )
        .unwrap();
        assert!(
            body.starts_with(&format!("{prose}Read more[1]\n\n")),
            "{body}"
        );
        assert!(body.contains("Another paragraph\nExplicit break"), "{body}");
        assert!(body.contains("* First item\n* Second item"), "{body}");
        assert!(body.contains(&code), "{body}");
        assert_eq!(links, ["https://example.org/more"]);
    }

    #[test]
    fn feed_html_content_and_summaries_keep_whole_paragraphs() {
        let prose = "Scientific tool use for complex life sciences research. ".repeat(30);
        for content in [
            format!("<description><![CDATA[<p>{prose}</p>]]></description>"),
            format!("<content:encoded><![CDATA[<p>{prose}</p>]]></content:encoded>"),
        ] {
            let rss = format!(
                "<rss version='2.0' xmlns:content='http://purl.org/rss/1.0/modules/content/'>\
                 <channel><title>News</title><item><guid>one</guid>{content}</item></channel></rss>"
            );
            let feed = parse_sample(rss.as_bytes());
            assert_eq!(feed.entries[0].body, prose.trim_end());
        }
    }

    #[test]
    fn plain_text_keeps_its_original_line_breaks_and_indentation() {
        let feed = parse_sample(
            br#"<feed xmlns="http://www.w3.org/2005/Atom">
            <title>Notes</title><id>feed</id><updated>2026-10-30T00:00:00Z</updated>
            <entry><id>one</id><title>Note</title><updated>2026-10-30T00:00:00Z</updated>
            <content type="text">First line
    indented line

Second paragraph</content></entry></feed>"#,
        );
        assert_eq!(
            feed.entries[0].body,
            "First line\n    indented line\n\nSecond paragraph"
        );
    }

    #[test]
    fn rss_summaries_safe_links_and_stable_missing_guid() {
        let rss = br#"<rss version="2.0"><channel><title>News</title><link>https://example.org</link><description>News</description><item><title>Story</title><link>/story</link><description><![CDATA[<p>Hello <a href="/more">more</a> &amp; world.</p><script>evil()</script>]]></description></item></channel></rss>"#;
        let feed = parse_sample(rss);
        let article = &feed.entries[0];
        assert_eq!(article.url, "https://example.org/story");
        assert!(article.body.contains("Hello") && !article.body.contains("evil()"));
        assert!(
            article
                .links
                .contains(&"https://example.org/more".to_owned())
        );
        assert!(article.summary_only);
        assert_eq!(article.id, parse_sample(rss).entries[0].id);
        assert!(
            parse_sample(include_bytes!("../fixtures/atom/empty-feed.xml"))
                .entries
                .is_empty()
        );
        assert!(
            parse(
                b"not a feed",
                "https://example.org",
                &Url::parse("https://example.org").unwrap()
            )
            .is_err()
        );
    }

    #[test]
    fn reads_local_feeds_and_rejects_missing_invalid_large_and_nonregular_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("feed with spaces.xml");
        let url = Url::from_file_path(&path).unwrap().to_string();
        let client = client().unwrap();
        assert!(fetch(&client, &url).is_err());
        fs::write(
            &path,
            include_bytes!("../fixtures/atom/systems-notebook.xml"),
        )
        .unwrap();
        let feed = fetch(&client, &url).unwrap();
        assert_eq!(feed.id, url);
        assert_eq!(feed.entries.len(), 20);
        assert!(feed.entries.iter().any(|entry| !entry.body.is_empty()));
        fs::write(&path, "not a feed").unwrap();
        assert!(fetch(&client, &url).is_err());
        File::create(&path)
            .unwrap()
            .set_len(MAX_RESPONSE_BYTES + 1)
            .unwrap();
        assert!(format!("{:#}", fetch(&client, &url).unwrap_err()).contains("4 MiB"));
        let directory = Url::from_directory_path(dir.path()).unwrap();
        assert!(
            format!("{:#}", fetch(&client, directory.as_str()).unwrap_err())
                .contains("regular file")
        );
        assert!(fetch(&client, "file://remote.example/tmp/feed.xml").is_err());
    }

    #[test]
    fn file_diagnostics_explain_the_problem_and_include_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not a feed.xml");
        let url = Url::from_file_path(&path).unwrap();
        let client = client().unwrap();
        let missing = format!("{:#}", fetch(&client, url.as_str()).unwrap_err());
        assert!(
            missing.contains("File not found") && missing.contains(&path.display().to_string())
        );
        let permission = format!(
            "{:#}",
            local_error(&path, io::Error::from(io::ErrorKind::PermissionDenied))
        );
        assert!(
            permission.contains("Permission denied") && permission.contains("parent-directory")
        );
        fs::write(&path, "   \n").unwrap();
        assert!(
            format!("{:#}", fetch(&client, url.as_str()).unwrap_err()).contains("Feed is empty")
        );
        fs::write(&path, "<html><body>An article, not a feed</body></html>").unwrap();
        let invalid = format!("{:#}", fetch(&client, url.as_str()).unwrap_err());
        assert!(
            invalid.contains("Not a valid RSS/Atom feed") && invalid.contains("subscription list")
        );
    }

    #[test]
    fn local_feed_content_does_not_read_other_local_resources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("feed.xml");
        fs::write(&path, br#"<rss version="2.0"><channel><title>Local</title><item><guid>one</guid><link>https://example.org/story</link><description><![CDATA[<p>Hello <a href="file:///etc/passwd">private</a><a href="https://example.org/next">next</a><img src="file:///etc/passwd"/></p>]]></description></item></channel></rss>"#).unwrap();
        let source = Url::from_file_path(&path).unwrap();
        let feed = fetch(&client().unwrap(), source.as_str()).unwrap();
        let entry = &feed.entries[0];
        assert!(entry.body.contains("Hello"));
        assert!(!entry.body.contains("file://"));
        assert!(entry.links.iter().all(|link| link.starts_with("https://")));
        assert!(entry.links.contains(&"https://example.org/next".to_owned()));
    }

    fn server(response: Vec<u8>) -> (String, std::thread::JoinHandle<()>) {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/feed", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let _ = stream.read(&mut [0; 8192]);
            let _ = stream.write_all(&response);
        });
        (url, worker)
    }

    #[test]
    fn http_status_limits_redirects_and_truncated_responses() {
        let client = client().unwrap();
        let too_large = vec![b'x'; MAX_RESPONSE_BYTES as usize + 1];
        for response in [
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                MAX_RESPONSE_BYTES + 1
            )
            .into_bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nx".to_vec(),
            b"HTTP/1.1 302 Found\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\n\r\n"
                .to_vec(),
            [
                b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(),
                &too_large,
            ]
            .concat(),
        ] {
            let (url, worker) = server(response);
            assert!(fetch(&client, &url).is_err());
            worker.join().unwrap();
        }
    }

    #[test]
    fn http_timeout_is_an_error() {
        use std::{io::Read, net::TcpListener, thread};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let _ = stream.read(&mut [0; 8192]);
            thread::sleep(Duration::from_millis(150));
        });
        let client = Client::builder()
            .timeout(Duration::from_millis(50))
            .build()
            .unwrap();
        assert!(fetch(&client, &format!("http://{address}/")).is_err());
        worker.join().unwrap();
    }

    #[test]
    fn image_metadata_preserves_order_alt_text_and_safe_media_attachments() {
        let feed = parse_sample(
            br#"<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/">
        <channel><title>Images</title><item><guid>one</guid><link>https://example.org/story</link>
        <description><![CDATA[<p>Before<img src="/first.png" alt="First picture"/>
        <img src="/second.jpg" alt="Second"/><img src="/first.png" alt="Duplicate"/>
        <img src="file:///etc/passwd" alt="Private"/><img src="data:image/png,x"/>
        <img src="https://user:secret@example.org/private.png"/></p>]]></description>
        <enclosure url="https://example.org/attachment.webp" type="image/webp" length="100"/>
        <media:content url="https://example.org/media.png" type="image/png"/>
        <media:thumbnail url="https://example.org/thumb.jpg"/>
        </item></channel></rss>"#,
        );
        let images = &feed.entries[0].images;
        assert_eq!(
            images
                .iter()
                .map(|image| image.url.as_str())
                .collect::<Vec<_>>(),
            [
                "https://example.org/first.png",
                "https://example.org/second.jpg",
                "https://example.org/attachment.webp",
                "https://example.org/media.png",
                "https://example.org/thumb.jpg",
            ]
        );
        assert_eq!(images[0].alt, "First picture");
        assert!(feed.entries[0].body.contains("Before"));
        let cached = serde_json::to_string(&feed.entries[0]).unwrap();
        let restored: Article = serde_json::from_str(&cached).unwrap();
        assert_eq!(restored.images, *images);
    }

    #[test]
    fn photo_hyperlinks_are_embedded_at_their_structural_positions() {
        let feed = parse_sample(br#"<rss version="2.0"><channel><title>Photos</title><item><guid>one</guid>
            <description><![CDATA[<p>Before</p><p>[photo] <a href="https://pbs.twimg.com/media/first.jpg">https://pbs.twimg.com/media/first.jpg</a></p>
            <p>Between</p><p>[photo] <a href="https://pbs.twimg.com/media/second.jpg">Second photo</a></p><p>After</p>
            <p><a href="https://example.org/story">Ordinary article</a></p>]]></description></item></channel></rss>"#);
        let article = &feed.entries[0];
        assert_eq!(article.images.len(), 2);
        assert_eq!(article.image_spans.len(), 2);
        let spans = article.inline_images();
        assert_eq!(
            &article.body[spans[0].start..spans[0].end],
            "[photo] https://pbs.twimg.com/media/first.jpg[1]"
        );
        assert!(article.body[spans[0].end..spans[1].start].contains("Between"));
        assert!(article.body[spans[1].start..spans[1].end].contains("Second photo"));
        assert!(article.body[spans[1].end..].contains("After"));
    }

    #[test]
    fn image_metadata_is_bounded_and_old_cache_payloads_default_to_no_images() {
        let tags = (0..100)
            .map(|index| format!("<img src='/image-{index}.png' alt='Photo'/>"))
            .collect::<String>();
        let feed = parse_sample(format!("<rss version='2.0'><channel><title>Images</title><item><guid>one</guid><description><![CDATA[{tags}]]></description></item></channel></rss>").as_bytes());
        assert_eq!(feed.entries[0].images.len(), 64);
        let mut payload = serde_json::to_value(&feed.entries[0]).unwrap();
        payload.as_object_mut().unwrap().remove("images");
        assert!(
            serde_json::from_value::<Article>(payload)
                .unwrap()
                .images
                .is_empty()
        );
    }

    #[test]
    fn xml_base_ancestry_is_kept_for_summaries_inherited_content_and_xhtml() {
        for field in [
            "<summary type='html' xml:base='assets/'>&lt;a href='notes.html'&gt;Notes&lt;/a&gt;</summary>",
            "<content type='html'>&lt;a href='assets/notes.html'&gt;Notes&lt;/a&gt;</content>",
            "<content type='xhtml' xml:base='assets/'><div xmlns='http://www.w3.org/1999/xhtml' xml:base='nested/'><a href='../notes.html'>Notes</a></div></content>",
        ] {
            let xml = format!(
                "<feed xmlns='http://www.w3.org/2005/Atom' xml:base='https://example.test/root/'><id>feed</id><title>News</title><entry xml:base='posts/'><id>one</id><title>Entry</title><link href='https://publisher.test/article'/>{field}</entry></feed>"
            );
            let parsed = parse_sample(xml.as_bytes());
            assert!(
                parsed.entries[0]
                    .links
                    .iter()
                    .any(|url| url == "https://example.test/root/posts/assets/notes.html"),
                "{field}: {:?}",
                parsed.entries[0].links
            );
        }
    }

    #[test]
    fn url_labels_do_not_generate_fake_references_and_literals_stay_intact() {
        let (body, links) = html("<p><a href='https://example.test/about'>https://example.test/about</a>, <em>https://example.test/literal</em>.</p><p>[1]: javascript:alert(1)</p>", &Url::parse("https://example.test/story").unwrap()).unwrap();
        assert!(body.contains("https://example.test/about[1]"));
        assert!(body.contains("[1]: javascript:alert(1)"));
        assert_eq!(
            links,
            ["https://example.test/about", "https://example.test/literal"]
        );
    }

    #[test]
    fn normalized_article_and_aggregate_feed_limits_are_enforced() {
        let source = "https://example.test/feed";
        let base = Url::parse(source).unwrap();
        let oversized = format!(
            "<rss version='2.0'><channel><title>News</title><item><guid>one</guid><description>{}</description></item></channel></rss>",
            "x".repeat(MAX_ARTICLE_BYTES + 1)
        );
        assert!(
            format!(
                "{:#}",
                parse(oversized.as_bytes(), source, &base).unwrap_err()
            )
            .contains("2 MiB")
        );
        let content_base = format!("https://example.test/{}/", "p".repeat(1600));
        let anchors = (0..1200)
            .map(|n| format!("&lt;a href='{n}'&gt;item&lt;/a&gt; "))
            .collect::<String>();
        let entries = (0..6).map(|n|format!("<entry><id>{n}</id><title>Entry</title><content type='html' xml:base='{content_base}'>{anchors}</content></entry>")).collect::<String>();
        let xml = format!(
            "<feed xmlns='http://www.w3.org/2005/Atom'><id>feed</id><title>News</title>{entries}</feed>"
        );
        assert!(xml.len() < MAX_RESPONSE_BYTES as usize);
        let error = format!("{:#}", parse(xml.as_bytes(), source, &base).unwrap_err());
        assert!(
            error.contains("Normalized feed exceeds the 8 MiB limit"),
            "{error}"
        );
    }

    #[test]
    fn live_fixtures_keep_matching_original_deduplicated_plain_and_image_links() {
        let notebook = parse_sample(include_bytes!("../fixtures/atom/systems-notebook.xml"));
        let article = &notebook.entries[0];
        assert_eq!(article.links.first(), Some(&article.url));
        assert!(article.body.contains("about this notebook[2]"));
        assert!(article.body.contains("notebook overview[2]"));
        assert_eq!(
            article.links.len(),
            article
                .links
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
        );
        let video = parse_sample(include_bytes!("../fixtures/atom/workshop-video.xml"));
        assert!(
            video.entries[0]
                .links
                .iter()
                .any(|url| url.contains("workshop-notes.example.test"))
        );
        assert!(
            video.entries[0]
                .links
                .iter()
                .any(|url| url.ends_with(".mp4"))
        );
        let letter = parse_sample(include_bytes!("../fixtures/atom/small-web.xml"));
        assert!(letter.entries.iter().any(|entry| {
            entry
                .links
                .iter()
                .any(|url| url.ends_with("garden-plan.png"))
        }));
    }

    #[test]
    fn controls_and_unsafe_links_are_removed() {
        assert_eq!(clean_text("a\x1b\x07\u{009b}\u{202e}b\n\tc"), "ab\n\tc");
        let (body, links) = html(
            "<p>Read <a href='/x'>this</a></p><a href='javascript:evil()'>bad</a>",
            &Url::parse("https://example.org/a").unwrap(),
        )
        .unwrap();
        assert!(
            !body.contains("javascript:") && links.iter().all(|link| !link.contains("javascript:"))
        );
        assert!(
            links.contains(&"https://example.org/x".to_string()),
            "body={body:?}, links={links:?}"
        );
    }
}
