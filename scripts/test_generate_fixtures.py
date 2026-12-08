#!/usr/bin/env python3
"""Tests for the controlled fixture projection, not a production feed parser."""

import importlib.util
import json
from pathlib import Path
import unittest

SPEC = importlib.util.spec_from_file_location(
    "generate_fixtures", Path(__file__).with_name("generate-fixtures.py")
)
fixtures = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fixtures)


class LinkProjectionTests(unittest.TestCase):
    def test_original_relative_links_fragments_and_duplicates_share_numbers(self):
        links = fixtures.FixtureLinks("https://example.test/posts/one")
        renderer = fixtures.FixtureText(links)
        renderer.feed('<p><a href="/about">About</a>, '
                      '<a href="/about">again</a>, '
                      '<a href="#notes">notes</a>, '
                      '<a href="https://example.test/posts/one">original</a>.</p>')
        self.assertEqual(links.urls, [
            "https://example.test/posts/one", "https://example.test/about",
            "https://example.test/posts/one#notes",
        ])
        self.assertEqual(renderer.text(), "About[2], again[2], notes[3], original[1].")

    def test_xhtml_images_and_decoded_queries(self):
        links = fixtures.FixtureLinks("https://example.test/article")
        renderer = fixtures.FixtureText(links)
        renderer.feed('<xhtml:div><xhtml:a href="/search?a=1&amp;b=2">Café 雨</xhtml:a>'
                      '<xhtml:img src="/photo.png" alt="A garden" /></xhtml:div>')
        self.assertIn("Café 雨[2]", renderer.text())
        self.assertIn("[Image: A garden] [3]", renderer.text())
        self.assertEqual(links.urls[1:], [
            "https://example.test/search?a=1&b=2", "https://example.test/photo.png",
        ])

    def test_plain_urls_drop_sentence_punctuation_but_keep_balanced_parentheses(self):
        links = fixtures.FixtureLinks("https://example.test/article")
        links.extract("See https://example.test/guide. Then (https://example.test/topic_(a)). "
                      "Again https://example.test/guide!")
        self.assertEqual(links.urls[1:], [
            "https://example.test/guide", "https://example.test/topic_(a)",
        ])

    def test_unsafe_and_empty_references_are_not_listed(self):
        links = fixtures.FixtureLinks("https://example.test/article")
        renderer = fixtures.FixtureText(links)
        renderer.feed('<a href="javascript:alert(1)">unsafe</a> '
                      '<a href="data:text/html,hello">data</a> <a>empty</a>')
        self.assertEqual(links.urls, ["https://example.test/article"])
        self.assertEqual(renderer.text(), "unsafe data empty")
        self.assertIsNone(links.add(""))
        self.assertIsNone(links.add(None))

    def test_projection_keeps_original_inline_plain_and_enclosure_links(self):
        library = json.loads(fixtures.generated_files()["ui-library.json"])
        for feed in library:
            for entry in feed["entries"]:
                self.assertEqual(entry["links"][0], entry["url"])
                self.assertEqual(len(entry["links"]), len(set(entry["links"])))
        notebook = library[2]["entries"][0]
        self.assertIn("about this notebook[2]", notebook["body"])
        self.assertIn("notebook overview[2]", notebook["body"])
        video = library[4]["entries"][0]
        self.assertTrue(any("workshop-notes.example.test" in url for url in video["links"]))
        self.assertTrue(any(url.endswith(".mp4") for url in video["links"]))


if __name__ == "__main__":
    unittest.main()
