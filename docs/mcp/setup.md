# MCP Setup

Every MCP client has its own way to register a local MCP server. This
page walks through Claude Desktop, Claude Code, OpenAI Codex, GitHub
Copilot (in VS Code and in the Copilot CLI) and the MCP Inspector, and
shows how to register a smaller or read-only Octa next to the full one
([Several servers side by side](#several-servers-side-by-side)).

## Prerequisites

1. Octa must be installed and on your `PATH`. Verify with:

    ```bash
    octa --version
    ```

    If you get *"command not found"*, either move the binary somewhere
    on `PATH` (`/usr/local/bin/`, `~/.local/bin/`, `C:\Program
    Files\Octa\`) or use the **full path** in the configurations below
    (`/home/you/octa/target/release/octa`, `C:\Tools\octa.exe`, etc.).

2. Confirm `--mcp` starts the server:

    ```bash
    octa --mcp
    ```

    You should see a one-line startup banner on **stderr**:

    ```
    octa --mcp ready (default response row limit: 1000, cell cap: 65536 bytes, …)
    ```

    Press Ctrl+C to stop. Stdout is reserved for JSON-RPC traffic;
    you won't see anything on stdout unless an MCP client is talking
    to it.

## Read-only mode

Add `--mcp-read-only` to expose a **read-only tool surface**: every
file-writing tool is omitted from the server, so an agent wired to Octa
can inspect and query data but cannot modify files. The dropped tools are
`write_table`, `write_workbook`, `edit_table`, `convert`, `batch_convert`,
`transform_columns`, `anonymize`, `pseudonymize`, `restore_values`, `hash_columns`, `calculate_column`, `classify_rows`, `partition_table`, `create_report`, `sepa_transfer`,
`harmonise_schemas`, `write_db_table`, `copy_db_table`, `export_db_tables`,
`copy_object`, `move_object` and `delete_object`.

Every other tool stays available, including the read-only analytics
(`pivot`, `correlation`, `grep_files`) and `list_objects`. For cloud
objects this is also the only write gate: with `--mcp-read-only` the
server can read from `s3://` / `az://` / `gs://` / `sftp://` / `davs://` /
`hf://datasets/` URLs but never write
back to them.

SQL is held to the same rule. DuckDB SQL can reach files by itself, through
`COPY ... TO`, `ATTACH` or `read_csv`, so on a read-only server `run_sql` is
locked before your statement runs: it reads the tables it was given (`path`,
`extra_tables`, `attach`) and no other file, it cannot write a file, and
`write_to` is refused. `query_db` on a saved DuckDB or SQLite file is locked the
same way. See
[Who may touch the disk](tools/run_sql.md#who-may-touch-the-disk). Without the
flag these limits do not apply: the client is trusted, and its `COPY ... TO`
writes a file.

```bash
octa --mcp --mcp-read-only
```

The startup banner notes the mode:

```
octa --mcp ready [read-only: write tools disabled] (...)
```

Use it in any client config by appending the flag to `args`, e.g.
`"args": ["--mcp", "--mcp-read-only"]`.

## Advertising fewer tools

Octa exposes 89 tools, and their descriptions and schemas are
roughly 56,000 tokens. An MCP client reads that list once and then
carries it in **every** request it makes to its model, so a server you
only use for reading Parquet files is still charging you for
`fuzzy_join` and `detect_pii` on every message.

`--mcp-tools` advertises only what you name. It takes group names and
individual tool names, comma-separated:

```bash
octa --mcp --mcp-tools core                 # reading, schemas, search, SQL
octa --mcp --mcp-tools core,databases       # ... plus the live-database tools
octa --mcp --mcp-tools read_table,run_sql   # exactly two tools
```

`--mcp-without` is the other direction, and the two combine:

```bash
octa --mcp --mcp-without cloud,write        # everything except those groups
octa --mcp --mcp-tools core --mcp-without run_sql
```

The groups are:

| Group       | ~Tokens | Tools                                                                                                                                                                                                                                                                                                                                                                                         |
|-------------|---------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `core`      | ~7,600  | `read_table`, `tail`, `sample`, `schema`, `list_tables`, `count_rows`, `run_sql`, `search`, `profile`, `value_frequency`, `describe_file`, `grep_files`                                                                                                                                                                                                                                       |
| `quality`   | ~8,200  | `find_duplicates`, `fuzzy_duplicates`, `unique_columns`, `detect_outliers`, `detect_pii`, `personal_data_map`, `check_rules`, `validate_against_schema`, `check_references`, `correlation`, `compare_distributions`, `find_lookups`, `find_overlaps`, `quality_report`, `value_shapes`                                                                                                        |
| `compare`   | ~4,900  | `compare_schemas`, `diff_tables`, `data_drift`, `schema_drift`, `export_schema`, `compare_folders`, `cell_history`, `merge_tables`                                                                                                                                                                                                                                                            |
| `combine`   | ~5,000  | `union_tables`, `join_tables`, `fuzzy_join`, `suggest_join_keys`, `diagnose_join`, `harmonise_schemas`, `spatial_join`                                                                                                                                                                                                                                                                        |
| `reshape`   | ~16,800 | `pivot`, `resample_timeseries`, `rolling_window`, `drop_duplicates`, `fill_missing`, `transform_columns`, `anonymize`, `pseudonymize`, `restore_values`, `hash_columns`, `calculate_column`, `number_bands`, `convert_units`, `reference_data`, `classify_rows`, `partition_table`, `cohort_table`, `funnel`, `rfm_segments`, `forecast`, `seasonality`, `apply_recipe`, `generate_test_data` |
| `databases` | ~6,000  | `list_db_connections`, `list_libraries`, `list_db_tables`, `database_overview`, `search_sources`, `db_relationships`, `query_db`, `sync_sql`, `write_db_table`, `copy_db_table`, `export_db_tables`, `list_api_connections`, `query_api`                                                                                                                                                      |
| `cloud`     | ~1,300  | `list_objects`, `copy_object`, `move_object`, `delete_object`                                                                                                                                                                                                                                                                                                                                 |
| `write`     | ~6,100  | `write_table`, `write_workbook`, `edit_table`, `convert`, `batch_convert`, `create_report`, `sepa_transfer`                                                                                                                                                                                                                                                                                   |

The token figures are measured from the tools' own descriptions and schemas, so
they shift a little between releases. Every tool, what it does and which group
it is in is listed in the [tool reference](tools/index.md).

A tool that is not advertised is also not callable: an agent that knows
the name from somewhere else gets an error, not a result.

A name Octa does not recognise **stops the server** rather than starting
one with a surface you did not intend:

```console
$ octa --mcp --mcp-tools kwality
error: unknown tool or group `kwality`. Groups: core, quality, compare, ...
```

The startup banner says how many tools were hidden, here for
`--mcp-tools core,databases`:

```
octa --mcp ready [64 tools hidden] (...)
```

In a client config this is just more `args`:

```json
"args": ["--mcp", "--mcp-tools", "core,compare", "--mcp-read-only"]
```

### Why a flag and not a setting

An MCP server is started by its client, from that client's own config file, and
two clients pointed at the same Octa install often want different surfaces: a
coding agent that should only read Parquet, a data agent that needs the database
tools. A flag lives in exactly that per-client config. A global setting would
apply to every client at once, which is the wrong shape for the problem.

It is also read once, at startup, because that is when a client asks for the
tool list. Changing the flags means restarting the server, which the client does
for you when you edit its config.

!!! note "This is separate from the in-app assistant"
    Octa's own [chat assistant](../usage/assistant-setup.md#choosing-which-tools-the-assistant-may-use)
    has its own per-tool switches in Settings, and it loads tool groups on
    demand during a conversation. That is possible because Octa builds those
    requests itself. Over MCP the **client** holds the tool list and decides
    what to send its model, so the flags above are the equivalent lever, and
    they are read once at startup.

## Several servers side by side

The flags above make different versions of the same server, and one
install can be registered more than once, under different names. Four
that cover most needs:

| Name        | `args`                                                          | What the agent gets                                                      |
|-------------|-----------------------------------------------------------------|--------------------------------------------------------------------------|
| `octa`      | `["--mcp"]`                                                     | Everything: 89 tools, about 56,000 tokens per request                    |
| `octa-read` | `["--mcp", "--mcp-read-only"]`                                  | Everything that reads; nothing can change a file, a database or a bucket |
| `octa-core` | `["--mcp", "--mcp-tools", "core", "--mcp-read-only"]`           | Reading, schemas, search and SQL in about 7,600 tokens, read-only        |
| `octa-db`   | `["--mcp", "--mcp-tools", "core,databases", "--mcp-read-only"]` | The core tools plus your saved database connections, read-only           |

Leave `--mcp-read-only` out of `octa-core` if the agent may write: `run_sql`
is in `core`, and on a server without the flag its `COPY ... TO` writes a file.

Every client section below shows the full server first and then how to add
the others. Two names for one Octa are two servers to the client, so an agent
that sees both `octa` and `octa-read` can still pick the one that writes. Turn
on the version a project needs and leave the rest off, or register them in
different scopes (one for every project, one for a single repository).

## How far compressed files may unpack

A `.gz` or `.zst` input is unpacked before it is read, and a tiny archive can
unpack to terabytes. The server refuses any file that would grow past a limit:
the decompression limit from [Settings -> Performance](../reference/settings.md)
when the GUI has saved one in `settings.toml`, else 4 GB. A machine with no GUI
(a container, a server) sets it with a flag instead, in megabytes or
`unlimited`:

```json
"args": ["--mcp", "--max-decompressed", "16000"]
```

The flag wins over `settings.toml`. It is fixed for the server's life: no tool
call can raise it, so an agent cannot lift a limit you set. The same flag works
for every [command-line action](../cli/man-page.md#common-options).

## Claude Desktop

Claude Desktop reads its MCP servers from `claude_desktop_config.json`:

| Platform | Path                                                              |
|----------|-------------------------------------------------------------------|
| Linux    | `~/.config/Claude/claude_desktop_config.json`                     |
| macOS    | `~/Library/Application Support/Claude/claude_desktop_config.json` |
| Windows  | `%APPDATA%\Claude\claude_desktop_config.json`                     |

Open the file (create it if it doesn't exist) and add `octa` to the
`mcpServers` block:

```json
{
  "mcpServers": {
    "octa": {
      "command": "octa",
      "args": ["--mcp"]
    }
  }
}
```

If `octa` isn't on `PATH`, use the full path:

```json
{
  "mcpServers": {
    "octa": {
      "command": "/home/you/.local/bin/octa",
      "args": ["--mcp"]
    }
  }
}
```

The AppImage works the same way: point `command` at the AppImage
file directly. No extraction, no wrapper script, no separate
install step. The same single-file binary that opens the GUI also
serves as the MCP endpoint.

Give it permission to run first (`chmod 750 Octa-*-x86_64.AppImage`).
Without it the client cannot start the server, and what it reports is a
bare permission error rather than anything pointing at the cause.

```json
{
  "mcpServers": {
    "octa": {
      "command": "/home/you/Octa-x86_64.AppImage",
      "args": ["--mcp"]
    }
  }
}
```

Save the file and **restart Claude Desktop**. You should see the
**hammer icon** (🔨) in the conversation window; click it to
confirm Octa's tools are listed.

Try a prompt:

> What columns does `/path/to/data.parquet` have?

Claude should call `schema` and report the result.

### Several versions

Each version is one more entry in `mcpServers`, with its own name and
`args`:

```json
{
  "mcpServers": {
    "octa": {
      "command": "octa",
      "args": ["--mcp"]
    },
    "octa-read": {
      "command": "octa",
      "args": ["--mcp", "--mcp-read-only"]
    },
    "octa-core": {
      "command": "octa",
      "args": ["--mcp", "--mcp-tools", "core", "--mcp-read-only"]
    }
  }
}
```

Restart Claude Desktop after editing the file. Each name shows up as a server
of its own.

## Claude Code

Claude Code registers MCP servers with `claude mcp add`. No config file
to edit:

```bash
claude mcp add octa -- octa --mcp
```

The bare `--` separates Claude Code's own flags from the command it
should spawn. Everything after it is the command line Octa is launched
with, so `octa --mcp` is what actually runs.

### Choosing a scope

`claude mcp add` writes to one of three scopes. Without `--scope` you
get **local**, which only applies in the directory you ran the command
from. That is rarely what you want:

```bash
# Every project, just for you (the usual choice)
claude mcp add --scope user octa -- octa --mcp

# This project only, checked into the repo as .mcp.json
claude mcp add --scope project octa -- octa --mcp

# This project, just for you (the default if --scope is omitted)
claude mcp add --scope local octa -- octa --mcp
```

Use **project** scope when you want the server to travel with the
repository, so anyone who clones it picks Octa up automatically. Use
**user** scope for a personal setup that follows you everywhere. `-s` is
accepted as a short form of `--scope`.

### Read-only registration

Append `--mcp-read-only` to drop the file-writing tools (see
[Read-only mode](#read-only-mode) above). It goes after `--mcp`, on
Octa's side of the `--`:

```bash
claude mcp add --scope user octa -- octa --mcp --mcp-read-only
```

### Registering fewer tools

`--mcp-tools` and `--mcp-without` go in the same place, after `--mcp`
on Octa's side of the `--`. See
[Advertising fewer tools](#advertising-fewer-tools) for what the
group names mean:

```bash
claude mcp add --scope user octa -- octa --mcp --mcp-tools core
```

Claude Code stores the whole command line, so there is no config file
to edit afterwards. Changing the flags on a server that is already
registered means removing it and adding it back:

```bash
claude mcp remove octa --scope user
claude mcp add --scope user octa -- octa --mcp --mcp-tools core,databases
```

Restart Claude Code after either, since the tool list is read once at
startup. `claude mcp list` shows the stored command line, so it also
tells you which flags a registration actually has.

### Several versions

Register each version under its own name. Scopes keep them apart: the small
read-only server for every project, the full one only in the repository that
needs it:

```bash
claude mcp add --scope user octa-core -- octa --mcp --mcp-tools core --mcp-read-only
claude mcp add --scope user octa-read -- octa --mcp --mcp-read-only
claude mcp add --scope project octa -- octa --mcp
```

Inside a session, `/mcp` shows which of them are connected.

### Verify

```bash
claude mcp list
```

This runs a health check against each registered server, so a broken
`command` path shows up immediately rather than at first use:

```text
octa: octa --mcp - Connected
```

Start a new Claude Code session (existing sessions do not pick up newly
registered servers) and the tools appear namespaced as
`mcp__octa__read_table`, `mcp__octa__run_sql`, `mcp__octa__schema`, and
so on. Then ask things like:

> Use the octa MCP server to read the schema of `tests/fixtures/sample.csv`.

### Removing

```bash
claude mcp remove octa --scope user
```

!!! note "Multiple Claude Code configurations"

    `claude mcp add` writes into whichever configuration directory is
    active, which `CLAUDE_CONFIG_DIR` controls. If you run more than one
    Claude Code identity from separate config directories, register Octa
    once per directory. `claude mcp list` always reports the active one.

## OpenAI Codex

The Codex CLI registers MCP servers with `codex mcp add`, which writes them
into `~/.codex/config.toml`. Everything after the `--` is the command Codex
starts:

```bash
codex mcp add octa -- octa --mcp
```

The entry it writes looks like this, and you can just as well type it into
`config.toml` yourself:

```toml
[mcp_servers.octa]
command = "octa"
args = ["--mcp"]
```

On Windows, or when `octa` is not on `PATH`, give the full path. A TOML string
in single quotes takes backslashes as they are:

```toml
[mcp_servers.octa]
command = 'C:\Program Files\Octa\octa.exe'
args = ["--mcp"]
```

### Several versions

One table per version, each with its own name:

```toml
[mcp_servers.octa]
command = "octa"
args = ["--mcp"]
enabled = false

[mcp_servers.octa-read]
command = "octa"
args = ["--mcp", "--mcp-read-only"]

[mcp_servers.octa-core]
command = "octa"
args = ["--mcp", "--mcp-tools", "core", "--mcp-read-only"]
```

`enabled = false` keeps an entry without starting it, so the full server is one
edit away and the agent does not see it meanwhile. The same with the command:

```bash
codex mcp add octa-read -- octa --mcp --mcp-read-only
codex mcp add octa-core -- octa --mcp --mcp-tools core --mcp-read-only
```

Codex also reads a `.codex/config.toml` in the project, for a version that
belongs to one repository only.

Codex has its own `enabled_tools` and `disabled_tools` lists per server. They
decide which tools Codex hands its model. Octa's `--mcp-tools` and
`--mcp-without` decide which tools the server offers at all, and a tool it does
not offer cannot be called by anyone.

### Verify and remove

```bash
codex mcp list
codex mcp get octa
codex mcp remove octa
```

`codex mcp get` shows the stored command and arguments, so it tells you which
flags a version has. Start a new Codex session after a change.

## GitHub Copilot

Copilot reads MCP servers in two places: VS Code, for Copilot Chat in agent
mode, and the Copilot CLI. They use the same entries under different top-level
keys.

The Copilot coding agent on github.com works in GitHub's own environment,
where Octa is not installed. What follows is for Copilot on your own machine.

### In VS Code

Put the servers into `.vscode/mcp.json` in your project, under `servers`:

```json
{
  "servers": {
    "octa": {
      "command": "octa",
      "args": ["--mcp"]
    }
  }
}
```

Save the file. VS Code shows a **Start** button above the server; click it, and
Octa's tools appear in the tool list of Copilot Chat in **Agent** mode.

Several versions are more entries in `servers`:

```json
{
  "servers": {
    "octa-read": {
      "command": "octa",
      "args": ["--mcp", "--mcp-read-only"]
    },
    "octa-core": {
      "command": "octa",
      "args": ["--mcp", "--mcp-tools", "core", "--mcp-read-only"]
    }
  }
}
```

Each one is started and stopped on its own, so only the running versions reach
the agent.

### In the Copilot CLI

```bash
copilot mcp add octa -- octa --mcp
copilot mcp add octa-read -- octa --mcp --mcp-read-only
copilot mcp add octa-core -- octa --mcp --mcp-tools core --mcp-read-only
```

This writes to `~/.copilot/mcp-config.json`, under `mcpServers`:

```json
{
  "mcpServers": {
    "octa": {
      "type": "local",
      "command": "octa",
      "args": ["--mcp"]
    }
  }
}
```

For one repository, put the same block into `.mcp.json` at the project root, or
into `.github/mcp.json` to commit it for everyone who works on the repository.
A name in the project's file wins over the same name in
`~/.copilot/mcp-config.json`, so a repository can swap `octa` for its own
version.

A project that already has `.vscode/mcp.json` can copy it over: the entries are
the same, only `servers` becomes `mcpServers`.

```bash
jq '{mcpServers: .servers}' .vscode/mcp.json > .mcp.json
```

## MCP Inspector

The [MCP Inspector](https://github.com/modelcontextprotocol/inspector)
gives you a web UI for exploring an MCP server: list tools, fill in
parameters via forms, see raw JSON responses. The best way to verify
a server works without involving an AI client at all.

```bash
npx @modelcontextprotocol/inspector octa --mcp
```

This spawns Octa under Inspector's control, opens a browser tab, and
shows you every tool plus an interactive form for each.

![MCP Inspector with Octa connected](../assets/screenshots/mcp-inspector.png)

Requires Node.js (and `npx`) on your `PATH`. The Inspector is the
fastest path to "does my Octa MCP setup work?"

## Other MCP clients

Any client that supports stdio-spawned MCP servers works with Octa.
The pattern is always:

- **command**: `octa` (or the full path to the binary or AppImage)
- **args**: `["--mcp"]`
- **transport**: stdio (the default; no special config needed)

Refer to your client's documentation for the exact config syntax;
the entries above are representative.

## Distribution formats

`octa --mcp` works with every distribution Octa publishes:

- **Plain binary** off the releases page (`/usr/local/bin/octa`,
  `~/.local/bin/octa`, or anywhere on `PATH`).
- **`install.sh`** install (system-wide or user-local).
- **AUR** packages (`octa`, `octa-bin`).
- **AppImage** (`Octa-*-x86_64.AppImage`), pointed at directly as
  the `command`.

No wrapper script or extra installation step is needed in any
case: the same binary that opens the GUI also serves as the MCP
endpoint.

## After setup

Once Octa's tools show up in your client, configure the limits
under Octa's GUI ([**Settings → MCP**](../reference/settings.md#mcp)):

- **Default response row limit**: 1000 by default. Set higher (or
  Unlimited) for analytics workflows where Claude needs to see
  whole tables.
- **Cell byte cap**: 65,536 by default. Lower if a BLOB column
  is consistently bloating responses.

The streaming file-loader cap lives under
[**Settings → Performance → Initial-load row cap**](../reference/settings.md#performance)
and defaults to 2,000,000 rows; an Unlimited checkbox next to
the input disables it entirely. Per-MCP-call, pass `unlimited: true`
to any read-bearing tool to lift this cap for that call only.

Settings are read once at server startup. After changing them in
Octa, restart your MCP client (or just the Octa server process) for
them to take effect.

## See also

- [Tools reference](tools/index.md) covers what each tool does and
  the input schemas.
- [Limits & truncation](limits-and-truncation.md) covers how Octa
  keeps responses bounded.
- [Troubleshooting](troubleshooting.md) covers common setup
  failures.
