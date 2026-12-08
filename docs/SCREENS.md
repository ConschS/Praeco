# UI draft — compact list revision

Run `cargo run` to review the current draft. These text examples describe structure, not a final theme. Source names/counts come from the [synthetic library](../fixtures/README.md). The source sketch shows its original first eight feeds; the demo now has 40 sources across eight sections to exercise scrolling.

## Sources

A centered slab-serif **PRAECO** wordmark sits above the grid, taking cues from dimensional terminal brand headers. The four-line face is rasterized serif typography, not improvised box-drawing letters. Earthy brick-red and aged-copper lettering shades into restrained warm highlights across the strokes and serifs, inspired by the reference. Reduced green keeps the midtones red rather than orange; low blue avoids a pink cast. A single low-contrast brown shadow follows the actual half-block contours, offset one column right and only half a text row down. Face and shadow are composited per half-cell, so shadow remains visible beside partial face blocks instead of being incorrectly discarded. Two occupied halves can have different colors; empty halves and letter counters remain transparent. The shadow does not inherit the face's changing shades. The whole mark is 45 columns wide and five rows tall, plus one quiet row underneath—no oversized monogram or duplicate label. The sketches below omit the shadow. The same terminal-native design appears on sources, entries, and articles at terminal heights of at least 24 rows; shorter terminals retain a one-line Praeco title. No Sources/unread/source-count masthead labels, persistent hint/footer/draft counters, nested indentation, or blank section spacers. Lists use the terminal width instead of a centered narrow panel.

```text
          ▀██▀█▄ ▀██▀█▄    ██▄   ▀█▀▀▀   ▄▀▀█▄  ▄█▀▀█▄
           ██ ██  ██ ██   ▄▀██    █▄▄▄  ██     ██   ██
           ██▀▀   ██▀█    █▄▄██   █     ██     ██   ██
          ▄██▄   ▄██ ▀█▄ ██  ██▄ ▄█▄▄▄█  ▀█▄▄▀  ▀█▄▄█▀

                                                            World
  2   ●     (6/8) World Dispatch – News
  1         (0/5) City Desk – News
                                                             Tech
  3 › ●   (10/15) Systems Notebook – Blog
  1   ●     (4/6) Small Web Letters – Blog
  2   ●     (4/5) The Workshop – Video
                                                              UBC
  3   ●     (4/6) Campus Bulletin – Bulletin
  4   ●     (3/4) Research Field Notes – Blog
                                                            Other
  5         (0/0) A Quiet Source – Blog
…
```

- Heading text is right-aligned at the list's right margin, bright, bold, and underlined using a terminal text attribute (not visible in this plain-text sketch). Only the letters are underlined, not the surrounding whitespace. There is no separate rule or spacer row; headings and feeds are uniformly single-height.
- Only `# Heading` is accepted in the subscription format; no `##`/`###` levels.
- Each source is one row. Its title starts in the same column as every other source title.
- Unread/total counts are grouped beside the titles, not detached at the right edge.
- The selected row has its absolute source number; all other source numbers are relative. Heading rows are unnumbered, skipped by movement, and excluded from these distances.
- `›` and accent/bold text identify selection without a background fill. The unread dot is independent of selection.
- Whitespace below a short library is unused terminal space, not extra row padding. Long lists scroll.
- `r` marks the highlighted feed read if any cached entries are unread; if all are read, it marks them all unread. Counts change immediately and other feeds/selection remain unchanged. Inside that feed, `r` toggles only the selected entry's read/unread state.

## Entries

The entry list uses the same centered serif wordmark and fixed-height grid, with no permanent footer or metadata masthead. Dates use the abbreviated month and zero-padded day (for example, `Dec 02`). Dates precede titles in a fixed-width column so the title column remains uniform across the viewport. Missing or invalid dates show `—`.

```text
          ▀██▀█▄ ▀██▀█▄    ██▄   ▀█▀▀▀   ▄▀▀█▄  ▄█▀▀█▄
           ██ ██  ██ ██   ▄▀██    █▄▄▄  ██     ██   ██
           ██▀▀   ██▀█    █▄▄██   █     ██     ██   ██
          ▄██▄   ▄██ ▀█▄ ██  ██▄ ▄█▄▄▄█  ▀█▄▄▀  ▀█▄▄█▀

  1 › ● Oct 21 One key to quit, one key to go back
  1   ● Oct 20 Relative numbers belong beside the list
  2     Oct 19 A long article for checking margins and scrolling
  3   ● Oct 18 Let the user choose their video player
…
```

`r` toggles the selected entry read/unread without moving selection or reader scrolling. Opening also marks read and changes to the dedicated reader. Back preserves each source's selected entry and viewport. Rows never wrap or acquire variable heights.

## Reader

The article view is a minimal reading surface: a centered Praeco wordmark at the top, then the centered, underlined article title, its publication date centered directly underneath (`Undated` when unavailable), and the body separated by whitespace. Wrapped title lines are centered and underlined too. No top URL, source, content-type label, or rule. Text uses the available terminal width with only two-column gutters on either side; there is no fixed-width cap. The wordmark, title, date, body, and links share one scrolling surface.

```text
          ▀██▀█▄ ▀██▀█▄    ██▄   ▀█▀▀▀   ▄▀▀█▄  ▄█▀▀█▄
           ██ ██  ██ ██   ▄▀██    █▄▄▄  ██     ██   ██
           ██▀▀   ██▀█    █▄▄██   █     ██     ██   ██
          ▄██▄   ▄██ ▀█▄ ██  ██▄ ▄█▄▄▄█  ▀█▄▄▀  ▀█▄▄█▀

         One key to quit, one key to go back
                     Oct 09, 2026

  One key to quit, one key to go back. This is fictional full-text
  content for testing a focused RSS reader.

  A small, predictable interaction

  The reader chooses a source, opens an entry, and reads.
  Highlighting is not opening; going back is not quitting.
  …
```

A numbered **Links:** section follows the article body and scrolls with it; it is not a fixed footer. The original URL is `[1]`; content links, image references, and Atom attachment/related links follow in encounter order without duplicates. HTML/XHTML links retain their text with matching `[n]` references; plain-text URLs are collected too. No resources are fetched or launched.

Actual wrapping depends on width; prose is not hard-wrapped during import. The Praeco wordmark, article title, and date scroll away with the body and links; `gg` brings them back. URLs appear only in the scrollable links section. During a refresh, a separate bottom bar shows the active feed and queue position (`Fetching 2/40 · Feed name (URL)`) across all screens, independently of temporary notices and find input. The article's own content headings are unrelated to subscription headings; the `#` restriction applies to the URLs file.

## Preserved behavior and remaining feedback

- The painting/desktop references inform a warm foreground palette: parchment text, stone/taupe metadata, rust-orange accents, and bright ivory-gold headings. The Praeco title, section labels, and article headings are bold and brighter than body text, never muted or dimmed. No green accent remains.
- Empty space inherits terminal defaults, including transparency. The logo uses foreground/background pairs only to encode two differently colored, opaque half-pixels in one cell, never to fill gaps. Selection uses foreground styling, not a filled band.
- `/` enters search mode in the current list or article, highlighting all matching text without filtering. Enter confirms and retains highlights; `n`/`N` cycle occurrences with wraparound and scroll to offscreen matches. Esc clears highlights and exits at the current position. While typing, letters (including `n` and `q`) enter text and Esc cancels/restores the starting position; Ctrl-C always quits. Outside search mode, `n`/`N` retain unread navigation (select in lists, open/mark read in the reader).
- `3j`/`2k`, `gg`/`G`, arrows, page keys, and Ctrl-D/U are available as draft bindings.
- There is no permanent footer. A temporary bottom row appears only for a find query, pending count/command, or action notice. It disappears when that interaction ends; no draft label, position counter, key-hint bar, or scroll percentage remains. Full help is still available on `?`.
- Data is synthetic and not saved. No runtime feed/config parser, refresh, external launching, or images yet.

Review density, contrast, heading weight, column widths, and the reader separately. A compact list should not require a cramped article view.
