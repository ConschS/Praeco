//! Preserve effective XML base URIs that feed-rs's text model does not retain.
use anyhow::{Result, ensure};
use quick_xml::{Reader, events::Event};
use url::Url;

#[derive(Clone)]
pub struct Base {
    pub url: Url,
    explicit: bool,
}
impl Base {
    pub fn content_url(&self, original: &str) -> Url {
        if self.explicit {
            self.url.clone()
        } else {
            Url::parse(original).unwrap_or_else(|_| self.url.clone())
        }
    }
}

pub struct EntryBases {
    pub content: Base,
    pub summary: Base,
    pub title: Base,
}

pub struct Bases {
    pub title: Base,
    pub entries: Vec<EntryBases>,
}

pub fn read(bytes: &[u8], source: &Url) -> Result<Bases> {
    let initial = Base {
        url: source.clone(),
        explicit: false,
    };
    let mut result = Bases {
        title: initial.clone(),
        entries: Vec::new(),
    };
    let mut stack = vec![initial];
    let mut entry_depth = None;
    let mut reader = Reader::from_reader(bytes);
    loop {
        let event = reader.read_event()?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let mut base = stack.last().unwrap().clone();
                for attr in element.attributes() {
                    let attr = attr?;
                    if attr.key.as_ref() == b"xml:base" {
                        base.url = base.url.join(&attr.decoded_and_normalized_value(
                            quick_xml::XmlVersion::Implicit1_0,
                            reader.decoder(),
                        )?)?;
                        base.explicit = true;
                    }
                }
                let name = element.local_name();
                let name = name.as_ref();
                let depth = stack.len();
                ensure!(depth <= 128, "Feed XML exceeds the nesting limit");
                if entry_depth.is_none() && matches!(name, b"entry" | b"item") {
                    ensure!(
                        result.entries.len() < 10_000,
                        "Feed exceeds the entry limit"
                    );
                    result.entries.push(EntryBases {
                        content: base.clone(),
                        summary: base.clone(),
                        title: base.clone(),
                    });
                    if !empty {
                        entry_depth = Some(depth);
                    }
                } else if entry_depth == Some(depth.saturating_sub(1)) {
                    let entry = result.entries.last_mut().unwrap();
                    match name {
                        b"content" | b"encoded" => entry.content = base.clone(),
                        b"summary" | b"description" => entry.summary = base.clone(),
                        b"title" => entry.title = base.clone(),
                        _ => {}
                    }
                } else if entry_depth.is_none() && name == b"title" {
                    result.title = base.clone();
                }
                if !empty {
                    stack.push(base);
                }
            }
            Event::End(_) => {
                if entry_depth == Some(stack.len() - 1) {
                    entry_depth = None;
                }
                stack.pop();
                ensure!(!stack.is_empty(), "Invalid XML base stack");
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(result)
}
