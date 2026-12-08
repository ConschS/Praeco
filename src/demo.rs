//! Embedded fixture projection: no network, user configuration, or durable writes.
use crate::model::Feed;

pub fn data() -> Vec<Feed> {
    serde_json::from_str(include_str!("../fixtures/ui-library.json"))
        .expect("checked-in UI fixture must be valid; run scripts/generate-fixtures.py --check")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_matches_the_design_library() {
        let feeds = data();
        assert_eq!(feeds.len(), 40);
        assert_eq!(
            feeds.iter().map(|feed| feed.entries.len()).sum::<usize>(),
            261
        );
        assert_eq!(feeds.iter().map(Feed::unread).sum::<usize>(), 172);
        assert_eq!(
            feeds[..8]
                .iter()
                .map(|feed| feed.title.as_str())
                .collect::<Vec<_>>(),
            [
                "World Dispatch – News",
                "City Desk – News",
                "Systems Notebook – Blog",
                "Small Web Letters – Blog",
                "The Workshop – Video",
                "Campus Bulletin – Bulletin",
                "Research Field Notes – Blog",
                "A Quiet Source – Blog",
            ]
        );
        assert_eq!(feeds[0].section.as_deref(), Some("World"));
        assert_eq!(feeds[1].section.as_deref(), Some("World"));
        assert_eq!(feeds[4].section.as_deref(), Some("Tech"));
        assert!(feeds.iter().all(|feed| feed.entries.len() <= 15));
        assert!(feeds[2].entries.iter().any(|entry| entry.body.len() > 4000));
        assert_eq!(
            feeds.iter().filter(|feed| feed.entries.is_empty()).count(),
            5
        );
        assert!(feeds.last().unwrap().entries.is_empty());
        assert!(feeds.iter().all(|feed| feed.title.contains(" – ")));
        assert!(feeds.iter().any(|feed| feed.title.contains("音楽")));
        assert!(feeds.iter().any(|feed| feed.title.len() > 60));
        assert!(
            feeds
                .iter()
                .any(|feed| feed.unread() == 0 && !feed.entries.is_empty())
        );
        assert!(
            feeds
                .iter()
                .any(|feed| feed.unread() == feed.entries.len() && feed.unread() > 0)
        );
    }
}
