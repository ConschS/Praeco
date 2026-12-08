# Live reader and durable storage

This is the current implementation contract. The older product/architecture notes describe the design's origin; this document records the mechanisms selected for live fetching and storage.

## Setup and commands

Create the subscription file before starting. Praeco never seeds a real library with fictional feeds.

- Subscriptions: `$XDG_CONFIG_HOME/praeco/urls`, otherwise `~/.config/praeco/urls`.
- Database: `$XDG_DATA_HOME/praeco/cache.sqlite3`, otherwise `~/.local/share/praeco/cache.sqlite3`.
- Relative/empty XDG variables are ignored, following the XDG specification. An absolute `HOME` is needed for fallback paths.
- `--urls FILE` and `--cache FILE` override these paths, including for the headless updater.
- `--demo` is a separate offline mode; it cannot be combined with live options and performs no durable writes.

```text
https://example.org/feed.xml

# Tech
https://blog.rust-lang.org/feed.xml "Rust – Blog"

# Local
/home/you/feeds/news.xml "Saved news"
./feeds/blog.atom
"./feeds/feed with spaces.xml" "Local blog"
file:///home/you/feeds/another.xml
```

The subscription file defines membership, grouping, and order; feed metadata never reorders it. Ungrouped URLs are allowed. `# Heading` is a section, not a comment. Nested/empty headings are rejected. Names and optionally source paths are double-quoted JSON strings, including JSON escapes (`\"`, `\\`, Unicode). Quote paths containing whitespace. No trailing tags/comments, empty quoted names/sources, shell evaluation, or credentials in URLs. Sources may be absolute HTTP(S) URLs, absolute local `file://` URLs, or filesystem paths. Relative paths resolve from the subscription file's directory (as passed via `--urls`, not the process working directory). `~` and environment variables are not expanded: leading `~/` and `$` are rejected with an absolute-path hint (use `./` if those characters are literally part of a relative filename). File URLs must have no remote host (empty host or `localhost` only) and no query string. Paths/URLs normalize `.` and `..` lexically without resolving symlinks or requiring the file to exist. Path and file-URL spellings of the same normalized location share one cache identity; symlink aliases do not. Duplicate sources, after normalization and URL fragment removal, report both line numbers. Blank lines do not create UI rows. A missing/empty/invalid file fails with setup guidance before launching the TUI.

Without a custom name, the feed title is used, falling back to its URL. Subscription edits require restarting the TUI. Renaming, regrouping, or reordering a URL preserves its stored content/read state. Removing a source hides it without deleting its cache; restoring the same URL restores its cached state. Changing the URL is a new subscription, even if it redirects to the same publisher.

```sh
praeco --update  # all feeds, no terminal; nonzero status on any failure
praeco           # cache only, no implicit network activity
praeco --demo    # synthetic UI, no configuration required
```

In the TUI, uppercase `R` refreshes the entire library. Lowercase `r` toggles the selected entry read/unread in the entry list or reader, without moving selection or scroll. In Sources, it marks all cached entries read when any are unread, otherwise all unread. Requests run on a worker, one source at a time in subscription order, so navigation and quitting remain available. A dedicated bottom bar shows the active feed and queue position (`Fetching 2/40 · Feed name (URL)`); moving, reading, finding, notices, help, and errors do not hide it. Completion or failure clears the progress bar and shows the update summary. A source marked `!` failed its last update; opening it shows a short warning while still allowing reading cached content. Press **`e`** for a dedicated error view with wrapped, scrollable details for every failed source and recent session errors. Use `j`/`k`, arrows, or page keys to scroll, Home/End to reach either end, `h`/Esc/`e` to return, and `R` to retry. Quitting remains direct via `q`/Ctrl-C. Long errors do not have to fit on the temporary status line.

Missing files include the resolved filesystem path and a path-check hint. Permission errors explain file/parent-directory access. Empty or invalid feed documents explain that RSS/Atom XML is required, not an article, HTML page, or subscription list. Configuration errors include the subscription filename and line number, with hints for unquoted paths containing spaces and unexpanded `~/` paths. Invalid/unusable caches report their location and are never automatically reset.

Current per-source failures are saved in SQLite and remain inspectable after restart until a successful update clears them. Up to 100 distinct recent session diagnostics (including read-state writes, cache reloads, and updater errors) remain accessible after navigation clears the temporary notice; that recent-session history is not persisted. Failed first fetches have an error state rather than a misleading empty-feed message. `--update` prints every diagnostic and returns nonzero on any source failure.

## Fetching and text

- `reqwest` with Rustls handles HTTPS certificate validation and gzip responses.
- Connect timeout: 5 seconds; total request timeout: 20 seconds; at most five redirects.
- Network source URLs and redirects must be HTTP(S) without embedded credentials. Allowing explicitly subscribed local files does not allow HTTP redirects to `file://` or other schemes.
- Explicit local subscriptions are read as regular files, with the same 4 MiB limit and RSS/Atom parser. Missing/unreadable files, directories/devices, oversized files, and invalid feeds report per-source failures while preserving cached articles/read state. `R` and `--update` reread them; there is no file watcher.
- Responses are bounded to 4 MiB, including decompressed/unknown-length bodies. HTTP errors, truncated bodies, invalid feeds, and oversized responses are failures.
- `feed-rs` parses RSS/Atom at runtime. Full inline text/HTML/XHTML content takes priority; otherwise use the supplied summary and link. Original pages and playable media are not fetched. Visible feed-provided images (including image-typed `content src`) display inline by default, replacing photo placeholders/resource links. There is no separate image mode; `--no-images` disables downloading and preserves text/links. Headless updates never fetch images. See [README.md](../README.md#images).
- HTML/XHTML uses bounded `html2text` raw extraction: tables become linear cells rather than padded grids, and prose has no fixed-column hard wrapping. Paragraph boundaries, explicit breaks, lists, and preformatted text remain intact. A custom structural decorator collects validated HTTP(S) links and image references; literal footnote-like paragraphs are never interpreted as metadata. The original URL is reference `[1]` when present, repeated URLs share an index, and plain-text URLs plus RSS/Atom/MediaRSS resources remain in the link list. Unsafe schemes and credentials are rejected. Effective XML bases are resolved through feed/entry/content/summary ancestry and nested XHTML bases; without an explicit base, HTML links use the original article URL or final feed URL.
- Normalization fails the source without replacing its previous cache if it exceeds 2 MiB per article or 8 MiB per feed (normalized text/resource bytes), 16 KiB per title, 4,096 distinct URLs, 8,192 bytes per URL, or 100,000 logical body lines. HTML is additionally bounded to 64 levels / 100,000 DOM nodes; feed XML to 128 levels / 10,000 items. URL registry storage is bounded during collection. Refresh with `R` or `--update`, then reopen articles to replace previously imported formatting still supplied by the feed.
- Feed titles, body text, names, and failure messages have terminal control characters and bidi overrides removed. Scripts are not rendered or executed. No HTML/browser engine or shell is invoked.
- Original URLs and enclosure links remain visible as text. `config.toml` supplies explicit original/numbered-link program actions; HTTP(S) URLs are passed as single arguments, never shell source. See [LINK-ACTIONS.md](LINK-ACTIONS.md).

Sources currently update sequentially. There is no conditional GET/ETag support or feed autodiscovery: configure a feed URL or a local RSS/Atom document, not an arbitrary website page. Local paths are normalized into absolute `file://` source identities; normal launch still reads only the cache.

## Identity, ordering, and retention

A source is keyed by its normalized subscription URL (including `file://` for local paths), not its display name or publisher-provided ID. Within a source, prefer the supplied GUID/Atom ID. For missing IDs, use the entry's alternate/first link, then its title. Untitled linkless items without an ID are skipped. Duplicate IDs in one response keep the first item. Missing IDs plus changed links/titles, or a publisher reusing an ID, remain unavoidable ambiguity in this first implementation.

The cache merges responses rather than deleting every entry absent from the latest response. The newest **15 bodies per source** survive, including eviction of unread items:

1. Order by publication timestamp, falling back to update timestamp.
2. Invalid/missing timestamps use a stable first-seen time, with initial response order breaking first-seen ties.
3. Exact timestamp ties use entry ID for deterministic order.

Undated items therefore initially sort near the time they were fetched, and repeated refreshes do not keep promoting them. Timestamp changes can change ordering. After eviction, retain lightweight identity, ordering, and read-state metadata, but discard the article payload. Metadata can grow over time; this is not an archive of article bodies. It prevents repeat responses from resetting known read state or repeatedly promoting undated evicted items.

## Durability, coordination, and quitting

`rusqlite` with bundled SQLite stores a versioned database. WAL mode and full synchronous commits provide atomic per-feed merge/prune operations and immediate read-state writes. Network work holds no database transaction. A failed fetch leaves the previous article bodies and read flags untouched and records an error. If recording that diagnostic also fails, the updater reports both errors and still attempts the remaining sources; failures are counted per source rather than per diagnostic. A successful fetch clears that source's current error.

Opening an entry and reader unread-navigation mark it read; neither toggles it unread. Explicit `r` can change read state in either direction. Changes commit before the next rendered frame, persist across refresh/restart, and do not move selection or scrolling. Merely highlighting never writes read state. Feed-level toggling targets the cached entries in the current view. Domain actions return explicit read-state mutations; ordinary movement, help, and input do not scan/clone read flags across the library. Only flags changed by the action are written, not a stale whole-library snapshot; concurrent explicit changes to the same entry use last-committed-write semantics. Feed refreshes never overwrite stored read/unread flags. If a write fails, every affected in-memory flag is restored to its previous value (whether read or unread), and a retry notice is shown. Writes wait at most 250 ms for SQLite locks before reporting failure.

An advisory lock at `<database>.update.lock` permits only one library refresh per database across TUI and cron processes; a competing update reports that another updater is running. The persistent lock file is not evidence of an active updater: the OS releases its lock on process exit. All processes should use the same database path (avoid alternate symlink aliases).

The open TUI checks SQLite's data version about once a second without continually redrawing. A background worker loads a consistent metadata-only snapshot, preserving source/entry identity and clamping selection if an entry was evicted. Large bodies live in a separate SQLite table and are loaded only when opening an article; closed bodies are released from the in-memory list. Snapshot application is deferred during reading and in-progress find/count commands. A read-revision check rejects background snapshots that could undo a newer local read action. An open article's body and scroll remain stable until returning to a list, including when cron evicts it.

Reader visual lines are cached by source/article identity, content revision, and reading width. Ordinary redraws render only visible rows; logical scrolling uses `usize`, not a widget's 16-bit scroll offset. Help supports movement/page keys and Home/End so all instructions are reachable at the minimum supported terminal size.

`q` does not join the HTTP worker. Completed transactions remain saved; in-progress transactions roll back on process termination. No save-on-exit dependency. There is no built-in scheduler or automatic startup refresh.

## Cron and backup

Build/install the binary, then use absolute paths in cron. For example (replace `/home/you` and `/usr/local/bin/praeco`):

```cron
*/30 * * * * /usr/local/bin/praeco --update --urls /home/you/.config/praeco/urls --cache /home/you/.local/share/praeco/cache.sqlite3 >> /home/you/.local/state/praeco-update.log 2>&1
```

Ensure the log directory exists. Cron and the TUI must use the same subscription/database paths. Offline failures return nonzero without removing cached articles.

Back up the subscription file and database. Stop both TUI and updater before copying the database; if WAL/SHM sidecars remain, copy them too. Alternatively use SQLite's online backup command:

```sh
sqlite3 ~/.local/share/praeco/cache.sqlite3 ".backup '/path/to/praeco-backup.sqlite3'"
```

The SQLite command-line program is optional and not required to run Praeco. Schema version 3 separates list metadata from article bodies. Recognized version-1 and version-2 caches migrate atomically, retaining content, ordering, and read flags; unknown/newer schemas and unrelated SQLite files are rejected before modifying their schema or journal mode. An application identifier plus table/column/key validation checks cache ownership. Back up before upgrading; older binaries cannot read the upgraded schema, so downgrading requires restoring a backup. Configurable external tools and article-body finding are implemented. Packaging and licensing remain future work.

## Code and validation

- `src/cli.rs`: modes, explicit paths, XDG defaults.
- `src/subscriptions.rs`: complete-file validation and ordered subscriptions.
- `src/web.rs`, `src/content.rs`, `src/xml_base.rs`: bounded loading/normalization, structural URL collection, and effective XML base handling.
- `src/text_layout.rs`: cached, Unicode-aware visual-line wrapping without 16-bit logical scrolling limits.
- `src/store.rs`: schema, snapshots, atomic merges, retention, read writes.
- `src/update.rs`: shared updater and interprocess lock.
- `src/main.rs`: background refresh, data-version observation, immediate read persistence.

Tests use temporary databases and loopback HTTP servers, not personal files or public feeds. They cover repeated refresh, real fixture parsing, restart durability, retention/read preservation, updater exclusion, partial failure, HTTP limits/timeouts and redirect safety, relative/absolute/quoted local paths, file URL validation and duplicate identity, local-file failures and actionable diagnostics, failed error-recording writes, concurrent cache access, reader reload deferral, failed read-state writes, and error-view scrolling/navigation.
