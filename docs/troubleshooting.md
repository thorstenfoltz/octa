# Troubleshooting

When things don't work. This page covers install-time and
day-to-day issues that aren't specific to the
[MCP server](mcp/troubleshooting.md).

## Install / first launch

### Windows SmartScreen prompt

Octa is **not code-signed**, so on first launch Windows SmartScreen
shows *"Windows protected your PC"* with only a **Don't run**
button visible.

**Fix**: click **More info** in the dialog, then **Run anyway**.
Subsequent launches open without the prompt.

If you want to permanently mark the binary as trusted, right-click
`octa.exe` → **Properties** → check **Unblock** at the bottom of
the General tab → OK.

**Avoid it entirely**: install Octa from the
[Microsoft Store](https://apps.microsoft.com/detail/9PF9BVRT9PX4). That build is
signed by the Store, so the prompt never appears.

### macOS: developer cannot be verified

The full message is *"Octa.app cannot be opened because the
developer cannot be verified"*, or on macOS 15 Sequoia and later
*"Apple could not verify Octa.app is free of malware"*. Octa is
**ad-hoc signed but not notarised**, so macOS Gatekeeper refuses the
first launch of a copy downloaded with a browser. The
[one-line install](getting-started/installation.md#one-line-install-recommended)
downloads with `curl`, which marks nothing as quarantined, so it never
hits this.

**Fix Option A: Open Anyway**:

1. Double-click `Octa.app` and click **Done** (or **OK**) when macOS
   refuses.
2. Open **System Settings > Privacy & Security**, scroll down to
   *"Octa.app was blocked"* and click **Open Anyway**.
3. Confirm with your password and **Open Anyway** once more.

macOS remembers the choice for that copy of the app, so
double-click works after this. Control-click > **Open** did the same
up to macOS 14; macOS 15 no longer offers it for apps that are not
notarised.

**Fix Option B: strip the quarantine attribute**:

```bash
xattr -d com.apple.quarantine /Applications/Octa.app
```

### macOS: app reported as damaged

The full message is *"Octa.app is damaged and can't be opened.
You should move it to the Trash."* with only a **Move to Trash**
button visible.

**The app is not actually damaged.** This is macOS Gatekeeper's
strictest quarantine response for downloaded binaries that aren't
notarised. It's particularly common when the archive was extracted
with a tool that copies the quarantine flag onto every file inside,
or the app was transferred via AirDrop between Macs. The binary
on disk is byte-identical to what's published on the [releases
page](https://github.com/thorstenfoltz/octa/releases).

**Fix: recursively clear the quarantine attribute**:

```bash
xattr -cr /Applications/Octa.app
```

`-cr` clears every extended attribute recursively (the bundle has
several internal files that each carry the quarantine flag, so the
non-recursive form from the previous section isn't enough here).
Double-click after running this and the app opens normally.

If you'd rather verify the download first, see
[Check a download](getting-started/installation.md#check-a-download)
before clearing the quarantine.

### Linux: build fails on system libraries

Linker errors mentioning Xlib / GTK / fontconfig mean system
development headers are missing. On Debian / Ubuntu:

```bash
sudo apt-get install -y \
  libgtk-3-dev libxcb-render0-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev libxkbcommon-dev libssl-dev \
  libfontconfig1-dev libfreetype6-dev
```

On Fedora:

```bash
sudo dnf install gtk3-devel libxcb-devel libxkbcommon-devel \
  openssl-devel fontconfig-devel freetype-devel
```

On Arch:

```bash
sudo pacman -S gtk3 libxcb libxkbcommon openssl fontconfig freetype2
```

### Linux: AppImage does nothing when double-clicked

No window, no error, no dialog. Two causes, in this order:

1. **The execute bit is missing.** Browsers save the file without it, and
   most file managers respond to a double-click on a non-executable
   AppImage by doing nothing whatsoever. Fix it once:

    ```bash
    chmod 750 Octa-*-x86_64.AppImage
    ```

2. **`libfuse2` is missing.** Releases up to and including 0.17.1 need it,
   and Ubuntu 22.10 and later, and Mint 22, no longer install it. Later
   releases carry a statically linked FUSE runtime and are unaffected. On
   an affected release, either install `libfuse2` (`libfuse2t64` on Ubuntu
   24.04 and newer) or skip FUSE entirely:

    ```bash
    ./Octa-*-x86_64.AppImage --appimage-extract-and-run
    ```

Whichever it is, run the AppImage from a terminal rather than the file
manager while you are diagnosing it. A double-click discards the error; a
terminal prints it.

### The window cannot be moved or resized, or controls near an edge ignore clicks

Octa draws its own title bar by default, which means it also has to provide its
own window-moving and window-resizing behaviour. That relies on the desktop
honouring two standard requests, and not every window manager does.

The universal fallback is to hand the job back to your desktop. Open
`settings.toml` (see [Debug Mode and Reports](reference/diagnostics.md) for the
location) and set:

```toml
use_custom_title_bar = false
```

Restart Octa. You get your desktop's normal title bar, and Octa stops managing
window geometry entirely. The same switch is **Settings -> Appearance -> Window
controls in toolbar**, but editing the file works even when the interface
itself is misbehaving, which is the situation this fallback is for.

### Linux: install.sh stops with a permission error

`./install.sh` with no argument installs into `/usr/local` (`/usr` on Arch
Linux), and neither is writable by a normal user. Either give it root, or
give it a prefix you own:

```bash
sudo ./install.sh          # system-wide
./install.sh ~/.local      # user-local, no sudo
```

After a user-local install, make sure `~/.local/bin` is on your `PATH`.

### octa command not found

The binary isn't on your `PATH` after install. Three options:

- Move the binary to a directory already on `PATH`:
  `/usr/local/bin/octa` (system-wide) or `~/.local/bin/octa`
  (user-local, but make sure `~/.local/bin` is in your `PATH`).
- Add the binary's directory to `PATH` via your shell's rc file
  (`.bashrc`, `.zshrc`).
- Invoke Octa with its full path: `/path/to/octa file.parquet`.

On Windows, the `install.bat` script adds Octa to your user `PATH`.

### Command not found until you restart the shell

Octa installed into a directory that *is* on your `PATH` (for example
`/usr/local/bin`), yet `octa` is "command not found" until you open a
new terminal. This is not an Octa bug: your running shell keeps a cache
of where each command lives (and of commands it has failed to find), so
a brand-new binary is invisible to that session until the cache is
cleared. Refresh it without a full restart:

```bash
hash -r     # bash
rehash      # zsh
```

Either of those, or simply opening a new shell, makes `octa` resolve.

### The installed version is older than the one you downloaded

`get-octa.sh` always fetches the newest release, and the installer always
writes it to the prefix it prints. If `octa --version` still reports an
older number afterwards, a **second copy earlier in your `PATH`** is what
you are running: the new binary is on disk, your shell just never reaches
it. This is common after switching between a system-wide install
(`/usr/local/bin`) and a user-local one (`~/.local/bin`), and on Arch,
where the AUR package installs into `/usr/bin`.

`install.sh` checks for this and warns:

```
Warning: `octa` still resolves to /usr/bin/octa
  (octa 0.17.0).
  That copy shadows the one just installed and is what you will keep running.
```

Fix it by removing the older copy, or by putting the new prefix earlier in
`PATH`. To see every copy at once:

```bash
type -a octa      # bash / zsh
```

If the paths already look right, your shell is caching the old one: see
[Command not found until you restart the shell](#command-not-found-until-you-restart-the-shell)
and run `hash -r`.

### WSL: libEGL / Mesa warnings on launch

On WSL, launching the GUI prints a few warnings to the terminal:

```
libEGL warning: failed to get driver name for fd -1
libEGL warning: MESA-LOADER: failed to retrieve device information
MESA: error: ZINK: failed to choose pdev
libEGL warning: failed to create dri2 screen
```

These come from **Mesa** (the Linux OpenGL stack underneath Octa's
`eframe`/`egui` renderer), not from Octa itself. WSL exposes no native
OpenGL GPU, so Mesa fails to bring up its hardware-accelerated **Zink**
(OpenGL-on-Vulkan) path and falls back to software rendering
(llvmpipe). The warnings are cosmetic; Octa runs correctly, and for a
2D data-table application software rendering is plenty fast.

To silence the noise, force software rendering up front so Mesa never
attempts the Zink/DRI path:

```bash
LIBGL_ALWAYS_SOFTWARE=1 octa file.parquet
```

To make it permanent, add it to your shell's rc file:

```bash
echo 'export LIBGL_ALWAYS_SOFTWARE=1' >> ~/.bashrc   # or ~/.zshrc
```

(`GALLIUM_DRIVER=llvmpipe` has the same effect.) If you would rather
have real GPU acceleration, that requires a working WSLg GPU
passthrough: a recent Windows 11, up-to-date GPU drivers, and the
`libgl1-mesa-dri` package installed inside the distribution.

### WSL: Open, Save as and Export do nothing

The window is fine, `octa file.parquet` from the terminal works, but
clicking **Open** produces no dialog and no error.

Octa asks the desktop for a file dialog through the **XDG desktop portal**,
falling back to `zenity`. A default WSL install has neither, and the
request then fails in a way that is indistinguishable from you pressing
Cancel, so the button appears dead. Octa detects this at startup and puts
a note in the status bar.

Install either backend inside the distribution:

```bash
sudo apt install xdg-desktop-portal-gtk   # the portal (preferred)
sudo apt install zenity                   # or the simpler fallback
```

Log out of the WSL session (`wsl --shutdown` from Windows) and start Octa
again. Until then, pass files on the command line:

```bash
octa data.parquet
```

The same applies to any minimal container or a bare window manager with no
portal installed.

## Opening files

### No reader available

The error reads *"no reader available for FILE"*, meaning Octa
doesn't recognise the extension. Things to try:

- Check the extension spelling. `.parquet`, not `.parq`. `.csv`,
  not `.csv.txt`.
- Use [**File → Open as...**](usage/view-modes/overview.md#open-as-files-with-a-misleading-extension)
  and pick the format the file really is. This is the one to reach for
  when the extension lies about the content, such as a `.log` that
  actually holds JSON. The file picker there shows every file, not just
  the recognised ones, and you can pick several at once. If the file is
  already open, **View → Reopen as** does the same thing in place.
- Add the extension to [**Settings → Opening files → Open as text**](reference/settings.md#opening-files)
  to make Octa *always* treat that extension as plain text, for log /
  config files you open often.
- As a last resort, force text: rename the file with a `.txt` extension,
  or open it via the [Raw view](usage/view-modes/raw-text.md)
  ([`octa --schema FILE`](cli/schema.md) won't work but the GUI
  can open anything via the text-reader fallback).

### Raw view fallback with an orange banner

When the format-specific reader errors out, Octa falls back to
plain-text rendering in the [Raw view](usage/view-modes/raw-text.md).
The orange banner at the top of the editor shows the parse error,
which is your debugging starting point.

Common causes per format:

- **CSV / TSV**: unusual quoting or escape that the reader can't
  guess. Switch the Raw view's [Quote / Escape
  combos](reference/csv-quote-escape.md) to match the file's
  actual convention.
- **JSON**: malformed JSON. Try a JSON linter to spot the exact
  error position.
- **YAML**: indentation issue or tab character in a structural
  position.
- **TOML**: type-mismatched value or unrecognised key.

### Opening a large file looks frozen

When you open a single-table file over 8 MB, Octa reads it, and prepares it
(whitespace trim, header cleaning, numbers, and dates when switched on), on
a background thread. A **"Loading file..."** spinner turns in the status bar
and the window keeps responding meanwhile. Smaller files load at once, with
no spinner.

If the window stops responding:

- **Before the spinner appears**, the file most likely hit a reader that
  must load the whole file before showing anything (Excel, JSON, SPSS,
  Stata, or a table picked from a database file). Wait it out, or take a
  quick look with `octa --schema huge.xlsx`.
- **After the table appears**, see the next entry.

### Octa freezes or closes after a large file opened

The table shows, then the window stops responding, and after a while Octa
disappears without a crash report. On Linux the system log
(`journalctl -k`) shows `Out of memory: Killed process ... (octa)`.

**Cause:** the loaded rows do not fit in memory. Octa holds every loaded
row, and five million rows of an 18-column CSV take about 5 GB, so a raised
or **Unlimited** row cap in
[**Settings > Performance**](reference/settings.md#performance) can ask for
more than the machine has.

**Fix:** lower the row cap, or open the file in
[large-file mode](usage/large-files.md), which keeps the rows on disk.

### Date columns stay text

Octa does not look for dates when a file opens unless you switch that
on, so a CSV's date columns arrive as text. That is the default because
the check adds seconds per date column to opening a file of millions of
rows.

- **Columns > Detect dates** turns every column that holds only dates
  into dates, in the background, and one <kbd>Ctrl+Z</kbd> undoes it.
- **Change type** converts one column.
- [**Settings > Opening files > Detect dates on load**](reference/settings.md#opening-files)
  does it for every file you open, at the cost described in
  [Big files opened the ordinary way](usage/large-files.md#big-files-opened-the-ordinary-way).

### Large file takes forever to open

Streaming readers (Parquet, CSV, TSV) cap initial-load at 2,000,000
rows (configurable under [**Settings → Performance → Initial-load
row cap**](reference/settings.md#performance)). Non-streaming
formats (Excel, SQLite, JSON) load the whole file before showing
anything.

Things that add to the time:

- [**Detect dates on load**](reference/settings.md#opening-files): three to four seconds per date column at five million rows. Off by default;
  **Columns > Detect dates** does the same later, on demand.
- A raised row cap: every row loaded costs reading time and memory.
  A file far bigger than memory is better opened in
  [large-file mode](usage/large-files.md), which reads only what is on
  screen.

If you only need a quick look, the CLI is faster, since there's
no GUI render path, so the cost is just the read plus a small
projection:

```bash
octa --schema huge.parquet           # streams up to the initial-load cap, projects schema
octa --head huge.csv -n 10           # streams up to the cap, then truncates to N
```

For non-streaming formats (Excel, JSON, SPSS, Stata) the whole file
still loads to populate the table, so [`octa --schema`](cli/schema.md)
and [`--head`](cli/head.md) on those formats aren't materially
faster than the GUI's load step.

### Valid JSON still fails to parse

The error reads *"Failed to parse as JSON"* even though the file is
syntactically valid JSON. Octa's reader expects either:

- A top-level **array** of objects (each object becomes a row).
- A top-level **object** with array-typed values (parallel arrays
  become rows).

If your top-level JSON is a single non-array object, Octa wraps it
in a one-row table; that usually works but can surprise. Files
with nested objects deeper than 2 levels get stringified into
`Nested` cells; expand them via the
[**JSON tree** view](usage/view-modes/json-and-yaml-tree.md).

## The GUI feels slow

### The window stops responding on a very large table

With millions of rows loaded, one thing still runs on the thread that
draws the window: **saving to SQLite, DuckDB or GeoPackage**. These change
the file in place and need the live table, so the window waits until they
are written. Every other save runs in the background; see
[Saving a big table](usage/saving.md#saving-a-big-table).

The SQL panel no longer belongs here: copying the rows (yours and the
other open tabs'), attaching a database and running a query all happen in
the background.

### A feature does nothing in large-file mode

[Large-file mode](usage/large-files.md) keeps the rows on disk and holds
one page of 2,000 rows. Editing is off, and analyses cover only the page
on screen. Search, Column Filter, Filter by value, the Ask box, sorting
by a column, the SQL panel's `data` and Save As work on the whole file.
The
[comparison table](usage/large-files.md#ordinary-open-or-large-file-mode)
lists every difference, and how to reach every row anyway.

### Scrolling stutters during background load

The background loader is filling rows. Watch the status bar: the
busy spinner runs while rows are streaming in. Once
`bg_loading_done` flips, scrolling smooths out.

For files over a few GB, raising [**Settings → Performance →
Initial-load row cap**](reference/settings.md#performance) uses more
memory but eliminates the background-load lag on initial scroll.

### Raw view feels laggy

Syntect tokenisation is doing real work per keystroke in the
[Raw view](usage/view-modes/raw-text.md). Three options:

- Reduce [**Settings → Performance → Syntax-highlight size cap**](reference/settings.md#performance)
  (set to 0 for fully plain monospace).
- Switch the file off the Raw view (cycle with the
  [`CycleViewMode` shortcut](reference/shortcuts.md#view), F4 by
  default, if applicable).
- For huge CSV/TSV files in Raw view, accept the one-shot prompt
  that asks to disable column alignment + coloring for that tab.

### High RAM use

The biggest consumers:

- **Initial-load row cap**: 2M rows of a wide table can be
  gigabytes; five million rows of an 18-column CSV took 5 GB.
- **Background row buffer** for streaming loads: temporary, but
  large during the load.
- **Image previews** ([EPUB](usage/view-modes/epub-reader.md)):
  uploaded textures stay in memory until the tab closes.
- [**Compare view**](usage/view-modes/compare.md): both sides
  loaded fully into memory.

Close unused tabs (or reopen with the lower cap) to free memory.

## Database connections

### "The server's certificate was not accepted"

The connection is set to check the server's certificate (SSL mode
verify-ca or verify-full, or MySQL's verify_identity), and the check failed.
The end of the message says why:

- **UnknownIssuer**: the certificate was signed by an authority your system
  does not know, typically a Kubernetes operator's CA, the AWS RDS CA or a
  company CA. Put that CA's PEM file in the connection's **CA file**. A
  self-signed certificate, such as the one PostgreSQL on Debian and Ubuntu
  uses out of the box, is its own authority: give the server's certificate
  itself as the CA file (`/etc/ssl/certs/ssl-cert-snakeoil.pem` on the
  server, copied to your computer).
- **certificate not valid for name**: the name in **Host** is not one the
  certificate carries. Put a name from the certificate in **Host**; through a
  port-forward, also put the address you reach it on (`127.0.0.1`) in
  **Connect via**. Or use verify-ca, which does not check the name.
- **CaUsedAsEndEntity**: the server presents a self-signed certificate that
  is marked as a certificate authority. `openssl req -x509` makes exactly
  that by default, including the recipe in the PostgreSQL manual. Octa's TLS
  library refuses such a certificate in the verify modes even when it is
  given as the CA file, where psql accepts it. Use **require**, or give the
  server a certificate without that mark (add
  `-addext basicConstraints=critical,CA:FALSE` to the `openssl` command) or
  one signed by a separate CA.

If you do not need the check, **prefer** (the default) and **require**
encrypt without it, the way psql and DBeaver do by default. See
[Encryption (SSL mode)](usage/database-connections.md#encryption-ssl-mode).

### kubectl port-forward stops after Test connection

`kubectl port-forward` exits ("lost connection to pod") whenever an
encrypted PostgreSQL connection through it closes. psql does the same; it is
a kubectl problem, not Octa's. Run the forward in a loop that restarts it:

```bash
while true; do kubectl port-forward svc/mycluster-rw 5432:5432 -n mynamespace; done
```

See [PostgreSQL in Kubernetes through kubectl
port-forward](usage/database-connections.md#postgresql-in-kubernetes-through-kubectl-port-forward).

## Saving fails

### Database save: schema mismatch

You renamed, added, or removed a column. Database saves reject
schema changes by design (see [Saving →
Databases](usage/saving.md#database-files-sqlite-duckdb-geopackage)):
the in-memory column set must match the on-disk schema.

To do a schema change:

1. Make the change in another tool (`sqlite3` CLI, DBeaver, etc.):

   ```sql
   ALTER TABLE users ADD COLUMN signup_source TEXT;
   ```

2. Reopen the database in Octa; the new schema is now the baseline.
3. Edit and save.

### Format does not support writing

The error reads *"format X does not support writing"*, meaning
you're trying to **Save as** into a read-only format (SAS, RDS,
HDF5, MATLAB, NetCDF, EPUB, GeoJSON). Pick a writable format instead (CSV,
Parquet, JSON, SQLite, etc.). The
[supported-formats matrix](getting-started/supported-formats.md)
lists which formats round-trip through write.

### CSV save lost my dates

Columns turned into dates (by **Detect dates on load**, **Columns >
Detect dates** or **Change type**) write back as **canonical ISO
`YYYY-MM-DD`** on text outputs (CSV / JSON / etc.), regardless of the
source format. With both date switches at their default (off), a CSV's
dates stay text and are saved exactly as they were. If you want to
preserve the on-disk format (e.g. `DD.MM.YYYY`) after a conversion:

1. Converted on load: click **Dismiss** on the date-format-change
   banner. Converted by Detect dates or Change type: press
   <kbd>Ctrl+Z</kbd>. Either puts the column back as its source text.
2. Save. The original strings are written back unchanged.

See [Date Inference](reference/date-inference.md) for the full
mechanics.

## Tabs / open files

### Closed a tab by accident

**Ctrl+Shift+T** (the
[`ReopenLastClosedTab` shortcut](reference/shortcuts.md#file-operations))
reopens the most recently closed tab.

### Tabs disappear after restart

Octa doesn't persist open tabs across sessions yet. Workaround:
re-open them from **File → Recent files** (the entry count is
configurable in
[Settings → Opening files](reference/settings.md#opening-files)).

### Folder sidebar shows the wrong directory

**File → Close directory** hides the
[folder sidebar](usage/tabs-and-sidebar.md#the-folder-sidebar)
without closing any tabs. Then **File → Open directory…** to point
at a different folder.

## Keyboard shortcuts not working

### A shortcut does nothing

Common causes:

- A **text editor** is focused
  ([Raw view](usage/view-modes/raw-text.md),
  [SQL editor](usage/sql.md), search box, rename
  dialog). Most table-level shortcuts gate on "no TextEdit focused"
  so the keystroke can reach the editor. Click outside the editor
  and try again.
- [**Read-only mode**](usage/editing.md#read-only-mode) is on
  (**F8** toggle). Many editing shortcuts no-op while read-only.
- The action is **rebound or unbound**. Check
  [**Settings → Shortcuts**](reference/settings.md#shortcuts) or
  the full
  [keyboard shortcuts reference](reference/shortcuts.md).

### Two actions claim the same combo

The Settings dialog flags conflicts when you record a binding. If
two actions slipped through with the same combo somehow, the
[**Settings → Shortcuts**](reference/settings.md#shortcuts) grid
highlights both rows; fix one and Apply.

## Assistant (chat)

### Ollama: "no user query found in messages"

A turn fails with:

```
Error: ollama: HTTP 500: no user query found in messages
```

Ollama sizes its context window from the machine's VRAM, which is 4k
tokens on a modest box, and Octa's first request already carries about
7.5k tokens of tool definitions. When the conversation does not fit,
Ollama drops the **oldest** messages, and in a round that has run a tool
(`system`, your question, the tool call, the tool's output) the oldest one
is your question. Models with a built-in prompt renderer, such as Qwen 3.8,
then refuse the prompt with the message above; other models answer a
question they can no longer see, which is harder to notice.

Octa requests a 32k window explicitly on every turn, so this is fixed from
0.19.3 onwards. On an older build, raise the server's default instead:

```bash
OLLAMA_CONTEXT_LENGTH=32768 ollama serve
```

If you run Ollama as a service, put it in the unit's environment
(`systemctl edit ollama`) rather than in your shell.

### Ollama: "timeout: receive response"

A Data-mode turn, **Explain this file** typically, fails after about two
minutes with:

```
Error: ollama: request failed: timeout: receive response
```

Ollama sends nothing, not even the HTTP response headers, until it has loaded
the model and read the whole prompt. A first Data-mode request carries several
thousand tokens of tool definitions and file context, and on a CPU, or a model
that only partly fits the GPU, reading them takes longer than the two minutes
Octa allows a hosted API to start answering.

From 0.19.3 an Ollama turn gets thirty minutes to start, and the spinner shows
a clock while it waits. On an older build, use **Just answer** for questions
that need no data, or a smaller model.

## Another program is missing

Some features run a program you install yourself: `git`, the `aws`, `az` and
`gcloud` CLIs, `ollama`, and the `claude`, `copilot` and `codex` CLIs. The
full list, with install commands, is on
[Other programs Octa works with](reference/external-programs.md).

### A feature says a program is not installed

Cloud **Sign in** says which CLI is missing and how to install it. A
subscription profile in the assistant shows the program's own message, or
says it could not be found. Install the program, then restart Octa: it reads
your `PATH` when it starts, so a folder an installer added later is not seen
until then.

### Git history, Cell History or sidebar marks show nothing

These need `git`. Without it, **Compare with git version**, Cell History and
the Git marks in the folder sidebar have nothing to show. Cell History is
greyed, and its hover ends in *"could not run git ... Is Git installed and on
your PATH?"*. Run `git --version` in a
terminal; if that fails, install Git from [git-scm.com](https://git-scm.com/).
The file also has to be inside a Git repository.

### It works in the terminal but not in Octa

Octa started from a desktop icon or the Start menu can see a shorter `PATH`
than your terminal. Start Octa from that terminal once (`octa`); if the
feature works now, add the program's folder to the `PATH` your desktop uses.
A subscription profile can instead name the program's full path.

On Windows, a program installed only inside WSL is invisible to Octa. Install
it on Windows too, or run Octa inside WSL.

### Signed in, yet the CLI is refused

Installed is not the same as signed in. Run the vendor's own sign-in once:
`aws sso login`, `az login`, `gcloud auth login` (and
`gcloud auth application-default login` for BigQuery with Application Default
Credentials), or `claude`, `copilot`, `codex` on their own. A token that has
expired needs the same step again.

## Updates

### Update check failed

Octa checks GitHub releases via HTTPS. Common blockers:

- No internet (or firewall blocking github.com).
- Corporate proxy. Octa takes the proxy from the environment variable
  `HTTPS_PROXY` (or `ALL_PROXY`), and `NO_PROXY` names the hosts that go
  without it. Octa has to see the variable when it starts: one set only in a
  terminal does not reach an Octa opened from the desktop.
- Rate-limiting from the GitHub API (very rare for individual users).

You can always download the latest binary manually from the
[releases page](https://github.com/thorstenfoltz/octa/releases) and
swap in place.

### Linux: update needs elevation

The update dialog reports *"Needs elevation to install"*, meaning
Octa was installed to a system directory (`/usr/local/bin/octa`)
but the auto-updater can't write there as your user. Two options:

- Re-install to a user-local prefix: `./install.sh ~/.local`.
- Run the update step with `sudo`.

The dialog explains and links to both paths.

## Reference data

### A reference download fails

A window titled **Online data** names the source and the reason, with text you
can select and copy; the same message stays in that source's block under
**Settings > Online data**. **Data downloaded before stays in use**, so the
[Reference data](usage/reference-data.md) dialog keeps working with what is
stored.

- **No internet, a proxy or a firewall.** Octa fetches from five hosts, and
  each must be reachable for its download: `data.bis.org` (exchange rates,
  inflation), `download.geonames.org` (postcodes),
  `gisco-services.ec.europa.eu` and `ec.europa.eu` (European regions) and
  `raw.githubusercontent.com` (German postcodes and municipalities).
- **A temporary server error.** Press **Download now** in the block to try
  again; Octa also tries again by itself at the next start.

On the command line the same failure is a `warning:` on stderr, and the run
exits 1 only when nothing is stored for what was asked.

### A Reference data mode or output is greyed

Its download is switched off. The tooltip names the switch; **Open Settings**
in the dialog takes you to **Settings > Online data**.

## Copying an error message

Error text in Octa is selectable, and right-clicking it offers **Copy**.
That covers the message under the toolbar, the **Test connection** and
**Sign in** results in Settings, and the failures a save or a connection
reports. Failures stay on screen for a minute rather than the ten seconds
a confirmation gets, so there is time to read one and copy it.

Paste it straight into an issue: the text usually carries the whole reason,
including the HTTP status a server replied with.

## Still stuck?

- For **MCP server issues** see the dedicated [MCP
  troubleshooting page](mcp/troubleshooting.md).
- For **bugs** (Octa behaving differently than this page describes),
  open an issue at
  [github.com/thorstenfoltz/octa/issues](https://github.com/thorstenfoltz/octa/issues).
  Include your Octa version (`octa --version`), OS, and exact
  reproduction steps.
- For **feature requests** or general questions, the
  [Discussions tab](https://github.com/thorstenfoltz/octa/discussions)
  is the right place.

## See also

- [Installation](getting-started/installation.md) covers Linux
  system libs, Windows manifest, and macOS Apple Silicon notes.
- [Other programs Octa works with](reference/external-programs.md) lists
  the optional programs and how to install them.
- [MCP troubleshooting](mcp/troubleshooting.md) covers the stdio
  handshake, client config, and schema errors.
- [Settings reference](reference/settings.md) shows where the
  config file lives if you want to inspect or reset it.
