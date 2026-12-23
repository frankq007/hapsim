# sanitize-event-path-asan

Memory-safety reproduction for the shared event sanitizer
`hapsim_sanitize_event_value` in `native/engine/event_sanitize.c` (extracted
by P5-D2 from `runtime_shim.c`; both the launcher's event echoes and the
runtime shim's frame/path lines use it).  This is a manual tool, not an
acceptance gate.

## Why

The P5-D1 review found the small-cap truncation branch wrote three `.` bytes
plus a NUL even when the caller supplied a buffer shorter than four bytes.
The only production caller passes `char path_display[80]`, so the branch is
unreachable today, but the DESIGN contract documents the helper as a shared
rule.  This tool keeps the exact-size `malloc` + ASAN check reproducible
without adding a test target or a dependency.

## Usage

```sh
tools/sanitize-event-path-asan/run.sh
```

Requires a C compiler with AddressSanitizer and UndefinedBehaviorSanitizer
(`gcc`, `cc` or `clang`; override with `CC=...`).  No other dependencies.  It
builds into a temporary directory and leaves nothing behind.

Expected last line:

```
SANITIZE-EVENT-PATH-ASAN-OK checks=80
```

An out-of-bounds write makes ASAN abort with a non-zero exit and a
`heap-buffer-overflow` report.

## What it does

`run.sh` extracts `utf8_next`, `event_path_safe` and
`hapsim_sanitize_event_value` directly from `native/engine/event_sanitize.c`
by symbol using awk brace matching, plus the `#define HAPSIM_EVENT_VALUE_MAX`
line from `event_sanitize.h` that the sanitizer depends on.  It adds a
one-line `sanitize_event_path` wrapper so the fixed harness stays independent
of the shared symbol's spelling.  Nothing is copied by hand, so the tool
cannot drift from the source; if a signature is renamed the extraction check
fails instead of testing nothing.

The fixed `harness.c` calls the extracted functions with buffers allocated at
their exact cap (ASAN watches the edge) for `cap = 0..8, 80`, over these
inputs: a clean path, a space/`=` injection, C0/C1/U+2028 controls, 40
non-BMP emoji (80 UTF-16 units), 100 ASCII characters, a truncated UTF-8
sequence, an overlong encoding and `NULL`.

Assertions:

- `cap == 0` does not write any byte (the buffer is `NULL`);
- `1 <= cap < 4` writes only `out[0] = '\0'` and leaves the rest untouched;
- `cap >= 4` is NUL-terminated inside the buffer, contains only display
  characters, and writes nothing past the terminator;
- `cap == 80` matches the full expected sanitized value (truncation marker,
  surrogate-pair boundary, control stripping, replacement of unsafe units).

## Why it is not in the gates

`native/engine` and `native/runtime-shim` share the implementation but have
no standalone sanitizer test target, and `run-all.sh`/`p5d1.sh` exercise it
only through the real engine at the call sites with `cap = 80`.  Wiring this
into the gates would add a build target for an unreachable branch and would
make the small-cap path look gate-covered when it is not.  The DESIGN contract
says explicitly that this tool validates the small-cap branch and that no gate
watches it.
