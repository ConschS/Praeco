//! Feed-provided content, shared by the live library and offline demo.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct Feed {
    pub id: String,
    pub title: String,
    pub section: Option<String>,
    pub entries: Vec<Article>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Feed {
    pub fn unread(&self) -> usize {
        self.entries.iter().filter(|entry| !entry.read).count()
    }
}

/// Feed-provided resource only; never inferred by scraping an article page.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct ArticleImage {
    pub url: String,
    pub alt: String,
}

/// Byte range of an image placeholder in the normalized body.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct ImageSpan {
    pub start: usize,
    pub end: usize,
    pub image: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Article {
    pub id: String,
    pub title: String,
    pub url: String,
    /// Ordered, deduplicated article/content/attachment URLs; body references use [n].
    #[serde(default)]
    pub links: Vec<String>,
    pub body: String,
    /// List snapshots omit heavy content; hydrate only when an article is opened.
    #[serde(skip, default = "body_is_loaded")]
    pub body_loaded: bool,
    /// Source order, deduplicated by URL. Old cached payloads remain readable.
    #[serde(default)]
    pub images: Vec<ArticleImage>,
    #[serde(default)]
    pub image_spans: Vec<ImageSpan>,
    pub published: Option<String>,
    pub read: bool,
    pub summary_only: bool,
}

/// Only explicit direct-image URLs, never ordinary article links or page scraping.
pub fn direct_image_url(value: &str) -> bool {
    let Ok(url) = crate::subscriptions::http_url(value) else {
        return false;
    };
    let supported = |format: &str| {
        matches!(
            format.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "gif" | "webp"
        )
    };
    url.path().rsplit('.').next().is_some_and(supported)
        || url
            .query_pairs()
            .any(|(key, value)| key == "format" && supported(&value))
}

fn photo_label(body: &str, start: usize) -> (usize, &'static str) {
    for (label, alt) in [
        ("[photo] ", "Photo"),
        ("[image] ", "Image"),
        ("[video] ", "Video thumbnail"),
    ] {
        if body[..start].ends_with(label) {
            return (start - label.len(), alt);
        }
    }
    (start, "Linked image")
}

impl Article {
    /// Feeds may supply `<a href="photo.jpg">` instead of `<img>`. Upgrade older
    /// normalized caches in memory on open, without mutating their stored body.
    pub fn recover_linked_images(&mut self) {
        self.image_spans = self.inline_images();
        self.repair_cached_image_wrappers();
        for span in &mut self.image_spans {
            let (start, alt) = photo_label(&self.body, span.start);
            span.start = start;
            if alt != "Linked image" && self.images[span.image].alt == "Linked image" {
                self.images[span.image].alt = alt.into();
            }
        }
        for (reference, url) in self.links.iter().enumerate().take(4096) {
            if url.len() > 8192 || !direct_image_url(url) {
                continue;
            }
            let markers = [
                format!("[{url}][{}]", reference + 1),
                format!("{url}[{}]", reference + 1),
            ];
            // Resource URLs in the registry alone aren't additional photos
            // (e.g. an img src inside a link to its full-resolution variant).
            if !markers.iter().any(|marker| self.body.contains(marker)) {
                continue;
            }
            let image = match self.images.iter().position(|image| image.url == *url) {
                Some(index) => index,
                None if self.images.len() < 64 => {
                    self.images.push(ArticleImage {
                        url: url.clone(),
                        alt: "Linked image".into(),
                    });
                    self.images.len() - 1
                }
                None => continue,
            };
            // New HTML imports already know the anchor's exact structural range.
            if self.image_spans.iter().any(|span| span.image == image) {
                continue;
            }
            for marker in markers {
                for (offset, text) in self.body.match_indices(&marker).take(256) {
                    if self.image_spans.len() >= 256 {
                        break;
                    }
                    let (start, alt) = photo_label(&self.body, offset);
                    self.images[image].alt = alt.into();
                    self.image_spans.push(ImageSpan {
                        start,
                        end: offset + text.len(),
                        image,
                    });
                }
            }
        }
        self.image_spans = self.inline_images();
    }

    /// Older imports split linked figures into the real img, source-less icons,
    /// and the closing link reference. Repair only that exact structural shape;
    /// ordinary repeated photos and distinct adjacent images must remain intact.
    fn repair_cached_image_wrappers(&mut self) {
        let mut spans: Vec<ImageSpan> = Vec::new();
        let mut redundant = vec![false; self.images.len()];
        let mut cursor = 0;
        while cursor < self.image_spans.len() {
            let first = &self.image_spans[cursor];
            if let [icons, reference, ..] = &self.image_spans[cursor + 1..]
                && icons.image == reference.image
                && self.images[icons.image].alt == "Linked image"
                && self.body[first.end..icons.start].trim().is_empty()
                && self.body[icons.end..reference.start].trim().is_empty()
                && !self.body[icons.start..icons.end].is_empty()
                && self.body[icons.start..icons.end]
                    .replace("[Image: ]", "")
                    .is_empty()
                && self
                    .links
                    .iter()
                    .position(|url| *url == self.images[icons.image].url)
                    .is_some_and(|index| {
                        self.body[reference.start..reference.end] == format!("[{}]", index + 1)
                    })
            {
                spans.push(ImageSpan {
                    start: first.start,
                    end: reference.end,
                    image: first.image,
                });
                if first.image != icons.image {
                    redundant[icons.image] = true;
                }
                cursor += 3;
            } else {
                spans.push(first.clone());
                cursor += 1;
            }
        }
        for span in &spans {
            redundant[span.image] = false;
        }
        let mut remap = vec![0; self.images.len()];
        let mut index = 0;
        let mut old = 0;
        self.images.retain(|_| {
            let keep = !redundant[old];
            remap[old] = index;
            index += usize::from(keep);
            old += 1;
            keep
        });
        for span in &mut spans {
            span.image = remap[span.image];
        }
        self.image_spans = spans;
    }

    /// New imports have exact structural spans. Recover ordinary placeholders in
    /// gallery-era caches too, so an upgrade doesn't require re-fetching every feed.
    pub fn inline_images(&self) -> Vec<ImageSpan> {
        let mut spans = self.image_spans.clone();
        if spans.is_empty() {
            for (image, resource) in self.images.iter().enumerate().take(64) {
                if let Some(reference) = self.links.iter().position(|url| url == &resource.url) {
                    let marker = format!("[Image: {}] [{}]", resource.alt, reference + 1);
                    spans.extend(self.body.match_indices(&marker).take(256).map(
                        |(start, text)| ImageSpan {
                            start,
                            end: start + text.len(),
                            image,
                        },
                    ));
                }
            }
        }
        spans.sort_by_key(|span| span.start);
        let mut end = 0;
        spans
            .into_iter()
            .filter(|span| {
                let valid = span.image < self.images.len()
                    && span.start >= end
                    && span.end > span.start
                    && self.body.is_char_boundary(span.start)
                    && self.body.is_char_boundary(span.end);
                if valid {
                    end = span.end;
                }
                valid
            })
            .take(256)
            .collect()
    }
}

fn body_is_loaded() -> bool {
    true
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
