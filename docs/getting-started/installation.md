# Installation

Octa runs on **Linux**, **macOS** (Apple Silicon; Intel from source),
and **Windows**, but it is primarily developed for Linux.
Pre-built binaries are published on the
[releases page](https://github.com/thorstenfoltz/octa/releases) for
each platform. No installer is required to run Octa, since every
download is a single executable that works in place.

The platform-specific install scripts (`install.sh`, `install.bat`)
are optional conveniences that wire Octa into your application
launcher, Start Menu, etc.

## Linux (and WSL)

### Quick install (recommended)

The fastest path: one command downloads `get-octa.sh` and runs it. The
script fetches the latest release from GitHub, extracts it, and installs the
binary, icon, desktop entry, and man page. This works the same under
[WSL](https://learn.microsoft.com/windows/wsl/).

User-local with curl (no sudo, installs to `~/.local`):

```bash
curl -fsSL https://raw.githubusercontent.com/thorstenfoltz/octa/master/get-octa.sh | bash -s -- ~/.local
```

System-wide with curl (installs to `/usr/local`):

```bash
curl -fsSL https://raw.githubusercontent.com/thorstenfoltz/octa/master/get-octa.sh | sudo bash
```

`wget` works as a drop-in for `curl`. User-local:

```bash
wget -qO- https://raw.githubusercontent.com/thorstenfoltz/octa/master/get-octa.sh | bash -s -- ~/.local
```

System-wide:

```bash
wget -qO- https://raw.githubusercontent.com/thorstenfoltz/octa/master/get-octa.sh | sudo bash
```

After a user-local install, make sure `~/.local/bin` is on your `PATH`
(it usually is on Ubuntu and most distributions). If `octa` is not found,
add this to your `~/.bashrc` or `~/.zshrc`:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

The installer prints the version it just wrote and warns if a different
`octa` earlier in your `PATH` would shadow it, which is the usual reason a
fresh install still reports an older version. See
[The installed version is older than the one you downloaded](../troubleshooting.md#the-installed-version-is-older-than-the-one-you-downloaded).

!!! note "WSL: install a file dialog too"
    A default WSL install has no XDG desktop portal, so **Open**, **Save
    as** and the export buttons cannot show a dialog and appear to do
    nothing. Octa says so in the status bar at startup. Add one backend:

    ```bash
    sudo apt install xdg-desktop-portal-gtk   # or: sudo apt install zenity
    ```

    Then restart the distribution (`wsl --shutdown` from Windows). Passing
    a file on the command line (`octa data.parquet`) works either way.

### Pre-built binary

If you would rather not pipe a script, download the Linux archive from the
[releases page](https://github.com/thorstenfoltz/octa/releases) and extract
it. The binary is portable, so drop it anywhere. Make it executable:

```bash
chmod +x octa
```

Run it from anywhere:

```bash
./octa
```

Or place it on your `PATH`:

```bash
mv octa ~/.local/bin/octa
```

### AppImage

Octa is also published as an
[AppImage](https://appimage.org/) for users who prefer a single
self-contained file. Download `Octa-*-x86_64.AppImage` from the
[releases page](https://github.com/thorstenfoltz/octa/releases) and give
it the execute bit, for you and your group only:

```bash
chmod 750 Octa-*-x86_64.AppImage
```

Then run it directly:

```bash
./Octa-*-x86_64.AppImage
```

!!! warning "A downloaded AppImage is not executable yet"

    Browsers save it without the execute bit, and most file managers
    respond to a double-click on a non-executable AppImage by doing
    **nothing at all**, with no error and no dialog. If clicking the file
    seems to be ignored, run the `chmod` above first. When something else
    is wrong, launch it from a terminal rather than the file manager:
    that is where the reason gets printed.

The AppImage bundles GTK and the other native libraries Octa needs, so
you do not need the system packages listed under
[Build from source](#build-from-source).

From 0.21.0 the AppImage carries its own update information, so
[AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate) and
AppImage managers that read the same information can bring it to the
latest release, downloading only the parts that changed:

```bash
appimageupdatetool Octa-*-x86_64.AppImage
```

!!! note "FUSE"

    AppImages mount themselves via FUSE. Octa's AppImage carries a
    statically linked FUSE runtime, so it does not need the `libfuse2`
    package that Ubuntu 22.10 and later, and Mint 22, no longer install.
    Releases up to and including 0.17.1 predate that change and do need
    it. On those, or on a host without `/dev/fuse` at all (some minimal
    containers), use the built-in extract-and-run fallback:

    ```bash
    ./Octa-*-x86_64.AppImage --appimage-extract-and-run
    ```

### Install via `install.sh`

A release tarball (and a source checkout) ships `install.sh`. Once you have
downloaded and extracted a release archive, run it from inside the extracted
directory.

**Given no argument it installs into `/usr/local` (`/usr` on Arch Linux), and
that needs root.** There is no unprivileged default: pass a prefix you own if
you do not want to use `sudo`. The script checks this before it copies
anything, so a run without the necessary rights stops with a message instead
of half-installing.

System-wide, into `/usr/local`:

```bash
sudo ./install.sh
```

User-local, no sudo:

```bash
./install.sh ~/.local
```

The script installs:

- the `octa` binary to `<prefix>/bin/`
- the icon to `<prefix>/share/icons/hicolor/scalable/apps/octa.svg`
- a desktop entry to `<prefix>/share/applications/octa.desktop`
- the man page to `<prefix>/share/man/man1/octa.1`
- the attribution bundle (`THIRD_PARTY_LICENSES.md`, `NOTICE` and
  `licenses/`) next to the binary, satisfying the Apache-2.0 / MIT /
  BSD / OFL notice requirements for the bundled crates and fonts.

The script resolves the `octa` binary in this order:

1. a pre-built `octa` next to the script (a release archive), or
2. a `target/release/octa` from a local source build.

If neither exists and the Rust toolchain is installed, it builds Octa from
source (see [Build from source](#build-from-source)). To install the latest
release without a local checkout or toolchain, use the
[Quick install](#quick-install-recommended) one-liner, which downloads
`get-octa.sh` and lets it fetch and install the release for you.

### Uninstall

```bash
sudo ./uninstall.sh
```

Or, matching your install prefix:

```bash
./uninstall.sh ~/.local
```

### Arch Linux

Octa is available on the AUR in two flavours, install using paru or yay:

```bash
paru -S octa              # builds from source
paru -S octa-bin          # installs the pre-built binary
```

### Build from source

Building requires a C compiler and a few GTK / X11 / fontconfig
libraries. **`asciidoctor`** is optional, but `install.sh` uses it
to render the man page from `docs/cli/octa.1.adoc` so `man octa`
works; without it the install succeeds but the man page is skipped.

```bash
sudo apt-get install -y \
  libgtk-3-dev libxcb-render0-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev libxkbcommon-dev libssl-dev \
  libfontconfig1-dev libfreetype6-dev \
  asciidoctor
```

Then with [`rustup`](https://rustup.rs/) installed, clone the repository:

```bash
git clone https://github.com/thorstenfoltz/octa.git && cd octa
```

Build a release binary (it lands at `target/release/octa`):

```bash
cargo build --release
```

---

## macOS

Releases ship a single macOS build, for **Apple Silicon (arm64)** Macs. Intel
Macs are not covered by a pre-built bundle; build from source instead (see
below).

### One-line install (recommended)

```bash
curl -fsSL https://raw.githubusercontent.com/thorstenfoltz/octa/master/get-octa.sh | bash
```

This downloads the latest release, checks it against the release's
`SHA256SUMS`, puts `Octa.app` into `~/Applications` and links the command
line tool to `~/.local/bin/octa`. No password is needed. A file `curl`
downloads is not marked as quarantined, so macOS opens Octa without the
Gatekeeper warning below. To install into `/Applications` instead (admin
accounts), pass the folder:

```bash
curl -fsSL https://raw.githubusercontent.com/thorstenfoltz/octa/master/get-octa.sh | bash -s -- /Applications
```

Run the same command again to update. Octa cannot update itself on a Mac,
so when a new version is out, **Help > Check for updates** shows this command
(with the folder of your copy, if it is not `~/Applications`), ready to copy. See
[Updates](../reference/updates.md#macs).

### Pre-built `.app` bundle

Download the macOS archive (`octa-<version>-macos-aarch64.tar.gz`) from the
[releases page](https://github.com/thorstenfoltz/octa/releases). Double-click
it in Finder to extract it, and drag `Octa.app` into `/Applications` (or
`~/Applications`).

Octa is **ad-hoc signed but not notarised**, so macOS Gatekeeper
refuses the first launch of a copy downloaded with a browser:
*"Octa.app cannot be opened because the developer cannot be
verified"* (or, on macOS 15 Sequoia and later, *"Apple could not verify
Octa.app is free of malware"*). Two ways past it (and a third fix for the
[*"is damaged"*](../troubleshooting.md#macos-app-reported-as-damaged)
variant):

=== "Option A: Open Anyway"

    1. Double-click `Octa.app` and click **Done** (or **OK**) when macOS
       refuses.
    2. Open **System Settings > Privacy & Security**, scroll down to
       *"Octa.app was blocked"* and click **Open Anyway**.
    3. Confirm with your password and **Open Anyway** once more.

    macOS remembers the decision for that copy of the app, so later
    double-clicks open it normally. On macOS 14 and older, Control-click
    `Octa.app` and choose **Open** also works; macOS 15 removed that
    shortcut.

=== "Option B: strip the quarantine attribute"

    ```bash
    # See whether the bundle is quarantined
    find /Applications -maxdepth 1 -name "Octa.app" -exec xattr {} \;

    # Strip it
    xattr -d com.apple.quarantine /Applications/Octa.app
    ```

    If the strip above succeeds but the warning persists, or you see
    *"Octa.app is damaged and can't be opened"* (only "Move to Trash"
    button), use the recursive form:

    ```bash
    xattr -cr /Applications/Octa.app
    ```

### Open files from Finder

Right-click a data file in Finder and choose **Open With > Octa**: Finder
lists Octa for the formats it reads (CSV, Parquet, Excel, SQLite, DuckDB and
the rest) without making it the default app, so a double click still opens
what it opened before. To make Octa the default for one kind of file, select
a file, press **Cmd+I**, pick Octa under **Open with** and click **Change
All...**. A file dropped on Octa's Dock icon opens too. Files go to the Octa
already open, or start it.

### Run from the command line

```bash
/Applications/Octa.app/Contents/MacOS/octa [file]
```

Optionally link it onto your `PATH`. `/usr/local/bin` does not exist on a
fresh Apple Silicon Mac, so use a folder in your home:

```bash
mkdir -p ~/.local/bin
ln -s /Applications/Octa.app/Contents/MacOS/octa ~/.local/bin/octa
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zprofile
```

The one-line install does the first two lines for you.

### Build from source

```bash
brew install harfbuzz freetype gtk+3
cargo build --release
# binary at target/release/octa
```

### Uninstall

```bash
rm -rf /Applications/Octa.app
```

---

## Windows

### Microsoft Store (recommended)

Install Octa from the
[Microsoft Store](https://apps.microsoft.com/detail/9PF9BVRT9PX4):

- One click to install, with **no SmartScreen prompt** (the Store signs the
  package), so the *"Windows protected your PC"* screen never appears.
- Windows keeps Octa **up to date automatically** in the background.
- Clean uninstall from **Settings -> Apps**.

After installing, Windows may ask whether to let Octa open data files such as
`.csv` or `.parquet` by default; that choice is yours and is managed by Windows
under **Settings -> Apps -> Default apps**, not by Octa.

> Store installs are updated by the Store itself, so they have no **Help ->
> Check for updates** entry; **Help -> Updates in the Microsoft Store...** opens
> Octa's Store page instead. The check at launch still tells you when a new
> version is out, since the Store can take a few days to offer it. Release
> notes still appear after an upgrade. Every other install path below keeps the
> full in-app updater. See [Updates](../reference/updates.md).

### Pre-built binary

Download the Windows archive (`octa-<version>-windows-x86_64.zip`) from the
[releases page](https://github.com/thorstenfoltz/octa/releases), extract it
and run `octa.exe`, no installation step needed. Place it wherever you
like (`Desktop`, `C:\Tools\`, etc.) and double-click to launch.

!!! warning "First-launch SmartScreen prompt"

    Octa is **not code-signed**, so on first launch Windows shows
    *"Windows protected your PC"*. Click **More info** → **Run
    anyway**. Subsequent launches open without the prompt. The
    [Microsoft Store](https://apps.microsoft.com/detail/9PF9BVRT9PX4) build is
    signed and never shows it.

### Install via `install.ps1` (recommended, no admin)

`install.ps1` downloads the latest release, verifies its checksum, and
installs Octa into a **per-user** directory (`%LOCALAPPDATA%\Programs\Octa`)
so it needs **no administrator rights**. It also removes the
mark-of-the-web from the downloaded binary, so the unsigned exe usually
launches **without** the SmartScreen prompt.

Grab `install.ps1` from the repository root (it is a standalone script, not
part of the release zip, since it downloads the zip for you). From
PowerShell, in the folder where you saved it:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
```

Or run it straight from GitHub without saving it first:

```powershell
irm https://raw.githubusercontent.com/thorstenfoltz/octa/master/install.ps1 | iex
```

Options:

- `-Version 1.2.3` installs a specific release instead of the latest.
- `-InstallDir "D:\Apps\Octa"` installs elsewhere.
- `-NoShortcut` skips the Start Menu shortcut.

To uninstall, delete the install directory and the Start Menu shortcut at
`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Octa.lnk`.

### Install via `install.bat` (system-wide, needs admin)

If you want Octa in `C:\Program Files\Octa` for all users:

1. Right-click `install.bat` and choose **Run as administrator**.
2. The script copies `octa.exe` to `C:\Program Files\Octa`, adds the
   directory to your user `PATH`, and creates a Start Menu shortcut.
3. Restart any open terminals to pick up the `PATH` change.

### Run from the command line

```cmd
octa.exe path\to\file.parquet
```

### Build from source

Building needs [`rustup`](https://rustup.rs/) with the default MSVC
toolchain plus a C/C++ compiler, because DuckDB and SQLite are
compiled and linked in. Install **Visual Studio Build Tools** with the
*Desktop development with C++* workload, then:

```cmd
git clone https://github.com/thorstenfoltz/octa.git
cd octa
cargo build --release
```

The binary lands at `target\release\octa.exe`, ready to run in place or
copy anywhere you like. No GTK or X11 packages are needed on Windows;
Octa uses the native window and file dialogs.

### Uninstall

1. Delete `C:\Program Files\Octa`.
2. Remove `C:\Program Files\Octa` from your `PATH` (**Settings →
   System → About → Advanced system settings → Environment
   Variables**).
3. Delete the Start Menu shortcut at `%APPDATA%\Microsoft\Windows\Start
   Menu\Programs\Octa.lnk`.

---

## Check a download

This step is optional. It proves that a file from the
[releases page](https://github.com/thorstenfoltz/octa/releases) was built by
Octa's own release workflow on GitHub, from the public source code, and has
not been changed since. It works for the files of release 0.22.2 and later,
but not for the **Source code** archives GitHub adds to each release by itself.

You need the [GitHub CLI](https://cli.github.com/) (`gh`), signed in once with
`gh auth login`. Any GitHub account will do. Then run this in the folder you
downloaded to:

```bash
gh attestation verify octa-0.22.2-linux-x86_64.tar.gz --repo thorstenfoltz/octa
```

Put in the name of the file you have, and check the file as you downloaded it:
the archive, not the program inside it.

- **Verification succeeded** means the file is genuine. The lines below it
  name the workflow that built it, `.github/workflows/release.yml`.
- **No attestations found** or **HTTP 404: Not Found** means GitHub knows no
  such file. It was changed, it did not come from the releases page, or it is
  older than 0.22.2. Download it again from the releases page.

Without the GitHub CLI you can still check that a download arrived whole. Each
release has a `SHA256SUMS` file with the checksum of every other file. Download
it into the same folder, then compare:

=== "Linux"

    ```bash
    sha256sum --check --ignore-missing SHA256SUMS
    ```

=== "macOS"

    ```bash
    shasum -a 256 --check --ignore-missing SHA256SUMS
    ```

=== "Windows"

    ```powershell
    Get-FileHash octa-0.22.2-windows-x86_64.zip
    Get-Content SHA256SUMS
    ```

    The two values for the zip must be the same, in capital or small letters.

A checksum shows a broken download. It does not show who built the file, since
it comes from the same place. `get-octa.sh`, `install.ps1` and the update inside
Octa compare the checksum by themselves.

Copies from the Microsoft Store are signed by the Store and need no check. The
Docker image has no such proof.

## Verify the install

After installation, open a terminal and run:

```bash
octa --help
```

You should see Octa's usage text with the action flags
(`--schema`, `--head`, `--convert`, `--sql`, `--mcp`, etc.) listed. If you
get *"command not found"*, the binary isn't on your `PATH`, so
either move it somewhere on `PATH` or invoke it via its full path.

To launch the GUI:

```bash
octa                            # empty window
octa path/to/file.parquet       # open a file in a tab
octa file1.csv file2.json       # open multiple files (one tab each)
```

These action flags run a single operation and exit
without launching the GUI. See the
[CLI overview](../cli/index.md) for details.

On Linux, the install scripts (`install.sh` and the AUR
`octa` / `octa-bin` packages) also install a man page, so
**`man octa`** gives you the full reference at a terminal. The
same content lives on this site under
[CLI → Man Page](../cli/man-page.md).

## Other programs some features use

Octa needs nothing else to open, edit, query and save files. A few features
hand part of their work to a program you install yourself, and only those
features stop working without it:

| Program                      | Needed for                                                                        |
|------------------------------|-----------------------------------------------------------------------------------|
| `git`                        | Comparing with an earlier commit, Cell History, Git marks in the folder sidebar   |
| `aws`, `az`, `gcloud`        | Cloud storage **Sign in** and bucket lists, IAM / Entra ID / ADC database sign-in |
| `ollama`                     | The assistant on a local model                                                    |
| `claude`, `copilot`, `codex` | The assistant on a Claude, GitHub Copilot or ChatGPT plan instead of an API key   |

Octa finds each one on your `PATH`. Install the ones you need before you use
those features; [Other programs Octa works with](../reference/external-programs.md)
has the install commands and what each program is used for. If a feature says a
program is missing although you installed it, see
[Troubleshooting](../troubleshooting.md#another-program-is-missing).

## Where settings are stored

| Platform | Path                                                                               |
|----------|------------------------------------------------------------------------------------|
| Linux    | `$XDG_CONFIG_HOME/octa/settings.toml` (defaults to `~/.config/octa/settings.toml`) |
| macOS    | `~/Library/Application Support/Octa/settings.toml`                                 |
| Windows  | `%APPDATA%\Octa\settings.toml`                                                     |

The settings file is generated on first launch with defaults. What else lies in
that folder is listed in the
[Settings Reference](../reference/settings.md#what-else-is-in-the-folder).

## See also

- [First Steps](first-steps.md) is a short tour for someone who has
  just launched Octa.
- [Supported formats](supported-formats.md) lists every format Octa
  reads and the subset it can write back.
- [Settings reference](../reference/settings.md) documents every
  preference the config file can carry.
- [Other programs Octa works with](../reference/external-programs.md)
  lists the optional programs some features use: Git, the cloud CLIs,
  Ollama, and the Claude, Copilot and Codex CLIs.
- [Troubleshooting](../troubleshooting.md) covers install-time
  gotchas (system libs, gatekeeper warnings, missing fonts).

[Continue with First Steps :material-arrow-right:](first-steps.md){ .md-button }
