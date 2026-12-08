# Code audit — 2026-11-05

## Implementation follow-up

**All findings F01–F10 below are now implemented and covered by tests.** The original analysis is retained as a historical record, not a list of current unresolved defects.

| Finding | Implemented repair |
| --- | --- |
| F01 | Linearized raw table extraction; bounded input/DOM structure, URLs, article output, and aggregate feed output; limit failures preserve the previous cache. |
| F02 | Structural link decorators and annotated literal-text extraction; no parsing of displayed footnote-like text as metadata. |
| F03 | Cached Unicode-aware visual lines (and reader headers), rendering only the viewport on ordinary redraws. |
| F04 | One validated, deduplicated registry for original, HTML/image, plain-text, RSS/Atom/MediaRSS and external-content URLs, with matching references. |
| F05 | Effective XML bases retained through feed/entry/content/summary ancestry and nested XHTML. |
| F06 | Explicit domain read mutations and targeted rollback; navigation does not scan every article. |
| F07 | Separate physical body storage, metadata-only list snapshots loaded off-thread, lazy article hydration/release, and stale-read revision protection. |
| F08 | `usize` logical positions and viewport slices; article tails beyond 65,535 rows are reachable. |
| F09 | Scrollable help with page/movement/Home/End support at minimum terminal dimensions. |
| F10 | Cache ownership/schema validation and atomic legacy v1/v2 → v3 migrations; unrelated databases remain unchanged. |

The eleven original desired-behavior checks are permanent tests in `src/regressions.rs`, included in ordinary `cargo test`. Added module tests cover migrations, read rollback and reload races, lazy hydration/eviction, layout reuse/invalidation, Unicode wrapping, normalization budgets, real fixture link inventories, XML-base variants, and preservation of cached content after limit failures. `scripts/audit.py` now runs the permanent regressions and timing measurements in an isolated release build; **all twelve checks pass** (eleven correctness checks plus the measurement probe).

Indicative local release measurements after the repairs:

| Workload | Original | Fixed |
| --- | --- | --- |
| 15,886-byte table description | 8,075,646 output bytes | 10,806 output bytes |
| 1,040,000-byte article, steady-state redraw | 117–120 ms | 0.10–0.12 ms |
| First layout of that article | included in every redraw | about 38 ms once per content/width revision |
| Navigation with 7,500 entries | about 8.5 ms | below 1 µs; no library scan |
| 100-feed / 1,500-entry snapshot, 32.4 MB of bodies | 24–28 ms plus UI-thread application | about 2.1 ms metadata-only load, off-thread; bodies omitted |

These are diagnostic measurements, not portable wall-clock test thresholds. Permanent tests assert structural performance properties (layout reuse and metadata-only loading). CI checks formatting/lint, Rust tests on stable and the declared MSRV, and fixture tests/consistency. The declared minimum is now Rust 1.90, matching the concurrently added image-protocol dependency chain; claiming Rust 1.88 would be inaccurate. Hosted CI itself has not been executed from this local session.

A committed Git baseline, dependency-advisory scanning, destructive power-loss testing, and a representative production-feed soak remain separate engineering follow-ups. No personal cache was migrated or reset by these tests.

## Original audit summary

The audit found confirmed correctness and performance defects, not just unfinished features. The most urgent problems are unbounded HTML-to-text expansion, article text being misidentified as link metadata, and whole-article processing on every reader redraw. The recent removal of fixed-column import wrapping introduced the table-expansion regression; that change needs a bounded structural solution, not another arbitrary render width.

**The original ten findings follow.** At audit time, eleven correctness probes failed; a measurement probe quantified three performance paths. The audit-only pass did not change production behavior; the implementation follow-up above subsequently addressed these findings.

Scope: every Rust production module; existing Rust tests; fixture generator/projection and its Python tests; dependency manifest/lockfile; current documented runtime contracts. All probes use synthetic inputs, temporary databases, and Ratatui's test backend. No personal subscriptions/cache or public feeds were used.

This is a source audit with targeted reproductions, not a claim that every possible bug has been found. No dependency-advisory scan, interactive-terminal compatibility matrix, power-loss test, or sustained production-feed soak was performed. Rust 1.88 compatibility was not executed on that compiler; the installed compiler was 1.98.1.

## Verification

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
python3 scripts/test_generate_fixtures.py
python3 scripts/generate-fixtures.py --check
# Permanent regressions and release-mode diagnostic measurements:
python3 scripts/audit.py
```

Original audit baseline: 84 Rust tests and 5 Python tests passed, along with formatting/lint and fixture consistency checks, while the isolated audit suite exposed eleven failures. The current suite includes those regressions and additional fix-specific tests; the isolated runner now reports **12 passing checks**.

The runner builds in release mode by default (`--debug` is available), uses the existing locked dependency cache offline, and shares `target/` only to reuse build artifacts. First release compilation can take several minutes. Timing numbers are indicative local measurements, not cross-machine guarantees or statistically rigorous benchmarks.

## P1 — fix first

### F01. HTML conversion can amplify a small feed into megabytes of padded text

**Location:** `src/web.rs:112–136`; `src/store.rs:114–157` persists the result.

The converter uses twice the input byte length as its render width. This avoids hard-wrapping ordinary prose, but applies that enormous width to table layout too. Neither the normalized article size nor aggregate parsed-feed size is bounded afterward. The 4 MiB network/file limit does not bound normalization memory, CPU, or database growth.

**Reproduction:** a table with a 10,000-character first cell and 200 short subsequent rows. A 15,886-byte description becomes **8,075,646 bytes** of article text, about 508× expansion. This already exceeds the entire response-size limit. Larger inputs compound the problem. RSS/Atom parsing and HTML normalization are outside the HTTP client's timeout, so that timeout does not terminate conversion work.

**Fix direction:** represent semantic blocks rather than choosing an enormous layout width. Linearize/cap table layout, enforce per-article and aggregate normalized-output limits, and fail the source without replacing its previous cache when limits are exceeded. Keep the original prose-reflow regression test; returning to fixed-width wrapping is not a fix.

**Probe:** `ordinary_table_does_not_expand_output_by_100_times`.

### F02. Footnote extraction removes real article text and bypasses URL validation

**Location:** `src/web.rs:140–153`.

The importer assumes any final blank-line-separated block matching `[1]: ...`, `[2]: ...` is renderer-generated metadata. It cannot distinguish that metadata from literal article content.

**Reproduction:** `<p>Opening</p><p>[1]: javascript:alert(1)</p>` becomes body `Opening`, with `javascript:alert(1)` inserted into `Article.links`. The last paragraph disappears. The same issue affects legitimate text/bibliographies using this notation.

This is content corruption and a bypass of the advertised HTTP(S)-only link normalization. **It is not currently script execution**: the app displays these links and has no external launcher.

**Fix direction:** collect URLs structurally during conversion, using an explicit link registry/decorator. Do not infer metadata by reparsing human-readable article text. Validate every URL entering the registry, including generated references.

**Probe:** `literal_footnotes_are_not_removed_or_trusted_as_links`.

### F03. Reader redraws process the entire article, even for a one-line movement

**Location:** `src/ui.rs:277–344`.

Every redraw clones body lines and link strings, rebuilds styled text, and counts wrapped lines across the whole article. The widget then performs its own rendering/wrapping work. No layout is cached by article identity, width, or content revision.

**Measurement:** a 1,040,000-byte prose article takes about **117–120 ms per draw in release**, at both the beginning and end of the article. Debug builds measured about 1.07 seconds. These are test-backend timings, without real-terminal output costs. Long articles can therefore make scrolling feel unresponsive even with the network worker behaving correctly.

**Fix direction:** cache parsed/styled blocks and wrapped visual lines; recompute only when content or reading width changes. Render a viewport slice rather than rebuilding/counting the article for each keypress. Include a repeatable large-article performance test.

**Measurement probe:** `performance_measurements` (`RENDER`).

## P2 — correctness, scaling, and robustness

### F04. Live link extraction is incomplete and inconsistent with the demo

**Location:** `src/web.rs:112–157, 220–247`; compare `scripts/generate-fixtures.py:246–380`.

Confirmed independently:

- RSS `<enclosure>` URLs are lost: `feed-rs` stores them in `Entry.media`, but this code only appends `Entry.links`. A podcast item loses its audio URL.
- HTML image URLs are resolved in the DOM, then discarded by the plain renderer. Only the alt text remains; the image URL never reaches the bottom link list.
- Atom external `<content src="...">` references are dropped. Not downloading them is intentional; discarding their supplied URL is unnecessary and leaves the referenced content inaccessible through the link list.
- Plain-text body URLs are not collected into the bottom link list, unlike the fixture projection and screen contract. The URL remains visible in the body, so this is not loss of the body text.
- Repeated HTML anchors produce duplicate URLs and different reference numbers. The supposedly deduplicated model is not deduplicated for renderer footnotes.

Code inspection also shows MediaRSS resources are not traversed. Atom enclosure links work because they happen to be represented in `Entry.links`; the existing Atom-only enclosure coverage did not catch the RSS case.

**Fix direction:** one shared, ordered URL registry covering original/content/attachment/image URLs, with safe-scheme validation, deduplication, and matching inline references. Apply it consistently to live content. Explicitly decide/document whether the original URL must always be reference `[1]`, as the demo currently assumes.

**Probes:** `rss_enclosure_is_retained`, `image_url_is_retained`, `external_content_url_is_retained_without_fetching`, `plain_text_urls_are_in_the_link_list`, `repeated_html_links_are_deduplicated`.

### F05. Relative `xml:base` chains resolve to the wrong location

**Location:** `src/web.rs:204–219`.

`entry.base` is treated as though it were an absolute/effective entry base. In the locked `feed-rs` version, it is the raw `xml:base` attribute taken from `<content>`. Joining that value directly to the feed URL loses inherited feed/entry bases.

**Reproduction:** feed base `https://example.test/root/`, entry base `posts/`, content base `assets/`, anchor `notes.html`. Expected `https://example.test/root/posts/assets/notes.html`; actual `https://example.test/assets/notes.html`.

**Fix direction:** preserve and resolve the effective XML base at each relevant element. Do not assume this dependency field represents the full ancestry. Cover absolute, relative, inherited, summary, and XHTML cases explicitly.

**Probe:** `inherited_relative_xml_base_is_resolved`.

### F06. Every live key action scans and clones identifiers across the entire library

**Location:** `src/main.rs:199–248`.

`apply_action` snapshots every article's read state into a hash map, runs the action, then scans the whole library again and clones identifiers to detect changes. This happens for movement, help, finding, scrolling, and quitting—not just read-state mutations.

**Measurement:** 500 feeds × 15 entries, with realistic long identifiers, costs about **8.4–8.5 ms per navigation action in release** and 47.5 ms in debug, before UI rendering. The unchanged-state path performs no database writes; the overhead is the change-detection design itself.

**Fix direction:** have domain actions return explicit read-state changes. At minimum, skip snapshotting for actions that cannot change read state. Persist only the affected entry/feed and preserve rollback behavior for failed writes.

**Measurement probe:** `performance_measurements` (`ACTION`).

### F07. Background cache updates trigger whole-library deserialization on the UI thread

**Location:** `src/main.rs:180–192`; `src/store.rs:72–109`.

A changed SQLite data version causes synchronous `Store::load` of every configured source and every retained body, even when only one feed changed. The update worker can commit one source at a time, causing repeated full reloads during a long refresh. Deferring while reading avoids interrupting an open article, but list navigation still shares the thread with the reload.

**Measurement:** 100 feeds, 1,500 articles, 32.4 MB of body text takes about **24–28 ms per warm-cache load in release**, excluding replacement/UI work. Larger or normalized-output-amplified libraries increase this cost. This is a confirmed scaling bottleneck, not evidence that every small library currently freezes.

**Fix direction:** separate list metadata from article bodies; load bodies lazily. Track changed source/revision information, and prepare immutable reload results off the UI thread rather than synchronously re-reading every payload.

**Measurement probe:** `performance_measurements` (`LOAD`).

### F08. Article tails beyond 65,535 visual rows cannot be reached

**Location:** `src/app.rs:45–46, 174–176`; `src/ui.rs:332–344`.

Reader position and limits are `u16`; the computed maximum is explicitly clamped to `u16::MAX`.

**Reproduction:** an article containing 70,000 short lines plus a final sentinel. End/G stops at row 65,535 and never displays the sentinel. This article is well below the 4 MiB input limit. Long wrapped prose can hit the same limit without explicit newlines.

**Fix direction:** use a larger logical scroll index and render a viewport slice; merely widening application state while still using the widget's `u16` scroll parameter is insufficient.

**Probe:** `article_end_is_reachable_after_65535_rows`.

### F09. Help text is clipped and cannot be scrolled

**Location:** `src/ui.rs:431–456`; `src/app.rs:345–350`.

The help paragraph is taller than its body area on common terminal sizes. The app ignores movement and End while help is open, so lower instructions are permanently inaccessible, not simply below the current viewport.

**Reproduction:** open help at 80 × 24; the final `Ctrl-C always quits` instructions cannot be reached even with End. At the supported 50 × 14 minimum, substantially more content is hidden.

**Fix direction:** give help a measured scroll state like the error view, or use a compact layout that actually fits the supported dimensions.

**Probe:** `help_can_reach_its_last_instructions`.

### F10. An unrelated SQLite database is accepted and modified as a cache

**Location:** `src/store.rs:26–63`.

`Store::open` checks only that `user_version <= 1`, then enables WAL, creates tables, and sets `user_version = 1`. A valid, unrelated SQLite file with the default version zero is accepted. This is a custom-path/schema-ownership robustness issue; the audit did not observe deletion of its pre-existing table.

**Reproduction:** create an unrelated SQLite database containing `unrelated(value TEXT)`, then pass it to `Store::open`. It succeeds and changes the database's schema/version instead of rejecting the wrong file.

**Fix direction:** verify cache ownership/schema before modifying an existing nonempty database. Use an application identifier plus explicit versioned migrations, with a carefully validated path for existing Praeco version-1 databases. Reserve initialization for a new/empty database.

**Probe:** `unrelated_sqlite_database_is_rejected_without_modification`.

## Why the current tests missed these problems

1. **Two independent content pipelines.** The synthetic UI projection uses a custom Python parser; live imports use `feed-rs`/`html2text`. The Python tests assert deduplicated/image/plain-text links, but do not exercise production imports. A polished demo therefore does not establish that real feeds obey the same contract.
2. **Happy-path assertions are too weak.** Several parser tests establish only that some text/link exists. They do not assert exact bodies, complete link inventories, or the absence of unintended duplicates and removed paragraphs.
3. **No size/scaling budgets.** Tiny fixtures do not expose normalization expansion, whole-article redraw costs, whole-library action scans, or logical scroll-index overflow.
4. **Screen tests cover appearance more than reachability.** A screenshot can look correct while help content or an article tail remains inaccessible.
5. **Schema tests distinguish non-SQLite garbage, not an unrelated valid SQLite database.**

The implementation follow-up promoted the probes into the normal test suite and added live-import/expected-model checks using the existing fixtures, bounded-output tests, and repeatable layout-reuse/lazy-load coverage. Demo expectations were not regenerated to disguise runtime defects.

## Areas checked without a new confirmed defect

- CLI option conflicts, XDG fallback paths, and subscription-file validation have coherent checks and focused tests.
- HTTP redirects reject credentials/unsafe schemes; transfer sizes and network times are bounded. Those protections do not extend to normalization, as F01 explains.
- Feed merges and pruning are atomic, network I/O holds no SQLite transaction, and refreshes preserve stored read flags.
- Read-write failure rollback and concurrent connection behavior have useful existing coverage.
- Updates are already sequential in subscription order; progress events are independent of navigation notices, drained on the UI thread, and cleared on completion/disconnect.
- Logo rendering is isolated and extensively tested; it is not the primary measured performance problem.

These statements describe the inspected paths and tests, not guarantees against untested failures.

## Design limits — not newly discovered bugs

The 15-body retention policy, feed-only content (no page scraping/media downloads), no external launcher, no automatic scheduler, no conditional HTTP requests, no subscription hot reload, and growing identity/read metadata are documented choices. They may deserve product work, but should not be counted as accidental defects in this audit.

Additional engineering gaps: no committed Git baseline was present (`git status` lists the project as untracked), no CI configuration was present in the inspected tree, and dependency advisory/MSRV/long-running real-feed validation remains outstanding. Establish a reviewed baseline and automated checks before broad refactoring.

## Recommended repair order

1. Bound normalization/table output and replace text-guessed footnotes with structural link collection (F01, F02).
2. Complete and test that shared live link pipeline, including XML base semantics (F04, F05).
3. Cache reader layout and remove the scroll-index ceiling together (F03, F08).
4. Return explicit domain mutations; stop full-library work for ordinary keys (F06).
5. Separate list metadata/body loading and incremental background reloads (F07).
6. Make help reachable and validate database ownership/migrations (F09, F10).
7. Promote regression probes, establish performance budgets/CI, and test a representative real-feed corpus.

This is better approached as small, test-backed repairs than a cosmetic rewrite or additional feature work.
