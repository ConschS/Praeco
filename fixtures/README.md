# Synthetic feed library

Fictional, deterministic development data for the offline UI draft and live parser/cache tests. `--demo` embeds a generated projection. Live mode parses the Atom files at runtime when explicitly configured to use the loopback server below. No personal files are changed by fixture generation or tests.

All publisher, article, image, and enclosure URLs use reserved `.test` domains. They are placeholders, not resources to download. Feed responses can be served over loopback HTTP. The Atom files contain no proprietary articles and no application-specific read flags.

## Contents

| Initial feed | Entries | Purpose |
| --- | ---: | --- |
| [`atom/world-dispatch.xml`](atom/world-dispatch.xml) | 8 | Summary-only text; original-page links |
| [`atom/city-desk.xml`](atom/city-desk.xml) | 5 | HTML summaries; fully read source with the optional state seed |
| [`atom/systems-notebook.xml`](atom/systems-notebook.xml) | 20 | Full HTML, headings, lists, block quotes, code, a long article, and more entries than the 15-item limit |
| [`atom/small-web.xml`](atom/small-web.xml) | 6 | Atom XHTML, Unicode, links/fragments, one image reference for future work |
| [`atom/workshop-video.xml`](atom/workshop-video.xml) | 5 | Video descriptions, enclosure links, Media RSS thumbnail metadata; playback remains external |
| [`atom/campus-bulletin.xml`](atom/campus-bulletin.xml) | 6 | Full plain text with paragraphs, bullets, and escaped characters |
| [`atom/research-notes.xml`](atom/research-notes.xml) | 4 | Unicode titles; an entry with mandatory `updated` but no optional `published` |
| [`atom/empty-feed.xml`](atom/empty-feed.xml) | 0 | Valid source with no entries |

**314 initial entries across 40 sources in eight sections.** The original eight sources above are joined by 32 sources in **Science, Music, Outdoors, and Culture**; see [`urls`](urls) for display names/order and [`manifest.json`](manifest.json) for every file and entry count. The additional feeds use 0, 1, 3, 4, 6, 9, 18, or 24 entries to exercise empty states, short lists, scrolling, and retention. Long names and Unicode test clipping and alignment; five feeds are empty.

The 41st Atom document is an alternate response for Systems Notebook, not another subscription:

- [`atom/snapshots/systems-notebook-updated.xml`](atom/snapshots/systems-notebook-updated.xml) retains the same feed ID.
- Entry 21 is new; entry 20 changes title/content/updated time without changing entry ID or publication time.
- Entry 1 no longer appears in the response.
- Apply it after the original to test merging, preserving read state, and retention across refreshes.

Dates, IDs, content, and ordering are fixed. Every feed has Atom's namespace, ID, title, updated time, and an inherited author; every entry has ID, title, updated time, and an alternate link. Summary-only feeds deliberately do not have full content. These fixtures cover valid Atom cases, not deliberately malformed input.

## Subscription and reading-state samples

- [`urls`](urls): one `# Heading` style, ordered local feed URLs, and quoted `Who/What – Channel` display names; no nested sections. Uses the runtime subscription format.
- [`manifest.json`](manifest.json): feed counts, content types, and snapshot relationships.
- [`reading-state.json`](reading-state.json): an **optional synthetic UI seed**, not a selected production storage format. It marks every third initial entry read, except that City Desk and Trail Conditions are fully read and Mira Sen is fully unread. Unlisted retained entries are unread.

- [`ui-library.json`](ui-library.json): generated UI projection combining source layout/names, the latest 15 fixture entries, readable fixture text, ordered/deduplicated article links, and the read-state seed. HTML/XHTML anchors receive `[n]` references; relative links resolve against the original article URL. Plain-text URLs, image references, and Atom links (including enclosures) are retained without fetching them. This is controlled-fixture handling, not complete Atom `xml:base`/URL normalization. Embedded by `src/demo.rs`; not a production cache schema or feed parser.

Read state is separate from Atom because it belongs to the reader, not the publisher.

For these fixtures, publication/update timestamps increase with entry number and responses are newest-first. Applying the 15-entry limit to Systems Notebook keeps entries **20 through 6**, discarding **5 through 1 even if unread**. After the alternate response, keep **21 through 7**. This example does not decide the general missing-date/order policy.

With the optional read seed and initial retention applied, the original eight sources remain:

| Source | Retained | Unread |
| --- | ---: | ---: |
| World Dispatch – News | 8 | 6 |
| City Desk – News | 5 | 0 |
| Systems Notebook – Blog | 15 | 10 |
| Small Web Letters – Blog | 6 | 4 |
| The Workshop – Video | 5 | 4 |
| Campus Bulletin – Bulletin | 6 | 4 |
| Research Field Notes – Blog | 4 | 3 |
| A Quiet Source – Blog | 0 | 0 |
| **Original subtotal** | **49** | **31** |

The expanded library adds:

| Section | Sources | Retained | Unread |
| --- | ---: | ---: | ---: |
| Original sections (World, Tech, UBC, Other) | 8 | 49 | 31 |
| Science | 8 | 53 | 36 |
| Music | 8 | 53 | 36 |
| Outdoors | 8 | 53 | 33 |
| Culture | 8 | 53 | 36 |
| **Total** | **40** | **261** | **172** |

Use `G` to reach the last source, `gg` to return to the top, and `/Letters from Elsewhere` to find an offscreen Unicode name. Busy feeds such as Deep Time Observatory and The Map Room retain 15 entries; shorter feeds make their last row easy to check.

Opening/marking an entry changes those counts in a real app; these are initial design values only.

## Serve locally when needed

From the repository root:

```sh
python3 -m http.server 8765 --bind 127.0.0.1 --directory fixtures/atom
```

Feed URLs in `fixtures/urls` point to this server. In another terminal, use an isolated cache:

```sh
cargo run -- --urls fixtures/urls --cache /tmp/praeco-fixtures.sqlite3 --update
cargo run -- --urls fixtures/urls --cache /tmp/praeco-fixtures.sqlite3
```

Live mode starts all entries unread; the separate synthetic read seed is only used by `--demo`. Do not add fictional fixtures to a personal library by mistake.

## Reproduce and check

Requires Python 3's standard library only:

```sh
python3 scripts/generate-fixtures.py
python3 scripts/generate-fixtures.py --check
python3 scripts/test_generate_fixtures.py
```

Generation rewrites the generated XML, manifest, read seed, `urls`, and `ui-library.json` projection. Edit the generator to make lasting fixture changes. It does not rewrite this README or design sketches.

`--check` is read-only. It compares generated files, parses the XML, checks required Atom core fields, IDs, timestamps, entry counts, and read-seed references. This is a structural/determinism check, **not** a substitute for integration tests with the eventual production feed parser.
