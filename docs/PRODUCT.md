# Product specification — agreed direction

This document records the agreed product direction. The [live reader](LIVE.md) now loads subscriptions, fetches RSS/Atom, and saves content/read state in SQLite. The fixture-based UI remains available through `--demo`. Configurable external link actions are implemented; see [LINK-ACTIONS.md](LINK-ACTIONS.md). See [LIVE.md](LIVE.md) for the selected storage, ordering, configuration, and concurrency contracts; older open-design notes below are historical where superseded by that implementation.

## Purpose

Build a great RSS/Atom reader for Linux: clean, elegant, predictable, and comfortable with Vim-style navigation. Newsboat is a useful workflow reference, but its presentation, limited visible organization, and awkward navigation/exit behavior are the frustrations to address.

Praeco handles subscriptions, feed updates, and reading. Other programs handle their own specialties. It is not a browser, video player, full-page scraper, or media platform.

Initially this is personal, single-machine software. The eventual goal is distribution to other Linux users, possibly as a public project or a one-time purchase. License, distribution, and commercial model are undecided; accounts, licensing infrastructure, and synchronization are not current requirements.

## Reading workflow

```text
Subscriptions, with user-defined section headers and unread indicators
    → Entries from one selected subscription
        → Dedicated article/content view
```

1. Launch into the subscription list, not a combined inbox or dashboard.
2. See sources such as blogs, news sites, and YouTube channels in the user's chosen order and sections.
3. Open a source to see its entries.
4. Either mark a highlighted entry read without opening it, or open it to read the feed-provided content.
5. Open the original URL or invoke an external tool when desired.
6. Go back one level, or quit directly from any screen.

There are three navigation levels, **not three simultaneously visible panes**. Opening a source or entry is a deliberate action, not merely moving focus.

## Organization belongs to the user

- An editable subscription/configuration file is authoritative for feed membership, order, and section grouping.
- Section titles such as **World**, **Tech**, and **UBC** use a single `# Heading` form in the subscription file. Display them centered on one row, all in the same style. No `##`/`###` levels or nested groups.
- Source/entry lists must be compact and uniform: single-height rows, aligned title/count columns, and no blank section spacers or indentation. Headings are unnumbered and skipped during movement.
- A quoted display name after a feed URL is optional; otherwise use the feed-provided name.
- Do not automatically categorize, rank, or rearrange sources.
- Show an indicator when a source has unread entries. Exact indicator/count styling remains a visual-design decision.
- The [subscription-file design](SUBSCRIPTIONS.md) records the agreed headings/URLs/names and separates remaining grammar/settings decisions from them.

## Navigation and local finding

| Key | Intended action |
| --- | --- |
| `j` / `k` | Move within the current list; scroll within content |
| `l` / `Enter` | Open the selected source or entry |
| `h` | Go back one level |
| `q` | Quit the application directly from any screen |
| `r` | Toggle the selected entry read/unread; in Sources, mark all cached entries read if any are unread, otherwise all unread |
| `O` | Open the original entry URL in the browser |
| `/` | Find/jump within the current displayed view, not the whole library |
| `n` / `N` | In confirmed search mode, next / previous match; otherwise next / previous unread item |

The complete keymap, including case-sensitive bindings, input-mode behavior, and match navigation, should be specified together before implementation. [Newsboat reference notes](NEWSBOAT-REFERENCE.md) document upstream defaults and useful differences, including its unbound `goto-title` action.

`/` enters contextual search mode: it searches all titles in the current list (including offscreen rows), or text in the current article, never the whole library. Literal, case-insensitive matches are highlighted without filtering; the active occurrence is distinct. Enter confirms the query and retains highlights. `n`/`N` then cycle occurrences with wraparound without opening or marking entries read. Esc exits and clears highlights while preserving the current position. During query entry, letters type text and Esc cancels/restores the original position. A second Enter opens the selected list item.

There must be no multi-step exit ritual. Back navigation and quitting are distinct commands.

Outside search mode, `n`/`N` navigate unread items. They skip the selected item and wrap once within the current scope. In Sources they select a feed with unread entries; in an entry list they select an unread article without marking it read. In the reader they open the unread article in the same feed, mark it read, and reset scroll. With no other unread item, keep selection and report that there is no target.

### Relative list numbers

Source and entry lists should have relative numbers, like Neovim's relative line-number gutter. Other selectable rows show their distance from the selected row; section dividers should not distort those distances. The selected row displays its absolute position, while other selectable rows display relative distances (Neovim's combined `number` + `relativenumber` style). The UI draft supports counts such as `3j` for evaluation; the complete keymap still needs review. Do not assume the article text also needs a numbered gutter.

## Read state and retention

- Opening an entry marks it read.
- Highlighting an entry alone does not mark it read.
- Lowercase `r` is contextual: in the entry list or reader, toggle the selected entry read/unread. In Sources, mark all cached entries of the highlighted feed read if any are unread; otherwise mark all unread. Preserve selection and reader scroll. Explicit unread changes survive refresh and restart.
- Feed-level marking leaves all other feeds unchanged, updates unread indicators immediately, and preserves source/entry selection.
- Read state survives restart for retained entries and survives repeated feed updates.
- Keep the newest **15 entries per feed** on the machine.
- The limit also discards unread entries. Unread status is not a retention exemption.
- The definition of newest, treatment of invalid/missing dates, and whether lightweight state for evicted IDs is retained remain implementation-design questions.
- Stars, bookmarks, notes, archives, and combined All/Unread/Starred views are **not agreed first-version requirements**. Their presence in the demo does not put them in scope.

## Content presentation

- Use a dedicated reading view with title and source at the top, a horizontal rule underneath, and a readable text column with proper margins.
- Clean and elegant presentation is a core requirement, not a final cosmetic pass.
- Center the Praeco title. Do not show persistent top Sources/unread/source-count labels or bottom key-hint/draft/counter bars. Keep help available on demand; temporary prompts/notices may appear during interaction.
- The current visual direction uses warm rust-orange, ochre, taupe, and parchment foregrounds inspired by the supplied painting/desktop references.
- Inherit the terminal's default background and transparency. Do not fill selected rows; use foreground styling and markers. Search mode highlights only matching text with warm background colors.
- Render what the RSS/Atom feed supplies: full content when present, otherwise its summary and link.
- Do not retrieve the original page to extract extra article text, bypass a paywall, or expand a summary.
- A video entry can show its feed-supplied text and link; playback belongs to an external program.

### Images

Photos display inline by default, replacing their placeholders/resource links at the original article position without a generated caption. They scroll with the surrounding text and are clipped at viewport edges. `--images` explicitly enables this default. There is no separate image-viewing mode or image key binding. `--no-images` disables remote image loading. Background loading, bounded disk/memory caches, terminal-capability detection, and Unicode half-block/text fallbacks preserve responsiveness. Only feed-provided image resources are loaded; original pages are never scraped. Demo and headless updates remain image-network-free.

Content handling remains separate from navigation. Structural image positions and stable image reservations keep text order and avoid reflow when downloads complete. The scrolling article is the default image-viewing path; recently viewed images are retained in bounded memory and downloads are cached on disk. Terminal graphics detection happens only when first needed.

## Updates and offline use

- Updates run on an explicit user command or through an external cron schedule.
- Refresh is library-wide. There is no individual-source refresh action. Uppercase `R` refreshes; lowercase `r` is reserved for toggling read/unread.
- A scheduled update must work without the TUI running.
- Both paths update the same local cache and use the same refresh rules.
- An open TUI reflects committed changes without resetting the user's navigation unnecessarily.
- Retained feed content is saved locally for reading without a new fetch.
- No automatic startup refresh or built-in scheduler is currently specified.

## External tools: Unix-style composition

The user chooses tools for opening websites, playing videos, and handling other content. `mpv` is the author's preference, not a required player or a hardcoded product default.

`config.toml` maps case-sensitive character keys to executable/argument lists, with a standalone `{url}` argument and foreground/background mode. Keys operate on a selected entry's original URL; counted keys in the reader select numbered links (`2V` uses `[2]`). `o`/`O` default to background `xdg-open`; configured actions never mark read. Core navigation keys stay reserved, search input/mode never launches tools, and demo/headless mode never executes programs. See [LINK-ACTIONS.md](LINK-ACTIONS.md) for the full contract. External integrations do not turn Praeco into a media player or require a plugin system.

## First usable version

- File-defined subscriptions with visible sections and stable user ordering.
- Hierarchical subscription → entry → reader navigation and the agreed key behavior.
- Unread indicators, open-to-mark-read, and direct mark-read.
- Local contextual finding through `/` and relative list numbering.
- Readable feed-provided text and summaries.
- A durable local cache capped at 15 entries per source, including unread eviction.
- Explicit refresh and a headless update path usable by cron.
- A browser action and a minimal user-configured external-tool integration.
- Useful failures that do not hide cached content or make the interface unresponsive.

## Outside the first version

Full-library search, OPML, in-app subscription editing, bookmarks/stars, sync, remote reader APIs, accounts, embedded playback, plugins, and rich query languages. Full-page scraping is outside the stated product boundary, not an assumed future feature.

## Remaining design work

- Remaining subscription-file grammar details and separation from settings; only `# Heading` and optional quoted names are agreed.
- Visual screen sketches: spacing, section dividers, unread styling, empty/error states.
- Complete keymap and contextual find behavior, including command versus text-entry modes.
- Broader external-action routing beyond explicit original/numbered links, if needed.
- Refresh coordination between cron and the TUI, including exit behavior during updates.
- Retention ordering, entry identity, and handling an open entry that is evicted during refresh.
- Storage/concurrency choices, selected only after these contracts are clear.
