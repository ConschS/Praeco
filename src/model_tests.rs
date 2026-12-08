use crate::model::{Article, direct_image_url};

#[test]
fn direct_images_require_safe_http_urls_and_supported_image_formats() {
    for url in [
        "https://pbs.twimg.com/media/photo.jpg",
        "https://example.test/photo.JPG?name=large",
        "https://pbs.twimg.com/media/photo?format=jpg&name=orig",
        "https://example.test/photo.webp",
    ] {
        assert!(direct_image_url(url), "{url}");
    }
    for url in [
        "file:///tmp/private.jpg",
        "javascript:photo.jpg",
        "data:image/png,abc",
        "https://user:secret@example.test/photo.jpg",
        "https://example.test/photo.jpg.html",
        "https://example.test/story",
        "https://example.test/movie.mp4",
        "https://example.test/drawing.svg",
    ] {
        assert!(!direct_image_url(url), "{url}");
    }
}

#[test]
fn cached_linked_figures_collapse_triplets_without_refresh() {
    let body = "Before\n\n[Image: ] [2]\n[Image: ][Image: ]\n[1]\n\nAfter";
    let mut article: Article = serde_json::from_value(serde_json::json!({
        "id": "one", "title": "Cached figure", "url": "https://example.test/story",
        "links": ["https://example.test/full.png", "https://example.test/sized.png"],
        "body": body,
        "images": [
            {"url": "https://example.test/full.png", "alt": "Linked image"},
            {"url": "https://example.test/sized.png", "alt": ""}
        ],
        "image_spans": [
            {"start": 8, "end": 21, "image": 1},
            {"start": 22, "end": 40, "image": 0},
            {"start": 41, "end": 44, "image": 0}
        ],
        "published": null, "read": true, "summary_only": false,
    }))
    .unwrap();
    for _ in 0..2 {
        article.recover_linked_images();
        assert_eq!(article.body, body);
        assert_eq!(article.images.len(), 1);
        assert_eq!(article.image_spans.len(), 1);
        let span = &article.image_spans[0];
        assert_eq!(
            &body[span.start..span.end],
            "[Image: ] [2]\n[Image: ][Image: ]\n[1]"
        );
        assert_eq!(
            article.images[span.image].url,
            "https://example.test/sized.png"
        );
    }
}

#[test]
fn cached_photo_links_are_recovered_without_refresh_or_body_rewriting() {
    let first = "https://pbs.twimg.com/media/first.jpg";
    let second = "https://pbs.twimg.com/media/second.jpg";
    let body =
        format!("Before\n\n[photo] [{first}][1]\n\nBetween\n\n[photo] [{second}][2]\n\nAfter");
    let mut article: Article = serde_json::from_value(serde_json::json!({
        "id": "one", "title": "Cached photos", "url": "https://example.test/story",
        "links": [first, second, "https://example.test/story"], "body": body,
        "published": null, "read": true, "summary_only": false,
    }))
    .unwrap();
    article.recover_linked_images();
    assert_eq!(article.body, body);
    assert_eq!(article.images.len(), 2);
    assert_eq!(article.image_spans.len(), 2);
    for (index, span) in article.image_spans.iter().enumerate() {
        assert_eq!(span.image, index);
        assert!(article.body[span.start..span.end].starts_with("[photo] [https://"));
        assert_eq!(article.images[index].alt, "Photo");
    }
    let expected = article.image_spans.clone();
    article.recover_linked_images();
    assert_eq!(article.image_spans, expected);
    assert_eq!(article.images.len(), 2);
    assert!(article.read);
}
