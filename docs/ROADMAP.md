# Roadmap

The [product specification](PRODUCT.md) is the scope reference. The fixture UI now also supports live RSS/Atom fetching and durable storage. [LIVE.md](LIVE.md) records the selected configuration, identity/retention, SQLite, and update-coordination contracts.

## Existing experiment

- [x] Initialize a Rust/Git project with Ratatui and Crossterm.
- [x] Build an offline three-pane demo with fictional content.
- [x] Exercise action tests, rendering, resize, and terminal restoration.

That initial experiment predated the agreed workflow and has now been replaced by a hierarchical UI draft. Its stars, filters, and pane navigation were removed rather than carried forward as requirements.

## 0 — Finish outlining the product

- [x] Agree on a clean, hierarchical subscription → entry → content flow.
- [x] Establish user-owned subscription order with only `# Heading` sections and optional quoted display names; no nested headings.
- [x] Establish back/open/quit distinctions, open-to-mark-read, and lowercase `r` for marking one highlighted entry read.
- [x] Require hybrid list numbering: selected row absolute, other rows relative. Count motions remain open.
- [x] Define `/` as contextual finding rather than library-wide search.
- [x] Limit content to what the feed provides; no original-page scraping.
- [x] Set retention to the newest 15 entries per source, discarding unread entries too.
- [x] Require library-wide manual and external cron-driven updates; no individual-source refresh action.
- [x] Establish Unix-style delegation to user-selected external programs.
- [x] Record images as a desired follow-up after the text reader works.
- [x] Generate a deterministic synthetic Atom library, refresh snapshot, URL sample, and separate reading-state seed.
- [x] Draft the first subscription-screen sketch using the synthetic data.
- [x] Build a runnable first draft of the source/entry/content screens for feedback.
- [x] Revise lists to uniform single-height rows, centered flat section headers, and aligned count/title columns.
- [x] Center the Praeco title, remove top metadata/permanent footer bars, and switch to the reference-inspired rust/ochre/parchment palette without background fills.
- [ ] Review the actual draft's margins, section styling, numbering, input behavior, and status presentation.
- [ ] Finish the remaining configuration grammar and complete keymap/find behavior.
- [x] Specify and implement `config.toml` link actions with safe arguments and foreground/background terminal handoff.
- [x] Resolve initial cache ordering/identity and concurrent update/quit behavior (see LIVE.md).
- [x] Choose SQLite, bounded blocking HTTP on a worker, and shared headless refresh.

**Done when:** behavior and scope are clear enough that implementation choices follow from them rather than inventing them.

## 1 — Implement the agreed interaction with fixtures

- [x] Replace pane cycling with the three explicit navigation levels.
- [x] Display fixture-file-defined sections/names in user order through a generated projection.
- [x] Add unread indicators, hybrid list numbering, and retained per-source selection/viewports.
- [x] Open entries into a dedicated reading screen and mark them read.
- [x] Add lowercase `r` read/unread toggling (whole highlighted feed in Sources; selected entry inside a feed), durable state changes in both directions, and current-list title finding.
- [x] Add dedicated `/` search mode with all-match highlighting, Enter confirmation, `n`/`N` match cycling, and Esc exit in lists and articles. Outside search, `n`/`N` navigate unread items.
- [x] Draft centered title/source/rule/margin presentation.
- [x] Test hierarchical quit, resize, finding, read state, and empty states.
- [ ] Get user feedback before treating the draft's visual/input details as settled.

**Done when:** the fixture-based app demonstrates the actual agreed reading loop, not an unrelated dashboard.

## 2 — Deliver the durable RSS/Atom reader

- [x] Load real subscriptions from the authoritative user file.
- [x] Add persistent content/read state using SQLite WAL.
- [x] Parse RSS/Atom and normalize feed-provided content safely.
- [x] Provide explicit `R` refresh and a headless `--update` command for cron.
- [x] Share identity/merge/retention rules across both update paths.
- [x] Enforce the 15-entry limit, including unread eviction.
- [x] Reflect external updates in an open TUI; defer reader reload until returning to lists.
- [x] Add default browser actions and configurable original/numbered-link programs; preserve read state and disable launches in demo/headless mode.
- [x] Test restart durability, repeated refresh, overlapping updater/TUI access, and failures.

**Done when:** a real source can update, be read offline, be marked read, survive restart, and hand a link to the user's chosen external tool. A broken source must not prevent reading the remaining cache.

## 3 — Make the Linux release usable by others

- [ ] Document configuration, keys, cron setup, external tools, data location, and backup.
- [x] Use XDG user-local config/data paths with explicit overrides.
- [ ] Test clean installation and upgrades without losing reading state.
- [ ] Provide clear empty-library and invalid-configuration guidance.
- [ ] Decide distribution and licensing before public release or sale.

**Done when:** another Linux user can install, configure, update, read, and troubleshoot Praeco without reading its source.

## Images

- [x] Detect terminal graphics protocols with `ratatui-image`; fall back to Unicode half-blocks.
- [x] Display feed-provided photos inline by default, replacing placeholders/resource links in place. No separate image mode or key binding; `--no-images` disables loading. Never scrape pages.
- [x] Preserve alt text/links, bounded downloads/decoding, background loading and a bounded disk cache. Demo and headless updates never fetch images.
- [x] Interleave images with the article's scrolling text, including partial viewport clipping and multiple visible images.

Structural image positions and fixed-size reservations preserve text order and prevent late downloads from moving the prose.

## Not on the committed roadmap

Stars/bookmarks, global search, OPML, in-app subscription editing, cloud sync, remote reader services, built-in playback, or a plugin system. Revisit only with a concrete need. Full-page scraping is outside the agreed product boundary.

## Next step

Try a real library using [LIVE.md](LIVE.md), or run `cargo run -- --demo` for UI feedback. Remaining work includes final UI/keymap feedback, packaging/upgrades, and release decisions. Inline images are implemented; hands-on compatibility testing across terminals remains useful.
