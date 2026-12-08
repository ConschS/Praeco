# Architecture — requirements before mechanisms

## Status

The [product specification](PRODUCT.md) records the agreed direction. This document separates architectural consequences of those requirements from technical choices that have **not** been made.

**Live implementation:** see [LIVE.md](LIVE.md) for the current contract and module map. Praeco now uses `reqwest`, `feed-rs`, `html2text`, and SQLite WAL storage, with a background TUI refresh, headless `--update`, advisory updater exclusion, and immediate read-state commits. `--demo` remains fixture-only. User-configured link actions and foreground/background terminal handoff are implemented; see [LINK-ACTIONS.md](LINK-ACTIONS.md).

The requirements and earlier mechanism discussions below are retained as design context; statements about undecided storage, identity, retention, and concurrency are superseded by the implemented contracts in LIVE.md.

## Required system boundaries

```text
User-owned subscription file
    │ membership, sections, order
    ↓
Shared refresh logic ───────────────→ Local content cache + reading state
    ↑                                          ↕
Manual request or headless cron command     Terminal interface
                                               │ explicit user action
                                               ↓
                                      User-selected external programs
```

This is a responsibility diagram, not a process/thread topology.

### 1. Subscription configuration

The user file is authoritative for source membership, order, and section titles. Feed responses can supply source metadata, but cannot reorder the library or rewrite its grouping.

Cached subscription information, if needed, is derived from that file, not a competing source of truth. A single `# Heading` form (no nested levels) and optional quoted display names are agreed; remaining grammar, validation, duplicate handling, and reload behavior still need specification.

### 2. Feed refresh

Manual refresh and cron-triggered refresh are library-wide and must use the same parsing, identity, merge, and retention logic. No individual-source refresh action is required. Updating must not require initializing a terminal or loading UI widgets.

The open interface must observe committed updates made by another process. We therefore need an explicit coordination contract for overlapping refreshes and reading-state writes; a worker local to the TUI alone would not solve this requirement.

Required properties:
- Network work does not make navigation unresponsive.
- Repeated updates do not duplicate entries or reset retained read state.
- One failed source does not prevent other sources updating.
- A failed request or invalid feed does not destroy the last usable cache.
- Refreshes enforce the newest-15-per-feed limit, even for unread entries.
- Updating the display preserves selection by stable identity where possible.
- A refresh does not unexpectedly throw a reader back to the top-level screen.

Concurrency mechanism, notification/polling strategy, and any single-updater lock remain undecided.

### 3. Local content and reading state

Persist retained entries and their read state. Do not make durable writes depend on a clean application exit: `q` must quit directly from every screen.

The cache is bounded to 15 entries per subscription, but identity/state handling must account for repeated responses containing more than 15 entries. In particular, pruning and re-fetching must not repeatedly resurrect older entries as new unread content.

Before selecting a schema, specify:
- Stable entry identity and handling of missing/reused GUIDs or links.
- What newest means when dates are absent, edited, or out of order.
- Whether evicted entries leave lightweight identity/read-state records.
- Whether an open entry can remain as a temporary in-memory reading snapshot after eviction.
- Behavior when subscriptions disappear from the configuration.
- Atomic merge/prune behavior and coordination across processes.

SQLite is a candidate, not an agreed choice. Evaluate options against durability, multi-process access, bounded retention, migration, and ease of installation rather than the demo's current structs.

### 4. Navigation and input

Represent three explicit screen levels:

```text
Subscriptions → Entries(source) → Reader(entry)
```

Selection/scroll positions belong to their screen so returning with `h` need not lose the user's place. Opening an entry changes read state; merely selecting it does not. Quitting is not another back-navigation operation.

Keep key translation, navigation intent, and domain mutations distinct. Lowercase `r` toggles the selected entry read/unread inside a feed. On Sources, it marks all cached entries read if any are unread, otherwise all unread. It never marks other feeds, refreshes, or moves selection/scrolling. Both read and unread changes are committed immediately; opening an entry still only marks it read. `/` enters contextual finding in the active view, not a global data search. Relative list numbers should measure selectable-row distances rather than rendered heading/wrapped-line distances. The selected row displays its absolute position; other selectable rows display relative distances. The draft provides counted motions and contextual search mode. `search.rs` maps literal case-insensitive matches back to original UTF-8 ranges. `Find` tracks query editing separately from confirmed navigation, all occurrences, and the active hit. Lists supply title matches; the reader caches visual-layout matches per query and width. During query input, letters type text and Esc cancels/restores the starting position. Enter confirms without exiting; `n`/`N` cycle matches until Esc clears highlights and exits at the current position. Only matching text gets background highlights. Outside search, `n`/`N` retain unread navigation. Ctrl-C always quits.

### 5. Content rendering

The renderer receives feed-provided content, not a scraped original web page. Present a dedicated reading screen with title/source, a rule, readable margins, and scrolling.

Separate content normalization from screen navigation and terminal layout. This allows later image support without coupling fetching or article identity to the drawing code. Do not choose a complex rich-document model before the text requirements are clear.

Image metadata (validated URL and sanitized alt text) is preserved in `Article.images`; structural byte ranges in `Article.image_spans` identify each occurrence in the normalized body. Direct-image links, their nested previews, and UI icons form one figure; empty-alt image-only links are retained. Both fields default for older payloads; gallery-era placeholders can recover positions, and older split linked figures are repaired on open without rewriting the body or requiring a refresh. Default reading displays photos in place of their structural placeholders without generated captions or image-resource footnotes (other link numbers are preserved). The reader reserves fixed-height image slots between text blocks and clips them to the scroll viewport, preventing download-time reflow. `--images` explicitly enables this default. Images have no separate navigation mode or key binding; `--no-images` disables downloads. Terminal capability detection is deferred until an image is requested. Scrolling away preserves the bounded in-memory image cache; downloads have a 10-second total timeout. `images.rs` uses one background job at a time for HTTP, cache I/O, decoding, resizing and terminal encoding. A bounded in-memory LRU shares fitted canvases and caches cropped encodings keyed by URL, full dimensions and visible row range, so partially visible images aren't rescaled or misplaced. `ratatui-image` detects terminal graphics with a Unicode half-block fallback. Native payloads have explicit buffer-cell widths and restore the cursor expected by Crossterm, including one-row/one-column clipped slices. Demo/headless modes never load images. The atomic, cross-process-locked disk LRU beside the database is bounded to 64 MiB/128 images; downloads, decoded dimensions and render allocations are also bounded. No original pages are scraped.

### 6. External commands

Praeco delegates browser navigation, playback, and other specialist work to user-selected tools. A particular player, including `mpv`, must not be embedded or required.

`config.rs` loads optional `config.toml` settings, validates case-sensitive action keys and argument lists, and supplies contextual help. `input.rs` recognizes configured keys only as commands, never as query text. `app.rs` resolves original/numbered article URLs into one-shot requests without read mutations. `external.rs` validates HTTP(S) links and builds `Command` argument lists without a shell; it bounds and polls background processes. `main.rs` executes only explicit requests in live interactive mode and suspends/restores the terminal around foreground tools, invalidating native image encodings on return. Child failures are reported after restoration. Demo/headless mode never launches programs. See [LINK-ACTIONS.md](LINK-ACTIONS.md) for paths, defaults, limits, reserved keys, and process lifecycle.

## Safety and failure requirements

- Treat feed titles, markup, URLs, and configuration errors as untrusted input.
- Sanitize terminal escape/control sequences before display.
- Use bounded requests, response sizes, redirects, and timeouts.
- Render summaries as supplied; no paywall circumvention, page scraping, embedded scripts, or automatic media playback.
- Open external resources only on explicit user action.
- Keep errors and logs from corrupting the active terminal display.
- Restore terminal state on normal exit, failures, and panics.
- Do not promise immediate quitting while choosing an architecture that waits for long network jobs to finish; design this lifecycle explicitly.

## Current UI draft

```text
src/
  main.rs   CLI checks, terminal lifecycle, synchronous event loop
  model.rs  In-memory source/entry structs, deserialized from fixture JSON
  app.rs    Screen hierarchy, selection, read state, contextual finding
  input.rs  Command/text-entry keys → Actions
  ui.rs     Borderless layouts, hybrid gutters, per-source table viewports
  demo.rs   Embedded synthetic-library loading
```

The generator projects the checked-in fixture URLs/Atom/read seed into `fixtures/ui-library.json`. Its limited fixture-only markup conversion is not the selected production content pipeline. Runtime JSON loading adds no user writes, network access, or parser/storage commitment.

- Domain structs do not depend on terminal widgets.
- Application actions and transitions are testable without a terminal.
- `App` stores per-source entry selection. `ViewState` stores per-source table offsets and reader identity; drawing updates viewport metrics but never read state.
- Render tests use Ratatui's in-memory backend. Terminal lifecycle restores mode on exit and panic.
- The event loop redraws on input/resize, not a continuous timer.
- Previous pane focus, aggregate filters, stars, and nested subscription groups have been removed. Sources have one optional section name, not a hierarchy. Lists use fixed one-row heights, centered spanning section labels, aligned metadata/title columns, and a centered Praeco title. Normal screens have no top metadata or footer/hint bars; a bottom row is reserved only while an input prompt, pending command, or notice is active.
- Demo external opening is a disabled notice, never a launch for synthetic URLs. Live mode executes only explicitly configured/default link actions.

The renderer uses Ratatui's `unstable-rendered-line-info` feature for wrapped paragraph scroll measurement. That is a draft dependency detail to review, not a product constraint. Current linear scans, fixed fixture retention, and hardcoded dark-terminal palette are draft conveniences, not final cache/theme policies.

## Validation plan after design sign-off

- Navigation tests for the three levels, back/quit distinctions, and local finding.
- Read-state tests: highlight versus open, direct mark-read, and repeat refresh.
- Configuration fixtures proving sections and user ordering survive refreshes.
- RSS/Atom fixtures with summaries, HTML, missing metadata, malformed entries, and Unicode. The initial [synthetic Atom library](../fixtures/README.md) provides valid varied content and a refresh snapshot; deliberately malformed feeds and parser integration tests remain future work.
- Retention tests with more than 15 entries, unread eviction, overlapping responses, and reordered dates.
- Storage tests for restart durability, interrupted writes, and simultaneous updater/TUI access.
- Local HTTP tests for timeouts, response limits, validators, and partial failures; no dependency on public sites.
- External-command tests for argument safety, custom executables, and failure reporting.
- Screen rendering tests for margins, headers, dividers, empty/error states, and resize.

Choose a minimal storage and execution design once these behaviors are specified. No plugin framework, sync engine, service deployment, or built-in media player is needed.
