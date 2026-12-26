# Cloud Storage

Browse and open files directly from Amazon S3 (and S3-compatible providers
such as IONOS, MinIO, and Cloudflare R2), Azure Blob Storage, Google Cloud
Storage, and your own SFTP and WebDAV servers (Nextcloud, ownCloud, NAS
boxes). Saving back to the cloud is **off by default** and must be turned on.

![Cloud/SFTP connections sidebar](../assets/screenshots/cloud-sidebar.png){ .screenshot-placeholder }

## Add a connection

![Settings cloud storage section](../assets/screenshots/cloud-settings.png){ .screenshot-placeholder }

Open **Settings → Cloud storage** and click **Add connection**.

You can also start from the sidebar: the **Cloud/SFTP connections** section has a
**+ Add** button that opens Settings at the Cloud storage section with a
blank form. It sits in the header rather than the connection list, so it is
there even when you have no connections yet and the list is empty.

The form fields:

| Field                  | Meaning                                                                                                                                                          |
|------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| **Name**               | Label shown in the sidebar.                                                                                                                                      |
| **Provider**           | S3, Azure Blob, GCS, SFTP, or WebDAV / Nextcloud. The last two have their own fields, see [SFTP and WebDAV servers](#sftp-and-webdav-servers).                   |
| **Bucket / Container** | The S3 bucket, Azure container, or GCS bucket.                                                                                                                   |
| **S3 endpoint**        | Leave empty for real AWS. Set it for an S3-compatible provider; those usually also need **Path-style addressing** on, and a local MinIO may need **Allow HTTP**. |
| **Region**             | S3 region (real AWS).                                                                                                                                            |
| **AWS profile**        | A named profile for SSO sign-in (resolved through the AWS CLI). Leave empty for ambient credentials.                                                             |
| **Storage account**    | Azure only.                                                                                                                                                      |

### Test the connection

**Test connection**, beside **Save connection**, connects with what the form
holds now, saved or not, and saves nothing. It asks one short question
where the connection starts, so it stays quick however big the bucket is: a
bucket or its path prefix is asked for its first object, an SFTP or WebDAV
folder is listed, and an account-level connection lists the account's
buckets. It says **Connection OK**, or why it could not connect. A secret typed into the
form is tried before the stored one, so a new key can be tried before you
save it. An SFTP test always signs in afresh, so a session the sidebar
already holds never answers for a wrong password.

### Connection scope

When you add a connection, the **Scope** field controls what it targets:

- **Whole bucket** (default) - the connection targets one specific bucket or
  container. The sidebar roots at that bucket.
- **Path prefix** - confine the connection to a folder inside the bucket (for
  example `team-a/`). Useful when you only have read access to part of a
  bucket; the browser roots at that folder and cannot navigate above it.
- **Account level** - the connection lists every bucket or container in the
  account; you pick one to browse. This needs broader permissions (S3
  `ListAllMyBuckets`, Azure container list, GCS bucket list) **and** the
  provider CLI installed (`aws` / `az` / `gcloud`). If the CLI cannot
  enumerate buckets, add a bucket-scoped connection instead.

Because each provider scopes bucket listing differently, an account-level
connection sees only one account/project at a time. To cover several, make one
connection per scope:

- **AWS / S3** - buckets belong to the credential's account. Set the **Profile**
  field to a named AWS profile (for example an SSO profile); one connection per
  account.
- **Azure** - containers belong to a storage account. Set the **Account** field
  to the storage account name; one connection per account.
- **Google Cloud** - buckets belong to a **project**. For an account-level GCS
  connection, set the **GCP project** field to the project id (leave empty for
  your active `gcloud` project), and optionally the **gcloud account** email if
  you have several logged-in accounts. Make one connection per project.

### Credentials

Octa resolves credentials in this order:

1. A **secret you save** on the connection.
2. The **ambient** environment: `AWS_*` variables, a cached SSO session, an
   Azure CLI login, or Google application-default credentials.

- **S3 / S3-compatible**: save an **Access key ID** + **Secret** for static
  keys, or use a profile / `aws sso login` for AWS SSO.
- **Azure**: save an account key or a **SAS token**, or sign in with the Azure
  CLI.
- **GCS**: uses application-default credentials
  (`gcloud auth application-default login`) or `GOOGLE_*` environment
  variables. The only keys the form takes are an **HMAC access ID** and
  **HMAC secret**, which nothing but Delta and Iceberg tables in a
  [library](libraries.md#delta-iceberg-and-lance-tables) uses: DuckDB reaches
  Google Cloud Storage with HMAC keys alone. Google issues them under Cloud
  Storage settings, Interoperability. They are kept like any saved secret,
  and **Clear secret** removes them too.

Saved secrets are stored in your operating system keyring when available,
otherwise in `settings.toml`. **Clear secret** removes a stored secret.

### Public / anonymous buckets

For a **public, read-only** bucket or container, tick **Public / anonymous
access** in the connection form. Octa then skips request signing entirely, so
it opens with no credentials and no sign-in. Without it, a public Azure
container would redirect to a login and fail. The sidebar shows the connection
as `(public)`.

**Change the order** of saved connections with the `::` handle in front of
each one: drag it up or down, or click the arrows to move it one place. The
Cloud sidebar and every connection picker show them in this order once you
press **Apply** or **Save**.

When two saved connections cover the same address, the most specific one is
used, whatever the order: a connection for the bucket over an account-level
one, and of two for the same bucket the one with the longer folder. Its
credentials, **Allow writes** and **Ask before the Assistant uses this
connection** apply. Two that are equally specific, for example two
connections to one bucket without a folder, or two account-level connections
of one kind, are refused with both named: give one of them a **Path prefix**
or remove one. Connection names are unique too, ignoring capitals.

## SFTP and WebDAV servers

Two more kinds sit in the same list: **SFTP** and **WebDAV / Nextcloud**.
Once saved they behave like a bucket in the sidebar: browse, open, save
back, copy, move, delete, Union and "List contents as table". Writing still
needs **Allow writes on this connection**.

**SFTP** asks for the host, the port (22 unless told otherwise), your user
name and how to sign in: your SSH agent, a private key file (with its
passphrase if it has one) or a password. Passwords and passphrases go into
the system keyring, or into `settings.toml` as plain text when there is none.
Octa checks the server against `~/.ssh/known_hosts`: a
server it has never seen is refused unless you tick **Accept a new host
key**, and a server whose key has changed is always refused. **Start
folder** is where the sidebar opens, for example `/home/anna`.

Saving back writes a hidden `.octa-part` file next to the target first and
swaps it in when the upload is complete, so a dropped connection never
leaves a half-written file under the real name. On a server that offers it
(OpenSSH does) the swap is one step, so the old file keeps its name until
the new one replaces it. Other servers have the old file removed just
before the swap. Copying within one server moves the bytes through Octa
(SFTP has no server-side copy); moving is the server's own rename.

**WebDAV** asks for the server address, your user name and an app password.
For Nextcloud and ownCloud the address is
`https://host/remote.php/dav/files/USER/`, also shown under **Files
settings** in the Files app; create the app password under **Settings >
Security**. Synology, QNAP and other NAS boxes show their WebDAV address in
their own settings. Plain `http://` is refused unless you tick **Allow
HTTP**.

## Hugging Face datasets

**Hugging Face dataset** in the same list reads a dataset from the
[Hugging Face Hub](https://huggingface.co/datasets), where many public
datasets live. Its files show up in the sidebar like a bucket's: open them,
use them in [SQL](sql.md) or a [library](libraries.md), union them, list them
as a table, or copy them to your own storage.

- **Hugging Face dataset**: the dataset as `owner/name`, for example
  `nyu-mll/glue`. Pasting its address from the website works too, also one
  that already points at a branch (`.../tree/v1.0/...`).
- **Revision**: the branch, tag or commit to read. Empty means `main`.
- **Mirror**: only for a Hugging Face mirror or a private Hub. Empty means
  `huggingface.co` (or `HF_ENDPOINT` when it is set).
- **Access token**: only for private and gated datasets. Public ones need no
  account. Make a read token under **Settings > Access Tokens** on
  huggingface.co, and accept a gated dataset's terms on its page first. Without
  a token in the connection, Octa uses `HF_TOKEN` when it is set, as the Hub's
  own tools do. The token goes into the system keyring, or into
  `settings.toml` as plain text when there is none.

A dataset is **read-only** in Octa: Move, Delete, **Save here** and **Allow
writes on this connection** are greyed. Copying its files to another
connection works.

Large CSV and JSON datasets usually also have a **Parquet copy** that the Hub
keeps for you: set **Revision** to `refs/convert/parquet` (or write
`@~parquet` in an address). Parquet opens faster and keeps the column types.

The same dataset works without a saved connection as an address in DuckDB's
form, `hf://datasets/owner/name/path/file.parquet`, with `@revision` after the
name for another branch:

```bash
octa --head hf://datasets/nyu-mll/glue/cola/train-00000-of-00001.parquet
octa --cloud-ls "hf://datasets/nyu-mll/glue@~parquet/"
```

Only datasets are read, not models or spaces. Big datasets stay big: the
usual row limit and **Load whole table** apply to every file you open.

## Signing in: CLI or browser

Connections that authenticate a user (rather than using static keys, a SAS
token, a service-account key, or being public) can sign in two ways.

### With the vendor CLI (the default)

Which program each cloud needs, and how to install it, is listed under
[Other programs Octa works with](../reference/external-programs.md).

A **Sign in** button appears for connections that use the cloud's official CLI.
It shells out to the CLI, which opens your browser, completes the sign-in, and
keeps a long-lived session on disk that it refreshes for you:

| Provider | Command                                   |
|----------|-------------------------------------------|
| S3       | `aws sso login` (plus `--profile` if set) |
| Azure    | `az login`                                |
| GCS      | `gcloud auth application-default login`   |

The CLI path needs no setup in Octa and rarely re-prompts (it refreshes
automatically), so it is recommended on a workstation you control. Its one
requirement is that the CLI is installed and signed in.

Octa keeps what `az` and `aws` hand it until shortly before it runs out, so it
does not ask again on every click. After switching to another account in a
terminal, use **Refresh** on the connection.

When the CLI is missing, the connection shows a **"Sign in needs CLI"** note
instead of the button (hover it for the reason).

### Browser sign-in without a CLI (bring your own OAuth client)

For **Azure Blob** and **GCS**, you can instead sign in through your browser
with no CLI at all, using an OAuth client you register once in your own cloud
console. This is the fallback for machines where the CLI is not available, and
is set per connection.

- Pros: needs no CLI; works anywhere a browser does.
- Cons: a one-time app registration, and in this first version the browser
  session lasts about an hour with no background refresh, so you sign in again
  when it expires. For long unattended sessions, prefer the CLI.

Setup is a one-time registration per provider:

- **Google**: create an OAuth client of type **Desktop app** in the Google
  Cloud console; put its client ID in **OAuth client ID** and its client secret
  in the connection's secret field.
- **Azure**: register an application as a **public client** in Microsoft Entra
  ID with the redirect URI `http://localhost` and public-client flows enabled;
  put its client ID in **OAuth client ID** and your directory (tenant) ID in
  **Azure tenant**.

Once a client ID is set, a **Sign in with browser** button appears on the
connection form. It opens your browser, catches the redirect on a local port,
and caches the resulting access token for this session. The connection is then
marked **Signed in via browser** in the connection list.

!!! note "Windows: no WSL required"
    All three CLIs ship native Windows installers (the AWS CLI MSI, the Azure
    CLI MSI, the Google Cloud SDK installer). If your CLI only lives inside
    WSL, native-Windows Octa will not see it - install it on Windows, or use
    static keys / a SAS token instead. As an alternative install Octa and the
    CLI in WSL2 and start Octa from there.

## Browse and open

Open the sidebar with **File > Cloud/SFTP connections**. Click a connection to list
its bucket root, expand folders to drill in, and click a file to open it.

- Listings load on a background thread and are cached, so re-expanding a folder
  is instant.
- Clicking a file downloads it to a temporary copy and opens it in a new tab,
  exactly like a local file, so every supported format works.
- **Refresh** re-lists a connection (for example after signing in, or after the
  bucket changed underneath you).
- **Sort** (next to the Connections header) orders the files in every folder by
  name, last-modified date (newest / oldest), or size (largest / smallest).
  Folders always sort by name and stay at the top.
- The **search box** under the header narrows the tree to matching names as you
  type. **Search all** (or <kbd>Enter</kbd>) looks through every object below
  the expanded connections, including folders you have not opened. See
  [Sidebar Search](sidebar-search.md).
- To read an opened object again from the bucket, right-click its tab and
  choose **Refresh**. See [Refresh a Tab](refresh-tab.md).

**Hide a connection** you rarely open: right-click it and choose **Hide**.
It leaves the tree, and a greyed **Hidden (n)** line at the bottom counts what
is hidden. Click that line to see them, then **Show** beside one (or **Show** on
its right-click menu) puts it back. Hiding only tidies the tree: the connection
stays in Settings, in every picker, in the command line and the MCP server, and
libraries built on it keep working. **Search all** leaves hidden connections
out.

## Union several objects

**Ctrl-click** objects to select them instead of opening them, or **drag**
across the list to rubber-band a run of them. Dragging to the top or bottom
edge scrolls the list, so a selection can reach past the objects currently on
screen; hold **Ctrl** while dragging to add to what is already selected. A
plain click without dragging still just opens the object.

A **_N_ selected** bar appears at the top of the cloud section with a
**Union...** button; right-clicking any selected object offers the same
**Union** in its context menu.

Octa downloads the selected objects in the background and opens the
[Union](union-tables.md) dialog over them, with the same column
reconciliation as any other union. A folder of partitioned `part-*.parquet`
files becomes one table without opening a tab per object, and the objects
need not share a format.

A plain click still just opens the object, and clears the selection.

To take a whole folder instead, right-click the folder itself and choose
**Union tables in this folder...**, or **Union tables in this folder and
subfolders...** for a recursive sweep. Folder unions stop at the **Folder union
file cap** in [Settings > Performance](../reference/settings.md#performance),
500 files by default, and the status bar reports how many were skipped.

## Copy, move and delete

Right-click an object **or a folder** in the cloud tree: **Copy to...**,
**Move to...** and **Delete**. All three work on a single object, on a whole
folder (every object under it is included), or on **everything you have
selected**: right-click any highlighted object and the menu entries show the
count, e.g. **Copy to... (7)**. Right-clicking an object that is _not_ part of
the selection still acts on that one object alone.

**Copy to...** and **Move to...** open a small dialog with two fields: the
target connection (any saved connection, not just the one you started from) and
the destination path, with the resolved URL shown underneath so you can see
exactly where it lands. A bucket, an SFTP server and a WebDAV folder are all
targets, in either direction: a file from S3 can go onto an SFTP server, and
one from the server into a bucket.

When you pick a connection other than the source's, the path starts in that
connection's start folder (its prefix, or an SFTP server's **Start folder**),
with the source's name: `data/2026/sales.csv` from a bucket becomes
`home/anna/sales.csv` on a server that starts in `/home/anna`. Picking the
source's own connection again brings back its own path. Once you type into the
path yourself, switching the connection leaves it alone. A connection to a
whole account keeps the source's path, since only you know which bucket is
meant.

A **folder** source needs a destination ending in `/`, and the folder's shape is
recreated underneath it. **Several selected objects** likewise need a folder
destination, and each keeps its own name side by side in it, whatever folders
they came from. When two of them have the same filename, the later ones get a
number: `jan/report.csv` and `feb/report.csv` arrive as `report.csv` and
`report_2.csv`.

### Before it starts, and while it runs

Before a copy or move starts, Octa looks at both sides. It starts at once when
nothing gets overwritten and the size is under **Ask before cloud copies over
(GB)** ([Settings > Performance](../reference/settings.md#performance), 10 by
default). Otherwise the window first shows
what is ahead and waits for **Start now**:

- the number of files and their size
- whether the provider copies them itself or everything goes through this
  computer, where the provider may charge for data that leaves its cloud
- how many files at the destination get overwritten, and how many are already
  there unchanged and left out

The window names the setting and its current number below the summary. The limit
stops no copy, it only decides when the summary comes first. `0` shows it every
time.

While it runs, the window shows the files and the size done so far.
**Stop** ends the work. Files already done stay, a file that is only half
through is given up, and one the provider copies itself is finished first.
Start again to go on with the rest. Closing the window or quitting Octa stops
the work in the same way. All three ask first once it has run for more than a
minute. To keep it running out of the way, minimise the window.

When the operation has finished, the **Cancel** button becomes **Done** -
there is nothing left to cancel, and the result line above it says what
happened.

### Which way the data goes

Two things happen behind that dialog, and the difference matters for large
objects:

- **Within one bucket**, the provider copies server-side. No bytes travel
  through Octa, so a 100 GB object costs one API call. An SFTP server is the
  exception: it has no copy of its own, so there the bytes pass through Octa.
  An S3 object over 5 GB is copied in parts, still on the server, as many at
  once as the connection's **Parallel connections** allow.
- **Between two buckets of one provider** the provider copies server-side
  too: S3 to S3 on the same service (AWS, or the same S3-compatible
  address), Google Cloud to Google Cloud, and Azure between two containers
  of one storage account when the connection signs in with the account key.
  The destination's sign-in asks for the copy, so it must be allowed to
  read the source. When it is not, Octa streams instead, as below.
- **Everything else** (S3 to Google Cloud, a bucket to an SFTP server, two
  Azure accounts), the object is streamed in 8 MiB blocks straight into the
  destination, as many blocks at once as the connection's **Parallel
  connections** allow. Memory stays flat no matter how big the object is.

A **move** is a copy followed by deleting the source, because object stores have
no rename. In a folder, each file is deleted at the source as soon as it has
arrived, never before. When a big move between two clouds stops partway, every
file is therefore whole in one of the two places; run the move again and it goes
on with the ones still at the source. A file that lands in the source folder
while the move runs stays there. Within one bucket or one SFTP server, a move
that would put a file where another file of the same folder still is (`a/`
moved to the top, holding both `a/x` and `a/a/x`) is refused.

A file that changes while it is being moved is not deleted, and the move says
so. The same happens when source and target are one place reached through two
connections (`localhost` and `127.0.0.1`, for example), so a move onto itself
loses nothing. A move needs **Allow writes** on both connections, because it
deletes at the source.

Pressing **Delete** (`Entf` on a German keyboard) with objects selected and the
pointer over the cloud list opens the same confirmation as the menu entry.
`Backspace` does the same, for Mac keyboards without a forward-delete. The key
never deletes on its own: the confirmation always appears first. It is ignored
while anything else has keyboard focus, such as a search box or the SQL editor,
so a Delete meant for something else cannot reach a selection left behind in the
sidebar.

!!! warning "Delete cannot be undone"
    Unless the bucket has versioning enabled, a deleted object is gone. The
    dialog says so, and a folder delete says how it differs. There is no
    trash to recover from.

The connection's own **Allow writes** applies, exactly as it does for saving.
With it off, the dialog refuses before touching anything.

A folder may hold any number of objects. A folder copy leaves out
every object the destination already holds unchanged: the same size, written
after the source last changed. (Contents are not compared: each store makes
its own checksums, so they say nothing across two of them.) So when a big copy
stops or fails partway, run it again and it goes on where it stopped; the
summary says how many objects were already there. One object picked by name is
always copied, and a move leaves nothing out: since it deletes the source, it
copies every file, also over one of the same size at the destination.

### From the command line

The same operations without the GUI, using saved connections when one covers
the URL and ambient credentials otherwise:

```bash
octa --cloud-ls s3://bucket/prefix/            # one folder level
octa --cloud-ls s3://bucket/ --recursive       # everything under it

octa --cloud-get s3://bucket/data.parquet --out ./data.parquet
octa --cloud-put ./data.parquet --to s3://bucket/data.parquet

octa --cloud-copy s3://a/data/ --to gs://b/backup/     # streamed across clouds
octa --cloud-move s3://a/old.csv --to s3://a/archive/old.csv
octa --cloud-delete s3://a/old.csv
octa --cloud-delete s3://a/scratch/ --recursive

octa --list-connections                        # saved cloud + database connections
```

`--cloud-delete` on a folder requires `--recursive`, so a stray trailing slash
cannot turn a one-object delete into a recursive one.

### From the assistant or MCP

The tools `copy_object`, `move_object` and `delete_object` do the same thing,
and `list_objects` browses. They are **write tools**: `octa --mcp-read-only`
drops them, and a chat profile without **Allow writes** never sees them.

The in-app assistant asks you before it uses a connection, once per chat,
unless the connection's **Ask before the Assistant uses this connection** box
is off. See [Connections ask first](chatbot.md#connections-ask-first).

### How many objects at once

A job that handles many objects at once works on several of them at the same
time: a union of a selection or a folder, a folder copy, move or delete, and
a folder comparison. How many is **Parallel cloud connections** in
[Settings > Performance](../reference/settings.md#performance), 8 by default.

A connection can set its own number in its form, under **Parallel
connections**. Leave it empty to use the Settings value. Lower it for a
server that allows only a few sessions at once, as many SFTP servers do, and
raise it for a bucket on a fast link. A copy between two connections goes at
the pace of the stricter one, and so does a union or comparison that spans
several. With **1** the objects are worked through one by one, as before.
A failure stops the job at the first object that failed, in the order the
folder lists them; objects not started by then are left alone. The command
line takes the same number as `parallel=N` in
[`--add-connection`](../cli/cloud.md).

## Saving back

By default, cloud-opened files are **read-only**: pressing **Save** shows a
reminder and does nothing. **Save as** to a local path always works and
detaches the tab from the cloud.

To save back to the object, turn on **Allow writes on this connection** for
the connection it came from, in **Settings > Cloud storage**. Writing is
permitted per connection and nowhere else: there is no second, global switch
to also satisfy. Then **Save** writes the tab back to its original
object. Uploads run in the background, in blocks sent several at once, so a
big file never has to fit in memory; the status bar reports success or failure.

Closing the tab, or quitting Octa, waits until the upload has finished and then
goes on by itself. When that takes more than a moment, a window names the file:
**Close without waiting** closes right away, and **Cancel** leaves everything
open. The tab is read-only while it waits. If the upload fails, the tab counts
as unsaved again and Octa asks what to do with it. Quitting waits for files on
their way from **Save to cloud/SFTP...** too.

Saving again before the first upload has finished is fine: uploads to the same
file run one after the other, so the newest save always arrives last.

The checkbox is off for every new connection. Tick it only on the connections
you actually want to write to. The rest stay strictly read-only, and the
connection list marks them with "writes off".

!!! note "Why writing is off by default"
    The write toggle mirrors Octa's other write-protection switches. Cloud
    objects are often shared and versioned, so an accidental overwrite is worth
    a deliberate opt-in.

### Writing from the assistant and MCP

The same per-connection **Allow writes** switch lets the in-app
[assistant](chatbot.md) write to the cloud: ask it to save a result to a cloud
URL (`s3://bucket/out.parquet`, `gs://...`, `az://...`) and tools like
`write_table`, `convert`, and `run_sql` (with `write_to`) upload it, to buckets
you have saved as a connection.

The headless [MCP server](../mcp/index.md) (`octa --mcp`) also writes to cloud
URLs, using ambient credentials (the same chain its reads use). There is no
in-app switch for the MCP server; run it with `--mcp-read-only` to drop every
write tool entirely.

## Earlier versions of a file

With versioning turned on for a bucket, right-click a file and pick
**Earlier versions...** (or use **File > Earlier versions...** on its tab) to
open, compare or restore a version the bucket keeps. See
[Earlier versions: files in cloud storage](earlier-versions.md#files-in-cloud-storage).

## Save an open table to the cloud or SFTP

**File > Save to cloud/SFTP...** writes the table in the active tab as a file
into a bucket, onto an SFTP server or into a WebDAV folder, whatever the tab
came from: a local file, a database table, a query result. The tab itself
stays as it was, still tied to its own source. To start in a particular
folder, right-click that folder (or a connection) in the cloud tree and pick
**Save the active tab here...**.

The dialog asks for two things:

- **Connection**: any saved connection. It needs **Allow writes on this
  connection**; one without it is marked "writes off" in the list.
- **Path**: where the file goes, ending in its name. It starts with the
  connection's start folder (or the folder you right-clicked) and the tab's
  file name, and the address it resolves to is shown underneath. The ending
  decides the format, as in **Save as**: `.csv`, `.parquet`, `.xlsx` and so
  on. On a connection to a whole account, start the path with the bucket.

After **Save**, the same questions as **Save as** follow when they apply:
which rows while a search or filter hides some, and for a `.csv` how to write
it. The table is written to a private temporary folder first and uploaded in
the background, in blocks, so its size does not matter. The status bar says
when it is there, and the folder in the cloud tree lists it if it is open. The
temporary copy is removed once the upload is over.

A table that is still loading, or holds only part of its file, uploads only
the rows it holds. The dialog then says so and offers **Load all rows** first.
A large-file tab uploads the whole file, in the formats its **Save as** can
write (CSV, TSV, Parquet, JSON, JSON Lines).

Without any cloud connection, the dialog says so and has a button that opens
**Settings > Cloud storage**. On the command line, save locally and use
`octa --cloud-put FILE --to URL`.

## Load a file into a database

Right-click a file in the cloud tree and pick **Load into database...** to
write it into a table of one of your database connections, without opening it
first. The **Load into database...** shortcut (unbound by default, see
[Shortcuts](../reference/shortcuts.md)) does the same for the cloud file in
the active tab. The window is the one that copies a table between
connections: pick the target connection (it needs **Allow writes**), the
schema, the table name (it starts as the file's name) and a mode, **Create
new**, **Append**, **Replace** or [**Update matching
rows**](working-with-databases.md#updating-matching-rows). The entry is greyed
until a database connection allows writes.

**Load** downloads the file to this computer in blocks, then writes every row,
with no row limit. A file larger than **Ask before cloud copies over (GB)** and
a **Replace** of a table that exists wait for **Start now** first, and **Stop**
works as it does when [copying a
table](working-with-databases.md#before-it-starts-and-while-it-runs):

- A **Parquet** file goes in as it is. Any other file is read the way Open
  reads it, so its columns get the types Octa shows (a postcode `01067` stays
  text), and turned into a temporary Parquet file first. Such a file is held
  in memory once while that happens, as when you open it.
- Into **PostgreSQL, MySQL/MariaDB, Redshift or YugabyteDB** DuckDB writes the
  rows straight into the server (the fast lane of a copy, binary COPY into
  PostgreSQL), so they never enter Octa's table model.
- Into **any other engine**, and for **Update matching rows**, Octa reads the
  Parquet file in batches of 50,000 rows and writes each batch, the first with
  the chosen mode, the rest appended. An empty file still creates its table.

**Append** matches the columns by name, not by their order, and capitals do not
matter. A column the table does not have is refused.

The downloaded copy and the temporary Parquet file are deleted when the load
is over. On the command line, `--db-write-table SCHEMA.TABLE --db NAME`
takes a cloud address as its file, read whole like any other file.

## Connection status and signing out

Each connection's name carries its provider in brackets - `(S3)`, `(Azure)`,
or `(GCS)` - so you can tell them apart at a glance. Under the name the sidebar
shows how it authenticates - **Public**, **Saved keys**, or **Sign-in** - and,
once you have expanded it at least once, whether the bucket was **reachable**
(green) or **not reachable** (red). The status reflects the last listing, not a
live connection.

A connection that uses **saved keys** has a **Sign out** button that removes
its stored credentials from this computer (the same as **Clear secret** in
Settings), after a confirm. That is local only; a browser SSO session lives in
the cloud CLI, so you end that there (for example `aws sso logout`).

## Is it always connected?

No. Object storage is not a persistent session - every list, open, and save is
an independent request. A saved connection is just **configuration** (the
bucket plus how to authenticate), like a bookmark; it stays in the list across
restarts but nothing is "connected" in between, and nothing drains while idle.

## Reading from a web address

Anywhere Octa takes a file it also takes a URL. A plain `http://` or `https://`
address is downloaded to a temporary file and then read like any other file, so
it needs no configuration at all:

```bash
octa --schema https://example.org/exports/sales.csv
```

The format is taken from the URL's path and any query string is ignored, so a
signed link ending `sales.csv?token=...` still reads as CSV. A URL with no
extension falls back to content sniffing. Reading is one-way: Octa never writes
back to a web address, and a non-2xx response is an error naming the status
code rather than a file, so a 404 page is never parsed as a one-column table.

Cloud object URLs (`s3://`, `az://`, `gs://`) are different: they resolve
through your saved cloud connections and their credentials.

### Why agents cannot fetch internal addresses

When the URL comes from an agent (the MCP server or the assistant) rather than
from you, Octa resolves the host and refuses anything that is not globally
routable: loopback, private ranges, link-local, and unique-local IPv6. It does
not follow redirects on that path either.

The reason is specific. An assistant reads documents, and a document can
contain a URL. Without this rule, a spreadsheet holding
`http://169.254.169.254/latest/meta-data/iam/security-credentials/` could talk
the assistant into fetching your cloud credentials and putting them in a tab,
and a profile confined to open tabs could reach any service on your network.
Addresses you type yourself are not restricted.

## Opening a file from a web address

**File > Open URL...** takes an `http://` or `https://` address, downloads the
file and opens it in a new tab. The download runs in the background, so the
window stays usable while it happens.

### When the link sends you somewhere else

A link can bounce you on to a different address, and the file you end up with
is the one at the end of that chain, not the one you typed. Octa follows the
chain itself, and if it ended somewhere other than the address you gave, it
shows you both and asks before opening anything. The file is already
downloaded at that point but nothing has been opened, so declining costs you
nothing.

That question is on by default and lives under **Settings > Opening files > Ask
about redirects**. Turning it off asks you to confirm, because the
confirmation is the only place a changed destination is visible: with it off,
Octa opens whatever the link finally points at without mentioning that it
changed.

One case is refused outright rather than offered as a choice: an address on
the public internet that redirects inward, to your own machine or your own
network. You asked for a public host, so being sent inside is not a preference
to confirm.

## Command line and MCP

The same job without the GUI:

- Command line: [Cloud storage from the CLI](../cli/cloud.md)
- MCP: [`list_objects`](../mcp/tools/list_objects.md), [`copy_object`](../mcp/tools/copy_object.md), [`move_object`](../mcp/tools/move_object.md), [`delete_object`](../mcp/tools/delete_object.md)
