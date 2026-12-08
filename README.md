# Praeco

A local-first RSS/Atom reader for Linux, built in Rust with [Ratatui](https://ratatui.rs/).

**Status: live RSS/Atom fetching and a durable SQLite cache, with a UI still open for feedback.**

## Read real feeds

Requires Rust 1.90+ and Linux (the image protocol dependency chain requires Rust 1.90). Create `~/.config/praeco/urls` (or `$XDG_CONFIG_HOME/praeco/urls`):

```text
# Tech
https://blog.rust-lang.org/feed.xml "Rust – Blog"
https://feeds.bbci.co.uk/news/technology/rss.xml "BBC – Technology"
```

```sh
cargo run -- --update  # Fetch all subscriptions; no terminal required
cargo run             # Read the local cache, including offline
```

Press **`R`** to refresh all feeds in the background, one at a time in subscription order. A persistent bottom bar shows `Fetching 2/40 · Feed name (URL)` and stays visible while you navigate, search, or read. Lowercase `r` toggles read/unread. Articles and read state are saved immediately to `$XDG_DATA_HOME/praeco/cache.sqlite3` (default `~/.local/share/praeco/cache.sqlite3`). Normal launch does not fetch feeds. The newest 15 entries per feed are retained, even if unread. A failed feed keeps its last usable cache; `!` flags the failure. Press **`e`** for a scrollable view of all current feed failures and recent session errors; `h`/Esc returns and `R` retries.

Use `--urls FILE` and `--cache FILE` to override paths. `--update` is suitable for cron and returns a nonzero exit status if any source fails. The TUI picks up committed updates; an open article stays unchanged until you go back. No original pages or playable media are downloaded. Visible photos display in place within articles by default; use `--no-images` for text and links without image downloads.

The subscription file also accepts local RSS/Atom files:

```text
# Local
/home/you/feeds/news.xml "Saved news"
./feeds/blog.atom
"./feeds/feed with spaces.xml" "Local blog"
file:///home/you/feeds/another.xml
```

Relative paths resolve from the subscription file's directory, not the working directory. Quote paths containing spaces; `~` and environment variables are not expanded. Refresh with `R` or `--update` to reread local files. They use the same persistent cache and retention rules as web feeds.

Existing Praeco caches upgrade atomically to schema 3 on first use, preserving articles and read state. Back up before upgrading; older binaries cannot read the upgraded cache. List browsing loads metadata only, articles load on demand, and reader wrapping is cached rather than recomputed on every scroll.

See [live mode, storage, and cron details](docs/LIVE.md) for the implemented contracts and remaining limits.

## Try the offline draft

Requires Rust 1.90+ and an interactive terminal. The UI inherits the terminal's default background, preserving terminal transparency even on selected rows. Selection uses a marker, accent color, and bold text, not a background fill. The foreground palette uses warm parchment, taupe, rust-orange, and ochre inspired by the supplied painting/desktop references. A dark terminal works best with this draft palette; colors, spacing, and bindings remain open for feedback.

```sh
cargo run -- --demo
```

The draft has three dedicated screens:

1. **Sources:** centered rust/gold block-art **P** with the Praeco wordmark (compact title below 60 × 24), centered `# Heading` sections (one style, no nesting), single-height rows, aligned unread/total counts and titles, hybrid numbering (selected row absolute; others relative).
2. **Entries:** one source's titles, unread dots, dates, and hybrid numbering, all on uniform single-height rows. Entries and articles keep the compact centered **Praeco** title. There are no top metadata labels, persistent footer hints/draft counters, nested indentation, or blank section spacers. A temporary bottom prompt appears only for find input, pending commands, or action notices.
3. **Reader:** a centered, underlined article title with the publication date beneath it (`Undated` when unavailable), and scrolling text using the terminal width with two-column side gutters. Paragraphs reflow to the available width without import-time hard wrapping. Numbered links appear only after the article body, including the original URL, content links, and attachments. No source label or rule.

It uses 40 synthetic sources across eight sections, with 261 retained entries and 172 initially unread entries. The larger library exercises scrolling, long/Unicode names, empty feeds, and fully read sources. No server, config setup, or network connection is needed to try it. Nothing is saved on exit.

### Keys

| Keys | Draft action |
| --- | --- |
| `j` / `k`, `↓` / `↑` | Move or scroll |
| `l` / `Enter`, `→` | Open source / read entry |
| `h` / `Esc`, `←` | Back one level; at sources, stay there |
| `q` | Quit directly from any screen, including help |
| `r` | Entries/reader: toggle the selected entry read/unread. Sources: mark all cached entries read if any are unread, otherwise mark all unread. In lists, then move down one row. |
| `/` | Search the current list's titles or the current article; highlight all matches |
| `n` / `N` | In confirmed search mode: next / previous match; otherwise next / previous unread item |
| `3j`, `2k` | Counted movement; headings do not count |
| `gg` / `G`, `Home` / `End` | First / last row, or top / bottom |
| `Ctrl-D` / `Ctrl-U` | Move/scroll eight rows |
| `PgDown` / `PgUp` | Move/scroll ten rows |
| `?` | Open help; `h`, `Esc`, `?`, or Enter returns |
| `e` | View error details; `j`/`k` or page keys scroll, `h`/Esc/`e` returns |
| `R` | Refresh all subscriptions in live mode; unavailable in `--demo` |
| `o` / `O` | Open the original URL with `xdg-open`; configurable in `config.toml` |
| `Ctrl-C` | Quit, including while typing a find query |

Opening an entry marks it read; highlighting does not. `n`/`N` skip read items and wrap within the current list, excluding the selected item. In lists they only move selection; in the reader they open the unread article, mark it read, and reset scrolling. If no other unread item exists, selection stays put. While a confirmed `/` search is active, these keys cycle search matches instead and never change read state; Esc returns them to unread navigation. Toggling read/unread with `r` moves down one row in source and entry lists, stopping at the last row. In the reader, the article and scroll position stay unchanged. A failed save leaves selection in place so `r` can be retried. In the source list, `r` marks all cached entries read if any are unread; if all are read, it marks them all unread. Counts update immediately, other feeds are untouched, and both states survive refresh/restart. Going back preserves each source's selected entry and list viewport.

**Search:** `/` enters a dedicated search mode in the current view. Type a literal, case-insensitive query to highlight all matching text, including offscreen list titles or article text. The active occurrence has a brighter highlight. Enter confirms the query without leaving search mode; `n`/`N` cycle occurrences with wraparound, scrolling to offscreen matches. Esc then clears highlighting and leaves you at the current match. While typing, letters (including `n` and `q`) enter query text, and Esc cancels/restores the starting position. Press `/` again to edit a new query, or Enter again to open the selected list item. Search never filters items or marks entries read merely by visiting a match. Ctrl-C always quits.

The interface renders down to 20 × 6, though small windows may clip content. Only smaller terminals display a resize message; `q`/Ctrl-C still work.

## Link actions

Create `~/.config/praeco/config.toml` (or `$XDG_CONFIG_HOME/praeco/config.toml`):

```toml
[actions.V]
command = ["mpv", "--", "{url}"]

[actions.o]
command = ["xdg-open", "{url}"]
mode = "background"
```

Press **`V`** on an entry or article to send its original URL to mpv. In an article, **`2V`** uses numbered link `[2]` instead. Keys are case-sensitive; you can configure `v` and `V` differently. Commands receive the URL as one argument, never as shell source. An immediate **Opening link in mpv…** notice acknowledges the key, including during silent foreground startup. Background actions confirm the program started; they cannot detect when its page/media finishes loading. Foreground is the default: the reader returns when the program exits. Background commands keep reading active. Actions alone never mark an entry read.

The settings file is optional; `o`/`O` default to `xdg-open` in the background. Use `--config FILE` to override the path, restart after edits, and see `?` for configured keys. Core navigation/search keys are reserved. Demo/headless mode never launches programs. See [link actions](docs/LINK-ACTIONS.md) and the [complete example](docs/config.example.toml) for validation, terminal handoff, and error behavior.

## Images

```sh
cargo run                 # Photos display in place as you read
cargo run -- --no-images  # Text and links only; no image downloads
cargo run -- --images     # Explicitly enable the default inline images
```

Photos display automatically at their original position in the article, replacing `[photo]` links and image placeholders rather than adding a separate caption/URL. Other text and numbered links stay in place. Images scroll with the text and are cropped at viewport edges. Reserved image slots keep text from jumping when downloads finish. Enclosures/thumbnails without a body position appear after the body. Cached downloads work offline; loading failures show a readable error. Terminal graphics detection is deferred until an article with images is opened.

Images are part of the article, not a separate mode. **`--no-images`** keeps the original alt text and links and disables image downloads.

Only images explicitly supplied by feed HTML, direct image hyperlinks, image enclosures, or Media RSS content/thumbnails are used; original pages are never scraped. Social-feed `[photo]` links to JPEG/PNG/GIF/WebP resources are recognized too, including older cached articles: their image metadata and positions are recovered when opening them, without a feed refresh. PNG, JPEG, GIF and WebP are supported (animations show the first frame). `ratatui-image` detects Kitty, Sixel, or iTerm2 graphics and falls back to colored Unicode half-blocks when no graphics protocol is available. Actual protocol support depends on the terminal and tmux configuration.

**Privacy:** visible article images load by default and may disclose your IP address and image views to publishers/trackers. Use **`--no-images`** to prevent these requests; alt text and links remain readable. Only visible inline images are requested, not the entire feed library. Leaving an article does not cancel an already-started download. `--demo` and `--update` always remain image-network-free and reject explicit `--images`.

Downloads, decoding, resizing and terminal encoding run on a background worker. Requests have a 5-second connection timeout, a 10-second overall download timeout, and the feed loader's safe HTTP(S)-only redirect policy, with an 8 MiB response limit, 8192-pixel dimension limit, 16-megapixel limit, and decoder allocation limits. Up to 64 deduplicated images are recorded per article. The best-effort disk cache lives beside the SQLite file as `<cache-file>.images/` (normally `cache.sqlite3.images/`), holds at most 64 MiB / 128 images, and evicts least recently used files. Cached images work offline; deleting this directory clears them. An unwritable cache does not stop rendering. A bounded in-memory cache reuses scaled canvases and encoded slices while scrolling. Very large terminal viewports are resource-limited.

## Current limits

- No original-page scraping, embedded player, stars, or global search. Playback and URL opening belong to configured external programs.
- Subscription edits take effect after restarting; no hot reload or in-app editing.
- No HTTP validators/conditional requests, automatic startup refresh, or built-in scheduler.
- Updates fetch sources sequentially, with bounded HTTP requests on a background worker. Quitting does not wait for network work; completed feed transactions remain saved.
- `--demo` remains fully offline, using an embedded fixture projection and in-memory read state. Its fictional `.test` URLs are never fetched. The live reader uses `feed-rs`, `html2text`, and SQLite instead.

## Synthetic data

See [`fixtures/README.md`](fixtures/README.md): 40 Atom sources (314 original entries), a refresh snapshot, Markdown-heading URLs, separate read-state seed, and the embedded UI projection.

```sh
python3 scripts/generate-fixtures.py --check
# Regenerate after editing the generator:
python3 scripts/generate-fixtures.py
```

## Develop

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
python3 scripts/test_link_actions.py  # temporary local feeds + fake programs in a PTY
python3 scripts/test_generate_fixtures.py
```

Tests cover config validation, literal URL arguments, foreground/background execution, PTY terminal restoration (including child Ctrl-C), fixture counts, navigation, read behavior, selection preservation, finding, rendering, RSS/Atom/HTML parsing, bounded HTTP and normalization failures, cache migrations/ownership, lazy body loading, restart durability, updater/TUI coordination, error diagnostics, help reachability, long-article scrolling, and reader-layout reuse. All original audit correctness probes are permanent regressions in `src/regressions.rs`; `python3 scripts/audit.py` runs them with release-mode timing measurements. HTTP tests use loopback servers; no public network or real terminal is required.

## Design documents

- [Code audit: confirmed bugs, measurements, and reproduction checks](docs/AUDIT.md)
- [Product specification](docs/PRODUCT.md)
- [Subscription-file design](docs/SUBSCRIPTIONS.md)
- [Configurable link actions](docs/LINK-ACTIONS.md)
- [Screen sketches and draft choices](docs/SCREENS.md)
- [Newsboat navigation reference](docs/NEWSBOAT-REFERENCE.md)
- [Architecture boundaries](docs/ARCHITECTURE.md)
- [Roadmap](docs/ROADMAP.md)

The offline draft remains useful for UI feedback without changing a real library.
# Praeco
