# Newsboat navigation reference

Research from Newsboat's upstream GitHub documentation and source, to inform Praeco's design rather than copy its defaults blindly. No Newsboat code was copied into the application.

Reference tree: `15794f9306e77def4400acb87126eeaea9b3ea41`. Links below are pinned to that revision. This describes upstream defaults, not the author's personal Newsboat configuration.

## Sources read

- [First steps / three views](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/doc/chapter-firststeps.asciidoc)
- [Operations and documented keys](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/doc/keycmds.dsv)
- [Actual key defaults and context masks](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/src/keymap.cpp)
- [Binding configuration](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/doc/chapter-configuration.asciidoc)
- [URL-file tags and custom titles](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/doc/chapter-tagging.asciidoc)
- [Configuration options](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/doc/configcommands.dsv)
- Title-jump handling in [feed list](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/src/feedlistformaction.cpp) and [entry list](https://github.com/newsboat/newsboat/blob/15794f9306e77def4400acb87126eeaea9b3ea41/src/itemlistformaction.cpp).

## Relevant findings

| Behavior | Newsboat upstream | Implication for Praeco |
| --- | --- | --- |
| Navigation structure | Feed list → article list → article | Keep the hierarchy, not the three-pane experiment |
| Open | `Enter` | Keep; add `l` as the primary Vim-style equivalent |
| Back/quit | `q` returns to the preceding dialog, quitting at the root | Separate these: `h` back, `q` quit |
| Immediate quit | `Q` (`hard-quit`), without confirmation | Desired everyday behavior belongs on `q` |
| Browser | `o` opens a URL; `O` opens and marks an article read | Decide Praeco's exact case/marking semantics explicitly |
| Search | `/` searches article titles/content across all feeds from the feed list, or within one feed from its entry list | Do not inherit this meaning for `/` |
| Title jump | `goto-title` finds an item by case-insensitive title substring; unbound by default | Closer to the desired local `/` interaction |
| Update | `r` selected feed; `R` all feeds | Praeco uses lowercase `r` to toggle read/unread and uppercase `R` for library-wide refresh |
| Read toggle | `N` toggles the selected article's read state | Do not confuse with `A`, which marks a whole feed read |
| Unread movement | `n` / `p` next/previous unread | Consider separately from Vim's `n` / `N` find-repeat convention |
| List movement | Arrow/page/Home/End operations; bindings can be customized by context | Define consistent Vim defaults rather than copying every context's bindings |
| Help | `?` | Useful familiar convention; not yet a finalized Praeco binding |
| Organization | URLs plus tags; tags filter feeds; `"~Title"` overrides a feed title | This is not a file of persistent visible section dividers |
| Source order | `feed-sort-order` defaults to `none` | Praeco's added requirement is visible grouping, not a claim that Newsboat cannot preserve URL order |

The docs sometimes print keys in uppercase typography; `src/keymap.cpp` distinguishes actual lowercase and Shift bindings. For example, `q` and `Q` are different actions.

Vim-like bindings can be configured with `bind` per view. New-style bindings support sequences such as `gg`, context lists, operation lists, and descriptions. That flexibility is a reference, not a requirement to implement Newsboat's entire binding language.

A local title jump already exists upstream; Praeco's opportunity is to make the intended local navigation discoverable and natural by default, not claim the underlying idea is absent.

Newsboat also supports a configurable browser/pager and a `pipe-to` operation. This supports the general Unix-composition direction, but Praeco should specify a smaller, safe external-command contract rather than adopt all its shell/configuration semantics.

## Design follow-up

- Lowercase `r` toggles the selected entry read/unread. In Sources it marks the feed read if any cached entries are unread, otherwise all unread. Uppercase `R` refreshes the library; no individual-feed refresh is needed. `o`/`O` now default to background `xdg-open`, independently configurable through case-sensitive `config.toml` link actions; neither marks read.
- Incorporate relative source/entry list numbers; selected-row styling and count motions remain to be reviewed.
- `/` enters a local search mode with highlighted occurrences in the current list or article. Enter confirms; `n`/`N` cycle matches until Esc exits. Outside search mode these keys retain next/previous unread navigation.
- Keep back, quit, and text-entry behavior unambiguous.
- Keep contextual actions and help accurate without proliferating dialog types.
- Borrow interaction ideas while retaining the Rust/Ratatui project, unless a literal fork of Newsboat's codebase is explicitly chosen instead.
