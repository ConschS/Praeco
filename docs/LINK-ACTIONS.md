# Link actions

Keep subscriptions in `urls`. Put program/key settings in
`$XDG_CONFIG_HOME/praeco/config.toml`, falling back to
`~/.config/praeco/config.toml`. The default file is optional. Use
`praeco --config /path/to/config.toml` to select a different file; an explicitly
selected file must exist. Restart Praeco after editing.

Start with [config.example.toml](config.example.toml):

```toml
[actions.v]
command = ["mpv", "--", "{url}"]

[actions.V]
command = ["mpv", "--no-video", "--", "{url}"]

[actions.o]
command = ["xdg-open", "{url}"]
mode = "background"
```

## Using a binding

- In an entry list or article, press `v` to send the original article URL to mpv.
  `V` is a different, case-sensitive binding; here it plays audio only.
- In an article, prefix a key with a link number: `2v` sends the URL printed as
  `[2]` to mpv. `1v` uses `[1]`; a key without a number uses the original URL.
- Pressing a binding immediately shows **Opening link in mpv…** (using your
  configured program's name), before starting the program. Foreground handoff
  repeats this on the program's terminal so it remains visible during silent
  startup. Background actions show **Started mpv — loading happens in the
  external app**; foreground actions show **Returned from mpv** on return.
  These acknowledge launch, not successful page loading or playback.
- A binding alone does not open the article inside Praeco or mark it read.
- Programs do not run while typing a search, during confirmed search mode, or
  from help/error views. Esc leaves search before using an action key.
- The source list asks you to select an entry first. Missing links and launch
  failures produce notices; `e` shows error details.
- `?` lists your configured keys and programs.

Without settings, `o` and `O` both use `xdg-open` in the background. Configured
bindings override individual defaults or add otherwise-unbound printable keys,
including `v` and `V`. Navigation/search/quit keys and count digits are reserved;
a conflicting binding is rejected with an explanation rather than hiding a
core action. General key remapping, multi-key sequences, and modifier bindings
are not implemented.

## Program arguments and safety

`command` is an argument list, **not a shell command string**. Its first string
names the executable; each remaining string is one argument. Include exactly
one standalone `"{url}"` argument. Praeco replaces it with one validated HTTP(S)
URL, with no shell interpolation or word splitting. URL credentials and other
schemes are rejected.

Executables can be names on `PATH` or absolute paths. `~`, environment variables,
shell pipelines, and redirects are not expanded. Arguments otherwise remain
literal, and relative file arguments use Praeco's working directory. For a tool
that requires stdin or a pipeline, write your own helper executable and pass it
`"{url}"`; do not use the URL as shell source. Configured programs must already
be installed. The config is trusted local code-execution configuration, not
something a feed can supply.

## Foreground versus background

- `mode = "foreground"` is the default for a configured action. Praeco leaves
  raw/alternate-screen mode and gives the program stdin/stdout/stderr. When it
  exits, Praeco restores the reader and its position, including after a missing
  executable or nonzero exit. Terminal image encodings are refreshed on return.
  While the program runs, its own input/quit bindings apply. Ctrl-C interrupts
  the foreground program without killing Praeco.
- `mode = "background"` keeps Praeco interactive. The child's stdin, stdout, and
  stderr go to `/dev/null` so they cannot corrupt the TUI. Praeco polls/reaps the
  child and reports nonzero exits in `e` (not captured program output). At most
  16 such processes may run at once. Already-launched background programs are
  left running when Praeco quits.

Settings are validated before entering the TUI: unknown fields, malformed TOML,
invalid keys/commands, and unsupported modes fail with the config path in the
error. Files are limited to 64 KiB, with at most 64 configured actions and 64
strings per command. `--demo` never launches programs or loads personal
settings. `--update` does not load settings or launch programs; explicit
`--config` is only accepted in the live interactive reader.

Validation: `cargo test` covers parsing, key modes, URL safety, read-state isolation,
and child errors. `cargo build && python3 scripts/test_link_actions.py` exercises
real PTY handoff, safe arguments, numbered/background actions, missing programs,
child Ctrl-C, and terminal restoration using only temporary local fixtures.
