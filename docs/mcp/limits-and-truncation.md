# Limits & Truncation

The MCP server protects you (and your MCP client) from accidentally
pulling enormous responses through the stdio channel. Two
independent caps apply to every result-bearing tool call:

| Cap               | Default               | Setting                                                            |
|-------------------|-----------------------|--------------------------------------------------------------------|
| **Row limit**     | 1000 rows             | [Settings → MCP → Default row limit](../reference/settings.md#mcp) |
| **Cell byte cap** | 65,536 bytes (64 KiB) | [Settings → MCP → Cell byte cap](../reference/settings.md#mcp)     |

Both can be overridden per call (the row limit explicitly via a
`limit` parameter; the cell cap currently global-only). When a cap
fires, the response includes a flag so the AI client knows the
result is partial.

## Changing the defaults without a GUI

The Settings dialog is only one way to write these values. On a headless
server, in a container, or wherever you run `octa --mcp` with no desktop,
edit `settings.toml` directly. Octa creates it on first run; if there has
never been a first run, create it yourself, since **any missing key falls
back to its default**, so a three-line file is a valid one.

| Platform | Path                                                                               |
|----------|------------------------------------------------------------------------------------|
| Linux    | `$XDG_CONFIG_HOME/octa/settings.toml` (defaults to `~/.config/octa/settings.toml`) |
| macOS    | `~/Library/Application Support/Octa/settings.toml`                                 |
| Windows  | `%APPDATA%\Octa\settings.toml`                                                     |

The three keys that matter:

```toml
# Rows a tool returns when the caller passes no `limit`.
mcp_default_row_limit = 5000

# Per-cell byte cap. 0 disables it entirely.
mcp_default_cell_bytes = 262144

# How many rows the streaming readers load from the file in the first
# place. The MCP row limit can never return more than this.
initial_load_rows = 2000000
```

**To remove the caps completely**, set them to `0` — the same thing a
per-call `limit: 0` means:

```toml
mcp_default_row_limit  = 0     # no default row cap
mcp_default_cell_bytes = 0     # no per-cell byte cap
initial_load_rows_unlimited = true   # load whole files, not just 2M rows
```

These three are what the **Unlimited** checkboxes in the GUI write. Note
that leaving a key *out* is not the same as `0`: an absent key falls back
to its default (1000 rows, 64 KiB), so the `0` has to be written.

!!! warning "Read once at startup"
    `octa --mcp` reads these values when the process starts. Restart the
    server after editing the file; a running server keeps the old values.

### In Docker

The container has no config directory of its own, so mount one:

```bash
# Prepare the file on the host
mkdir -p ./octa-config
cat > ./octa-config/settings.toml <<'TOML'
mcp_default_row_limit = 10000
mcp_default_cell_bytes = 0
initial_load_rows_unlimited = true
TOML

# Mount it where Octa looks (XDG_CONFIG_HOME/octa inside the container)
docker run -i --rm \
  -e XDG_CONFIG_HOME=/config \
  -v "$PWD/octa-config:/config/octa" \
  -v "$PWD:/data" \
  octa --mcp
```

`XDG_CONFIG_HOME` is the lever: point it anywhere and Octa reads
`$XDG_CONFIG_HOME/octa/settings.toml`. The same trick works for a
systemd unit or any other headless launcher.

### Per call, without touching any file

If you only need one big answer, the caller can ask for it and skip the
configuration entirely:

- `limit: 0` returns every row the server loaded.
- `unlimited: true` additionally lifts the file-loader cap
  (`initial_load_rows`) for that one call, so the tool sees the whole file.

Pass both together for a genuinely complete result. See
[Setup](setup.md) for where the server is configured in each client.

## Why the defaults

A single MCP response travels through:

1. The `octa --mcp` process's stdout.
2. The MCP client's stdin (Claude Desktop, Claude Code, etc.).
3. The conversation context window in the model.

Every byte costs tokens, and tokens cost latency + money. A
naïvely-unbounded `read_table` against a 100M-row Parquet file
would push gigabytes of JSON through the chain before either side
realised: at best slow, at worst crashes the client.

The 1000-row default is the rough sweet spot: enough rows for the
model to spot patterns, schemas, value distributions; few enough
that a typical response fits in a few thousand tokens.

## How the row limit works

For [`read_table`](tools/read_table.md) and [`run_sql`](tools/run_sql.md):

```
caller passes limit?
  │
  ├─ omitted        → fall back to server default (1000 unless changed)
  ├─ 0              → unlimited (return every row)
  └─ Some(n)        → return min(n, total_rows)
```

The response always includes three envelope fields so the client
knows what happened:

```json
{
  "rows": [...],
  "row_count": 1000,
  "truncated": true,
  "total_rows_available": 47832,
  "cell_truncated": false
}
```

- **`row_count`** is the number of rows actually returned.
- **`truncated`** is `true` when more rows existed than were
  returned.
- **`total_rows_available`** is the underlying total (when cheaply
  known). For streaming Parquet files this might itself be capped
  by the initial-load row cap; see [Streaming format
  caveat](#streaming-format-caveat) below.
- **`cell_truncated`** is an independent flag for the per-cell cap;
  see below.

### When the model sees `truncated: true`

The conversational AI can decide to:

1. **Acknowledge the truncation** and proceed with the sample.
2. **Re-call with a higher limit** if the user wants more rows.
3. **Re-call with `limit: 0`** if the user wants everything.
4. **Re-call with `run_sql`** to filter / aggregate first
   (usually the right move on big files).

The `total_rows_available` value lets the model make this call
intelligently, e.g. *"the file has 50k rows; do you want me to
fetch all of them, or filter first?"*

### When the model should NOT pass `limit: 0`

- **Multi-GB files**: even at 1000 rows per call, a 100M-row
  Parquet is 100,000 round-trips. `limit: 0` would send all 100M
  rows in one response, which the JSON-RPC channel won't gracefully
  handle.
- **Binary-heavy columns** (BLOBs, large embedded JSON): the per-row
  size can be huge; 1000 rows might still be megabytes.
- **Unknown files**: when the model doesn't yet know `total_rows_available`,
  start with the default. Use [`count_rows`](tools/count_rows.md)
  as a discovery step.

## How the cell byte cap works

Every cell's stringified form is measured against the cap (default
64 KiB). When a cell exceeds the cap, the value is replaced with a
truncation marker and `cell_truncated` is set to `true`:

```
[truncated: 1247832 bytes; cap 65536 bytes. Slice the value with --sql / run_sql to fetch the rest.]
```

The marker tells the model:

- How big the original was (`1247832 bytes`).
- What the cap was (`65536 bytes`).
- How to get the full content if needed (`--sql / run_sql` to
  `SUBSTR(...)`).

Set the cap to `0` (under
[Settings → MCP](../reference/settings.md#mcp)) to disable
cell-size truncation. Useful when you regularly work with files
whose every row exceeds 64 KiB, but be aware that big BLOB
columns then travel uncapped.

### What gets affected by the cell cap

| Cell type                                                                    | Capped?                                                                                |
|------------------------------------------------------------------------------|----------------------------------------------------------------------------------------|
| `Null`                                                                       | n/a (no bytes)                                                                         |
| `Bool`                                                                       | n/a (1 byte JSON)                                                                      |
| `Int`, `Float`                                                               | n/a (~ 20 bytes max)                                                                   |
| `String` (short)                                                             | Below cap → unchanged                                                                  |
| `String` (long, e.g. multi-paragraph text, JSON blobs, base64-encoded media) | **Capped if over**                                                                     |
| `Date`, `DateTime`                                                           | n/a (short strings)                                                                    |
| `Binary` (BLOB columns)                                                      | Hex-encoded; **2× larger** than raw bytes, so a 33 KiB BLOB exceeds the 64 KiB default |
| `Nested` (JSON/array stringification)                                        | **Capped if over**                                                                     |

## Streaming format caveat

For Parquet, CSV, and TSV, Octa reads only the first
`initial_load_rows` (default 2,000,000) into memory at file-open
time. This is the same row cap the GUI uses, configurable under
[Settings → Performance](../reference/settings.md#performance)
(including an "Unlimited" checkbox).

For the MCP server, this means:

- A `count_rows` call against a 100M-row Parquet returns 2,000,000
  with `initial_load_capped: true`.
- A `read_table` call against the same file with `limit: 0`
  returns 2,000,000 rows, not 100M.
- A `run_sql` call (including `SELECT count(*) FROM data`) runs
  against the same in-memory snapshot; DuckDB doesn't re-open
  the file, so the cap applies there too.

**Every answer built from part of a file says so**, whichever tool gave it, with
two fields at its top level:

```json
{
  "initial_load_capped": true,
  "initial_load_note": "Only part of big.csv was read: the initial-load row cap stopped it at 2000000 rows, so this answer covers those rows only. Pass `unlimited: true` if this tool takes it, else raise the cap in Settings."
}
```

Take a check's result together with them: `check_rules` can say `"passed": true` over
the rows it saw, while a rule breaks further down. `truncated` is a different thing,
the response limit: the rows were read, only some are shown. Tools about the columns
alone (`schema`, `export_schema`, `compare_schemas`) do not carry the note.

**A folder read as one table names the files it left out.** A folder of
Parquet, CSV or JSON Lines files is read as its most common format, and files
of any other are left out, so the answer says which:

```json
{
  "files_left_out": ["/data/parts/stray.jsonl"],
  "files_left_out_note": "Read as one table, the folder left out 1 file(s) of another format than most of its files; this answer does not cover them."
}
```

**A damaged file that still opens says what is wrong with it.** Rows may be
missing or values wrong, so do not build on the answer without a word about it
(see [Damaged files](../usage/damaged-files.md)):

```json
{
  "damage_note": "/data/orders.xml: This file ends too early, so some of its data is missing."
}
```

**A written file names the values it has no place for.** Every column of a
Parquet, Arrow or ORC file has one type. A value of another kind is empty in the
file, and the answer of whichever tool wrote it says so:

```json
{
  "cells_left_empty": ["shop.parquet: 12 value(s) in column price do not fit its type Int64 and are empty in the file, the first is n/a"]
}
```

The key is missing when nothing was lost. `batch_convert` carries it in each item.

**A tool never writes part of a file over that file.** `edit_table`,
`transform_columns`, `anonymize`, `convert`, `write_table` in `append` mode,
`hash_columns`, `pseudonymize`, `restore_values`, `calculate_column` and `batch_convert` refuse and leave it as it was. Pass `unlimited: true` where the tool takes it.

### Lifting the cap per call

Every read-bearing tool (`read_table`, `count_rows`, `run_sql`,
`convert`, `profile`, `find_duplicates`, `value_frequency`,
`search`) takes a boolean `unlimited` parameter. Pass
`unlimited: true` to lift the file-loader cap for that single call
so the tool sees every row in the file. For tools that *also* have
a `limit` (response-row cap), combine `limit: 0` + `unlimited: true`
to truly return every row.

Alternatively, raise the cap permanently in
[Settings → Performance](../reference/settings.md#performance)
(the field accepts very large values; the "Unlimited" checkbox
sets it to effectively no cap) and restart the MCP server.

### Parquet row-group fallback

Parquet files with more than 32,767 row groups (common with Spark
or streaming ingest writers that emit many small batches) exceed
the native arrow-parquet reader's limit
(`Row group ordinal 32768 exceeds i16 max value`). Octa reads
those files through a DuckDB-backed reader automatically, with the same
schema and types, just routed through DuckDB's parquet
implementation instead. No user action needed.

## Changing the defaults

[Settings → MCP](../reference/settings.md#mcp) has two inputs:

- **Default row limit**: an integer plus an **Unlimited** checkbox.
  Checking Unlimited writes `None` to the config (the server
  returns every row by default).
- **Cell byte cap**: an integer (in bytes). `0` means no cap.

Both values are read **once at MCP server startup**. After
changing them, restart the MCP server:

- **Claude Desktop**: restart Claude Desktop (the subprocess gets
  re-spawned).
- **Claude Code**: `claude mcp remove octa && claude mcp add octa ...`
  to force a respawn, or just let the next invocation pick it up
  (Code re-spawns the MCP subprocess per session in some versions).
- **MCP Inspector**: stop and re-run the `npx` command.

The server logs the active values to **stderr** on startup so you
can verify:

```
octa --mcp ready (default row limit: 1000, cell cap: 65536 bytes; ...)
```

## When to raise limits

Common scenarios for raising the row cap (or going unlimited):

- **Analytics workflows** where the model needs to "see all the
  data" to make accurate summaries.
- **Files under 100k rows**, which are well within an acceptable
  response budget.
- **Filtered queries** via [`run_sql`](tools/run_sql.md) where you
  know the result is small; the filter happens server-side before
  the cap applies.

When to **lower** the cap:

- **Files with very wide rows** (50+ columns of long strings),
  where even 1000 rows might overflow the model's context window.
- **You're running on a metered AI plan** and want to minimize
  token spend per call.

## See also

- [Tools reference](tools/index.md) is where every result-bearing
  tool honours these caps.
- [Settings → MCP](../reference/settings.md#mcp) is where to change
  the row + cell defaults.
- [Settings → Performance](../reference/settings.md#performance)
  governs the initial-load row cap that bounds streaming readers.
- [`run_sql`](tools/run_sql.md) applies a server-side filter
  before the row limit takes effect.
