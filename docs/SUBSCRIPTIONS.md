# Subscription file

The live app now parses this format, including local RSS/Atom paths and `file://` URLs. Relative paths resolve from the subscription file's directory, and paths with spaces can be JSON-quoted. See [LIVE.md](LIVE.md) for implemented paths, JSON-escaped names, validation, duplicates, and restart-only reload behavior. The historical proposals below are superseded where that contract makes a choice.

## Agreed shape

An editable file owns source order and grouping. There is **one heading style: `# Heading`**. No square-bracket sections, `##`, `###`, or nested groups. A quoted display name after each feed URL is optional.

```text
# World
https://feeds.bbci.co.uk/news/world/rss.xml "BBC World – News"
https://example.org/local/feed.xml "City Desk – News"

# Tech
https://blog.rust-lang.org/feed.xml "Rust – Blog"
https://example.org/personal-blog/feed.xml "Alex – Blog"
https://example.org/channel/feed.xml "The Workshop – YouTube"

# UBC
https://example.org/ubc/feed.xml "UBC – Bulletin"
https://example.org/research/feed.xml "Research Field Notes – Blog"
```

The `example.org` URLs are placeholders. `# Heading` declares a section, not a comment. All sections have the same presentation and feeds remain in file order.

Use `Who/What – Channel` for quoted display names: the person, organization, or publication first, then an en dash and the channel/type (`Blog`, `YouTube`, `News`, etc.). For example: `"Augustin Hadelich – YouTube"`. Keep this in the display name, not the URL itself.

Without a quoted name, use the feed's title, falling back to its URL until a title is available. A custom name overrides display text, not source identity; channel labels are not inferred automatically.

The synthetic library in [`fixtures/urls`](../fixtures/urls) follows this shape. The live app parses it directly when explicitly passed with `--urls fixtures/urls`; start the loopback fixture server first. Use a separate `--cache` path to keep test data out of a personal library.

## List presentation

- Right-align each heading at the source list's right margin and underline only its text using the terminal underline attribute. No separate rule or spacer row; headings and feeds each occupy one row.
- All headings use the same style. Do not create different nesting levels, indentation, or extra navigation screens.
- Every source occupies one row, with consistent columns: number, selection marker, unread indicator, unread/total count, title.
- Titles start in the same column. Counts appear together on the left, not detached at the far edge.
- Do not add blank spacer rows before/after headings or sources.
- Headings have no numbers, cannot be selected, and do not count toward relative distances or movement.
- The selected source shows its absolute position; other sources show relative distances.
- Blank lines in the file help editing but do not produce blank UI rows.
- Refreshing cannot rearrange sources or sections.

Key/external-tool settings now live separately in `config.toml`; see [link actions](LINK-ACTIONS.md) and [config.example.toml](config.example.toml). The `urls` grammar is unchanged.

## Details still to approve

- Keep an `urls` file separate from key/external-tool settings.
- Location: `$XDG_CONFIG_HOME/praeco/urls`, falling back to `~/.config/praeco/urls`, with an explicit override.
- Allow URLs before the first heading, with no invented section. The draft data model supports this.
- Accept HTTP(S) feed URLs, local `file://` URLs, and absolute/relative filesystem paths. The generated fixture URLs still use a loopback HTTP server; local files can be subscribed directly instead.
- Define comments/disabled-source syntax separately. Do not reuse `#`, which means a heading; a hash within a URL is not a comment either.
- Finalize escaping, repeated/empty sections, duplicates, reload, and removal behavior.
- No shell evaluation, query feeds, or per-source retention counts in the initial grammar.

## Proposed validation/reload behavior

- Reject nested-heading syntax with a line-numbered explanation rather than silently flattening it. The fixture generator already does this; a runtime parser remains future work.
- Validate the full file before replacing the active layout, preserving the last good layout/cache on errors.
- Explain exact duplicate URLs with both line numbers rather than silently merging them.
- Moving or renaming a source must not reset its cache/read state.
- Removing a source removes it from the active list on successful reload; cached-data deletion policy is still undecided.
- A missing/empty file should give useful setup guidance, not fictional subscriptions or a crash.

## Relationship to Newsboat

Basic untagged URLs carry over, but arbitrary Newsboat files are not automatically compatible. Tags, `"~Title"`, query feeds, and hidden feeds require an explicit migration decision. In particular, Newsboat's `# comment` becomes a heading in this format and must not be silently reinterpreted during import.

This is a small line-oriented subscription format, not a general Markdown document. `# Heading` is its only heading form.
