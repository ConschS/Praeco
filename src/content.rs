//! Bounded semantic HTML extraction and a shared, validated URL registry.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use anyhow::{Result, ensure};
use html2text::render::{TaggedLine, TextDecorator};
use url::Url;

use crate::{
    model::{ArticleImage, ImageSpan, direct_image_url},
    subscriptions::http_url,
    web::clean_text,
};

pub const MAX_ARTICLE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_FEED_BYTES: usize = 8 * 1024 * 1024;
const MAX_LINKS: usize = 4096;
const MAX_URL_BYTES: usize = 8192;
// html2text drops image-only links when every img has an empty alt, even
// with ShowAlways. A non-whitespace sentinel keeps those nodes alive until
// the decorator can replace it with the original empty alt.
const EMPTY_IMAGE_ALT: &str = "\u{2060}";

#[derive(Default)]
pub struct Links {
    pub urls: Vec<String>,
    pub images: Vec<ArticleImage>,
    pub image_spans: Vec<ImageSpan>,
    indices: HashMap<String, usize>,
    overflow: bool,
    bytes: usize,
    image_anchor: usize,
}

impl Links {
    pub fn add(&mut self, base: &Url, value: &str) -> Option<usize> {
        if value.trim().is_empty() {
            return None;
        }
        let url = base.join(value.trim()).ok()?;
        http_url(url.as_str()).ok()?;
        if let Some(index) = self.indices.get(url.as_str()) {
            return Some(*index);
        }
        if self.urls.len() >= MAX_LINKS
            || url.as_str().len() > MAX_URL_BYTES
            || self.bytes + url.as_str().len() > MAX_ARTICLE_BYTES
        {
            self.overflow = true;
            return None;
        }
        self.bytes += url.as_str().len();
        let index = self.urls.len() + 1;
        self.indices.insert(url.to_string(), index);
        self.urls.push(url.to_string());
        Some(index)
    }

    pub fn add_image(&mut self, base: &Url, value: &str, alt: &str) -> Option<usize> {
        if let Some(index) = self.add(base, value) {
            let url = &self.urls[index - 1];
            if let Some(index) = self.images.iter().position(|image| &image.url == url) {
                return Some(index);
            }
            if self.images.len() < 64 {
                self.images.push(ArticleImage {
                    url: url.clone(),
                    alt: clean_text(alt)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                });
                return Some(self.images.len() - 1);
            }
        }
        None
    }

    pub fn extract(&mut self, text: &str, base: &Url) {
        let mut rest = text;
        while let Some(start) = rest
            .find("http://")
            .into_iter()
            .chain(rest.find("https://"))
            .min()
        {
            rest = &rest[start..];
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '\"' | '\''))
                .unwrap_or(rest.len());
            let mut value = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            while value.ends_with(')') && value.matches(')').count() > value.matches('(').count() {
                value = &value[..value.len() - 1];
            }
            self.add(base, value);
            rest = &rest[end..];
        }
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.overflow, "Article exceeds the URL count/size limit");
        Ok(())
    }
}

pub type SharedLinks = Rc<RefCell<Links>>;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Annotation {
    #[default]
    Literal,
    Structural,
    Image(usize),
    ImageLink {
        image: usize,
        anchor: usize,
    },
}

#[derive(Clone)]
struct Decorator {
    links: SharedLinks,
    base: Url,
    anchors: Vec<(Option<usize>, Option<Annotation>)>,
    image_link: Option<Annotation>,
}

impl TextDecorator for Decorator {
    type Annotation = Annotation;
    fn decorate_link_start(&mut self, url: &str) -> (String, Annotation) {
        let reference = self.links.borrow_mut().add(&self.base, url);
        self.anchors.push((reference, self.image_link));
        let image = if direct_image_url(url) {
            self.links
                .borrow_mut()
                .add_image(&self.base, url, "Linked image")
        } else {
            None
        };
        self.image_link = image.map(|image| {
            let mut links = self.links.borrow_mut();
            links.image_anchor += 1;
            Annotation::ImageLink {
                image,
                anchor: links.image_anchor,
            }
        });
        (
            String::new(),
            self.image_link.unwrap_or(Annotation::Structural),
        )
    }
    fn decorate_link_end(&mut self) -> String {
        let Some((reference, previous)) = self.anchors.pop() else {
            return String::new();
        };
        self.image_link = previous;
        reference.map_or_else(String::new, |index| format!("[{index}]"))
    }
    fn decorate_image(&mut self, src: &str, title: &str) -> (String, Annotation) {
        let title = if title == EMPTY_IMAGE_ALT { "" } else { title };
        // An image inside a direct-image link is one photo, not a second
        // attachment. The outer annotation covers the entire linked figure.
        let image = if let Some(Annotation::ImageLink { image, .. }) = self.image_link {
            Some(image)
        } else {
            self.links.borrow_mut().add_image(&self.base, src, title)
        };
        let reference = self
            .links
            .borrow_mut()
            .add(&self.base, src)
            .map_or_else(String::new, |index| format!(" [{index}]"));
        (
            format!("[Image: {title}]{reference}"),
            image.map_or(Annotation::Structural, Annotation::Image),
        )
    }
    fn decorate_em_start(&self) -> (String, Annotation) {
        (String::new(), Annotation::Literal)
    }
    fn decorate_em_end(&self) -> String {
        String::new()
    }
    fn decorate_strong_start(&self) -> (String, Annotation) {
        (String::new(), Annotation::Literal)
    }
    fn decorate_strong_end(&self) -> String {
        String::new()
    }
    fn decorate_strikeout_start(&self) -> (String, Annotation) {
        (String::new(), Annotation::Literal)
    }
    fn decorate_strikeout_end(&self) -> String {
        String::new()
    }
    fn decorate_code_start(&self) -> (String, Annotation) {
        (String::new(), Annotation::Literal)
    }
    fn decorate_code_end(&self) -> String {
        String::new()
    }
    fn decorate_preformat_first(&self) -> Annotation {
        Annotation::Literal
    }
    fn decorate_preformat_cont(&self) -> Annotation {
        Annotation::Literal
    }
    fn header_prefix(&self, _: usize) -> String {
        "## ".into()
    }
    fn quote_prefix(&self) -> String {
        "> ".into()
    }
    fn unordered_item_prefix(&self) -> String {
        "* ".into()
    }
    fn ordered_item_prefix(&self, index: i64) -> String {
        format!("{index}. ")
    }
    fn make_subblock_decorator(&self) -> Self {
        Self {
            anchors: Vec::new(),
            ..self.clone()
        }
    }
    fn finalise(&mut self, _: Vec<String>) -> Vec<TaggedLine<Annotation>> {
        Vec::new()
    }
}

pub fn html(input: &str, base: &Url, links: SharedLinks) -> Result<String> {
    ensure!(
        input.len() <= crate::web::MAX_RESPONSE_BYTES as usize
            && input.bytes().filter(|&c| c == b'\n').count() <= 100_000,
        "HTML exceeds input/line limits"
    );
    let config = html2text::config::with_decorator(Decorator {
        links: links.clone(),
        base: base.clone(),
        anchors: Vec::new(),
        image_link: None,
    })
    .raw_mode(true) // Tables become linear cells, never padded grids.
    .empty_img_mode(html2text::config::ImageRenderMode::ShowAlways)
    .link_footnotes(false)
    .allow_width_overflow();
    let dom = config.parse_html(input.as_bytes())?;
    let mut pending = vec![(dom.document.clone(), base.clone(), 0)];
    let mut nodes = 0;
    while let Some((node, inherited, depth)) = pending.pop() {
        nodes += 1;
        ensure!(
            depth <= 64 && nodes <= 100_000,
            "HTML exceeds nesting/node limits"
        );
        let mut effective = inherited;
        if let html2text::Element { name, attrs, .. } = &node.data {
            if let Some(value) = attrs.borrow().iter().find(|attr| {
                attr.name.local.as_ref() == "xml:base"
                    || (attr.name.local.as_ref() == "base"
                        && attr.name.prefix.as_deref() == Some("xml"))
            }) {
                effective = effective.join(value.value.as_ref())?;
            }
            attrs.borrow_mut().retain_mut(|attr| {
                if matches!(attr.name.local.as_ref(), "href" | "src") {
                    if attr.value.trim().is_empty() {
                        return false;
                    }
                    let Ok(url) = effective.join(attr.value.as_ref()) else {
                        return false;
                    };
                    if http_url(url.as_str()).is_err() {
                        return false;
                    }
                    attr.value = url.as_str().into();
                }
                true
            });
            if name.local.as_ref() == "img" {
                let mut attrs = attrs.borrow_mut();
                if !attrs
                    .iter()
                    .any(|attr| attr.name.local.as_ref() == "alt" && !attr.value.trim().is_empty())
                    && let Some(mut alt) = attrs
                        .iter()
                        .find(|attr| attr.name.local.as_ref() == "src")
                        .cloned()
                {
                    attrs.retain(|attr| attr.name.local.as_ref() != "alt");
                    alt.name.local = "alt".into();
                    alt.value = EMPTY_IMAGE_ALT.into();
                    attrs.push(alt);
                }
            }
        }
        pending.extend(
            node.children
                .borrow()
                .iter()
                .cloned()
                .map(|child| (child, effective.clone(), depth + 1)),
        );
    }
    // Raw mode has no width-based table padding. A finite upper width keeps
    // semantic blocks intact; DOM/input limits bound work before rendering.
    let rendered = config.render_to_lines(
        config.dom_to_render_tree(&dom)?,
        input.len().saturating_mul(2).max(120),
    )?;
    let mut body = String::new();
    let mut previous_annotation = None;
    for line in rendered {
        let mut literal = String::new();
        for piece in line.tagged_strings() {
            ensure!(
                body.len() + piece.s.len() < MAX_ARTICLE_BYTES,
                "Normalized article exceeds the 2 MiB limit"
            );
            let start = body.len();
            body.push_str(&clean_text(&piece.s));
            // Prefer the outer linked figure to its nested img annotation.
            // A unique anchor ID lets its pieces span block/newline boundaries
            // without collapsing separate occurrences of the same photo.
            let annotation = piece
                .tag
                .iter()
                .find(|tag| matches!(tag, Annotation::ImageLink { .. }))
                .or_else(|| {
                    piece
                        .tag
                        .iter()
                        .rev()
                        .find(|tag| matches!(tag, Annotation::Image(_)))
                })
                .copied();
            if let Some(tag) = annotation {
                let image = match tag {
                    Annotation::Image(image) | Annotation::ImageLink { image, .. } => image,
                    _ => unreachable!(),
                };
                let mut registry = links.borrow_mut();
                if let Some(previous) = registry.image_spans.last_mut()
                    && previous.image == image
                    && previous_annotation == Some(tag)
                    && (previous.end == start
                        || (matches!(tag, Annotation::ImageLink { .. })
                            && body[previous.end..start].trim().is_empty()))
                {
                    previous.end = body.len();
                } else if registry.image_spans.len() < 256 {
                    registry.image_spans.push(ImageSpan {
                        start,
                        end: body.len(),
                        image,
                    });
                }
                previous_annotation = Some(tag);
            }
            if piece.tag.iter().any(|tag| *tag != Annotation::Literal) {
                links.borrow_mut().extract(&literal, base);
                literal.clear();
            } else {
                literal.push_str(&piece.s);
            }
        }
        links.borrow_mut().extract(&literal, base);
        ensure!(
            body.len() < MAX_ARTICLE_BYTES,
            "Normalized article exceeds the 2 MiB limit"
        );
        body.push('\n');
    }
    body.truncate(body.trim_end().len());
    for span in &mut links.borrow_mut().image_spans {
        span.end = span.end.min(body.len());
    }
    links.borrow().check()?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_spans_are_structural_ordered_and_use_clean_body_byte_offsets() {
        let base = Url::parse("https://example.test/story").unwrap();
        let links = SharedLinks::default();
        let body = html("<p>日本語 before <img src='/first.png' alt='First'/> between <img src='/second.png' alt='Second'/> after <img src='/first.png' alt='First'/> end.</p><p>[Image: literal] [1]</p>", &base, links.clone()).unwrap();
        let links = links.borrow();
        assert_eq!(links.images.len(), 2);
        assert_eq!(links.image_spans.len(), 3);
        assert_eq!(
            links
                .image_spans
                .iter()
                .map(|span| span.image)
                .collect::<Vec<_>>(),
            [0, 1, 0]
        );
        for span in &links.image_spans {
            assert!(body[span.start..span.end].starts_with("[Image:"));
        }
        assert!(body[..links.image_spans[0].start].contains("日本語 before"));
        assert!(body[links.image_spans[0].end..links.image_spans[1].start].contains("between"));
        assert!(body[links.image_spans[2].end..].contains("end."));
    }

    #[test]
    fn linked_figures_are_one_photo_even_across_blocks_and_empty_icons() {
        let base = Url::parse("https://example.test/story").unwrap();
        let links = SharedLinks::default();
        let body = html("<p>Before</p><a href='/full.png'><div><img src='/sized.png'></div><div><svg><path d='M0 0'/></svg><svg><path d='M1 1'/></svg></div></a><p>After</p><a href='/full.png'>Another occurrence</a>", &base, links.clone()).unwrap();
        let registry = links.borrow();
        assert_eq!(registry.images.len(), 1);
        assert_eq!(registry.image_spans.len(), 2);
        let span = &registry.image_spans[0];
        assert!(body[span.start..span.end].contains("[Image:"));
        assert!(body[span.start..span.end].ends_with("[1]"));
        assert!(body[..span.start].contains("Before"));
        assert!(body[span.end..registry.image_spans[1].start].contains("After"));
        assert!(!body.contains(EMPTY_IMAGE_ALT));
    }

    #[test]
    fn images_without_alt_text_still_keep_their_resource_url() {
        let base = Url::parse("https://example.test/story").unwrap();
        let links = SharedLinks::default();
        html("<img src='/photo.png'>", &base, links.clone()).unwrap();
        assert_eq!(links.borrow().urls, ["https://example.test/photo.png"]);
        assert_eq!(links.borrow().images.len(), 1);
    }

    #[test]
    fn registry_rejects_unsafe_empty_and_excessive_urls() {
        let base = Url::parse("https://example.test/article").unwrap();
        let mut links = Links::default();
        for value in [
            "",
            " ",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://user:password@example.test/",
        ] {
            assert_eq!(links.add(&base, value), None);
        }
        assert!(links.urls.is_empty());
        assert_eq!(links.add(&base, "/first"), Some(1));
        assert_eq!(links.add(&base, "/first"), Some(1));
        for n in 0..MAX_LINKS {
            links.add(&base, &format!("/{n}"));
        }
        assert!(links.check().is_err());
        let mut links = Links::default();
        assert_eq!(
            links.add(&base, &format!("/{}", "x".repeat(MAX_URL_BYTES))),
            None
        );
        assert!(links.check().is_err());
    }

    #[test]
    fn pathological_nesting_and_line_counts_fail_before_rendering() {
        let base = Url::parse("https://example.test/").unwrap();
        let nested = format!(
            "{}text{}",
            "<blockquote>".repeat(70),
            "</blockquote>".repeat(70)
        );
        assert!(html(&nested, &base, SharedLinks::default()).is_err());
        let lines = format!("<pre>{}</pre>", "\n".repeat(100_001));
        assert!(html(&lines, &base, SharedLinks::default()).is_err());
    }
}
