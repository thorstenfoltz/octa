# Cloud storage from the CLI

Browse, transfer and delete cloud objects without opening the GUI. The same
code runs behind the sidebar's right-click menu and the MCP tools, so all three
behave identically.

## Credentials

A URL is matched against your saved connections (`Settings > Cloud storage`)
first, so its endpoint, region and credentials apply. If none covers the URL,
Octa falls back to the ambient chain, exactly as `octa --mcp` does:

- **S3**: `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY`, or a cached SSO session
- **Azure**: `az login`, plus `AZURE_STORAGE_ACCOUNT` (an `az://` URL cannot
  carry the account name)
- **GCS**: Google application-default credentials (`gcloud auth
  application-default login`)
- **SFTP**: `sftp://[user@]host[:port]/path/file.csv`. Without a saved
  connection Octa signs in through your SSH agent, as the URL's user (else
  your login name), and checks the host strictly against `~/.ssh/known_hosts`.
- **WebDAV**: `davs://host/path/file.parquet` needs a saved connection, since
  the URL cannot carry the user name and app password.

`octa --list-connections` prints what is saved (names and targets only, never
secrets), for both cloud and database connections. See
[Managing connections](#managing-connections) to add and remove them without
the Settings dialog.

## Browsing

```bash
octa --cloud-ls s3://bucket/prefix/        # one folder level
octa --cloud-ls s3://bucket/ --recursive   # flatten everything (cap 100,000)
octa --cloud-ls gs://bucket/ -f json       # any --format works
```

The listing is a normal Octa table: `type`, `name`, `key`, `size`, `modified`,
so `-f json` or `-f csv` pipes straight into other tools.

## Download and upload

```bash
octa --cloud-get s3://bucket/data.parquet --out ./data.parquet
octa --cloud-put ./data.parquet --to s3://bucket/data.parquet
```

Read actions also accept a cloud URL directly, so you rarely need
`--cloud-get`:

```bash
octa --schema s3://bucket/data.parquet
octa --sql s3://bucket/sales.parquet -q 'SELECT count(*) FROM data'
```

## Copy, move, delete

```bash
octa --cloud-copy s3://a/data.csv --to s3://a/backup/data.csv
octa --cloud-copy s3://a/data/  --to gs://b/backup/      # folder, across clouds
octa --cloud-move s3://a/old.csv --to s3://a/archive/old.csv
octa --cloud-delete s3://a/old.csv
octa --cloud-delete s3://a/scratch/ --recursive
```

A source ending in `/` is a folder and the operation is recursive; the folder's
shape is recreated under the destination.

**Within one bucket** the provider copies server-side: no bytes pass through
Octa, so a 100 GB object costs one API call. An SFTP server has no copy of
its own, so a copy within one is streamed too. **Between two buckets of one
provider** (S3 on one service, Google Cloud, two containers of one Azure
account signed in with the account key) the provider copies as well, when
the destination's sign-in may read the source. **Anything else** is streamed
in 8 MiB blocks into a multipart upload, as many blocks at once as the
connection's `parallel=N` allows, so memory stays flat whatever the size. The command reports which path ran:

```
copied 42 object(s), 10485760 bytes (streamed)
```

### Things that are refused

| Situation                                          | Why                                                          |
|----------------------------------------------------|--------------------------------------------------------------|
| `--cloud-delete` on a folder without `--recursive` | A stray trailing slash should not become a recursive delete. |
| Copying a folder into itself or a descendant       | The result is never what was meant.                          |
| Objects of one folder landing on one another       | `a/` to the top of its bucket, holding `a/x` and `a/a/x`.    |

A folder may hold any number of objects. Run again, a folder copy
leaves out the objects already at the destination unchanged (the same size,
written after the source last changed) and says how many, so one that stopped
partway goes on where it stopped. A folder move deletes each object at the
source as soon as it has arrived, so run again it goes on with the rest. It
copies every object, also over one of the same size at the destination.

!!! warning "Delete cannot be undone"
    Unless the bucket has versioning enabled, a deleted object is gone. There is
    no trash. `--cloud-move` to an archive prefix is the reversible option.

## Earlier versions

A bucket with versioning on (S3, Azure Blob Storage, Google Cloud Storage)
keeps every version a change replaces. `--versions` lists them for one file,
newest first, and `--version-id` reads one:

```bash
octa --cloud-ls s3://bucket/sales.csv --versions
octa --cloud-get s3://bucket/sales.csv --version-id 3HL4kqtJlcpX --out ./sales-old.csv
octa --cloud-copy s3://bucket/sales.csv --version-id 3HL4kqtJlcpX --to s3://bucket/sales.csv
```

The listing has `version_id`, `modified`, `size` and `current`. The id is the
provider's own: an S3 version id, an Azure version id (a time stamp), a Google
Cloud generation number. `--cloud-copy` with `--version-id` copies that version
of one file, read once and written once; onto the file's own address it
restores it, and the bucket keeps what the file held until then as a version.
`--version-id` does not go with `--cloud-move` (moving a version would delete
the file it came from), and `--versions` takes no `--recursive`. A store
without versions (SFTP, WebDAV, Hugging Face, or a bucket with versioning off)
says so.

## Exit codes

`0` on success, `1` on any failure (bad URL, missing credentials, refusal). The
human-readable summary goes to **stderr**, so `-f json` output on stdout stays
pipeable.

## Managing connections

The Settings dialog is not the only way to save a connection. `--add-connection`
takes one `key=value,key=value` spec, so provisioning a container or a CI job is
a single line:

```bash
export S3_KEY='AKIAEXAMPLE:wJalrXUtnFEMI/K7MDENG'
octa --add-connection 'kind=s3,name=prod,bucket=my-bucket,region=eu-central-1,allow_writes=true' \
     --secret-env S3_KEY

octa --add-connection 'kind=postgres,name=warehouse,host=db.internal,database=analytics,user=reader' \
     --secret-env PGPASSWORD

octa --add-connection 'kind=duckdb,name=warehouse_file,file=/data/warehouse.duckdb'
octa --add-connection 'kind=sqlite,name=app,file=/srv/app/app.sqlite,allow_writes=true'

octa --remove-connection warehouse
```

A spec whose name matches a saved connection, ignoring capitals, updates that
connection. `--remove-connection` takes a name or an id. A name two saved
connections share is refused and nothing is removed, so use the id that
`--list-connections` prints.

SFTP and WebDAV take their own keys. `auth=` is `agent` (the default),
`password` or `key` (with `key=` naming the private key file); the secret
variable then holds the password or the key's passphrase:

```bash
octa --add-connection "kind=sftp,name=Files,host=files.example.com,user=anna,auth=agent"
octa --add-connection "kind=sftp,name=Box,host=u123.example.de,port=23,user=u123,auth=password" --secret-env SFTP_PW
octa --add-connection "kind=webdav,name=Cloud,url=https://cloud.example.com/remote.php/dav/files/anna/,user=anna" --secret-env NC_APP_PW
```

A Hugging Face dataset takes `dataset=` (its `owner/name`, or its web
address) and optionally `revision=`; a private or gated one needs a token in
the secret variable. Datasets are read-only, so `allow_writes` is refused:

```bash
octa --add-connection "kind=hf,name=GLUE,dataset=nyu-mll/glue"
octa --add-connection "kind=hf,name=Ours,dataset=acme/sales,revision=v2" --secret-env HF_TOKEN
```

A public dataset needs no connection at all:
`octa --head hf://datasets/nyu-mll/glue/cola/train-00000-of-00001.parquet`.

**The secret is never a command-line argument.** `--secret-env` names an
environment variable and the value is read from there, so it stays out of `ps`
output, shell history and any process listing.

| Field              | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
|--------------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `kind=`            | Cloud: `s3`, `azure`, `gcs`, `sftp`, `webdav`, `hf`. Database: `postgres`, `mysql`, `mssql`, `oracle`, `redshift`, `cockroachdb`, `yugabytedb`, `hana`, `mongodb`, `cassandra`, `elasticsearch`, `opensearch`, `dynamodb`, `cosmosdb`, `firestore`, `clickhouse`, `exasol`, `trino`, `athena`, `snowflake`, `databricks`, `bigquery`, `duckdb`, `sqlite`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `name=`            | What you will refer to it as. Required.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Cloud keys         | `bucket`, `region`, `endpoint`, `prefix`, `account`, `profile`, `account_level`, `anonymous`, `allow_writes`, `force_path_style`, `allow_http`, `parallel` (any kind: how many objects at once in a folder copy, move, delete, union or comparison, default the Settings value). SFTP: `host`, `port`, `user`, `auth`, `key`, `accept_new_host_key`, `prefix`. WebDAV: `url`, `user`. Hugging Face: `dataset`, `revision`, `endpoint` (a mirror).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Database keys      | `host`, `port`, `database`, `user`, `allow_writes`, `query_timeout`. On Oracle, `database=` is the service name; on Trino the default catalog; on Athena the Glue database; on Databricks the SQL warehouse id; on BigQuery your own project id, which runs every query and pays for it, with `also_show=` naming more projects for the tree (such as `bigquery-public-data`, several separated by `;`; the older `billing_project=` is still read and turned into this shape); on SAP HANA the tenant database; on Cassandra the keyspace; on DynamoDB the AWS region; on Firestore the Google Cloud project. DynamoDB and Firestore take `host=` only for DynamoDB Local or the emulator; Cosmos DB takes the account address. On DynamoDB `user=` is the access key id. A spec value cannot hold a comma, so `host=` names one server; a MongoDB replica set or Cassandra cluster with several listed servers is set up in Settings (one Cassandra node is enough, it announces the rest). MongoDB also takes `srv=true` for a `mongodb+srv` address and `authsource=` (the auth database, default `admin`). BigQuery also takes `billing_project=`, the project queries run in and are billed to (default the `database=` project; a public dataset such as `bigquery-public-data` needs your own project here). Elasticsearch, OpenSearch and ClickHouse also take `password_over_http=true`, which sends the password or API key over a plain `http://` address to another computer; leave it out unless you trust the network (see [Elasticsearch and OpenSearch](../usage/database-connections.md#elasticsearch-and-opensearch)). BigQuery and Firestore sign in with Application Default Credentials. PostgreSQL, Redshift, CockroachDB, YugabyteDB, MySQL, SAP HANA, MongoDB and Cassandra also take `sslmode` (`disable`, `prefer`, `require`, `verify-ca`, `verify-full`, or MySQL's `disabled`, `preferred`, `required`, `verify_identity`, in any case), `sslrootcert` (the CA file) and `hostaddr` (an IP address to dial instead of `host`); see [Encryption (SSL mode)](../usage/database-connections.md#encryption-ssl-mode). |
| File database keys | `file` (the path, which must exist) and `allow_writes`. Any other key is refused, and so is `--secret-env`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |

What the secret variable should hold:

| Connection   | Value                                                                             |
|--------------|-----------------------------------------------------------------------------------|
| Database     | The password. DynamoDB: the secret access key. Cosmos DB: the account key.        |
| S3           | `ACCESS_KEY_ID:SECRET_ACCESS_KEY`, optionally `:SESSION_TOKEN`.                   |
| Azure        | The storage account key, or a SAS token (recognised by its `sig=`).               |
| GCS          | Nothing: GCS uses application-default credentials. Add it without `--secret-env`. |
| SFTP         | The password, or the private key's passphrase. Nothing for `auth=agent`.          |
| WebDAV       | The (app) password.                                                               |
| Hugging Face | An access token. Nothing for a public dataset.                                    |

Any of them also accepts the JSON form Octa stores internally, for cases the
shorthand does not cover.

A GCS connection can also hold an HMAC key pair, which only Delta and Iceberg
tables in a [library](../usage/libraries.md#delta-iceberg-and-lance-tables)
use: give it as `ACCESS_ID:SECRET` in a variable named by `--hmac-env`. Like
`--secret-env`, it never appears on the command line.

### Behaviour worth knowing

- **Adding a name that already exists replaces it**, keeping the id and
  therefore the stored secret. Re-running the same script is idempotent. Keys
  you leave out revert to their defaults, so give the whole spec each time.
- **Unknown keys are an error.** `buckett=` fails with the list of real keys
  rather than quietly creating a connection that points nowhere.
- **`allow_writes` defaults to false**, here as everywhere. A connection added
  from the CLI is read-only until you say otherwise.
- **`--remove-connection` also deletes the stored secret**, so nothing is left
  orphaned in the keyring.
- Only password authentication (plus SFTP's agent and key file) can be
  expressed in a spec. AWS IAM, Azure AD,
  key-pair JWT and browser sign-in need fields and interactive steps that do
  not fit in one line; configure those in the Settings dialog.

## Running without a desktop

Octa's CLI and MCP server run fine in a container, but two things a desktop
provides are missing there, and both have an explicit lever.

### Where settings live: `OCTA_CONFIG_DIR`

Everything Octa persists is one file, `settings.toml`. It is normally found via
`XDG_CONFIG_HOME` / `HOME` (Linux), `APPDATA` (Windows) or
`~/Library/Application Support` (macOS). A distroless container usually has
**none** of those set, in which case Octa has nowhere to read or write and says
so instead of pretending:

```
error: no config directory: set OCTA_CONFIG_DIR to a writable path
```

`OCTA_CONFIG_DIR` overrides the lot, on every platform, and is used verbatim (no
`octa` subdirectory appended):

```bash
docker run --rm \
  -e OCTA_CONFIG_DIR=/config -v "$PWD/octa-config:/config" \
  -v "$PWD:/data" octa --list-connections
```

The official image sets `OCTA_CONFIG_DIR=/config` already, so
`-v ./octa-config:/config` is enough.

### No OS keyring: `OCTA_NO_KEYRING`

Secrets prefer the OS keyring and fall back to `settings.toml` (chmod 0600)
when there is none. A container has no D-Bus and therefore no Secret Service,
so the fallback is what always happens; setting `OCTA_NO_KEYRING=1` skips the
lookup rather than waiting for it to fail. The official image sets it.

When a secret lands in the plaintext fallback, every command that stores one
says so:

```
secret stored in settings.toml as plain text (no OS keyring available)
```

If that plaintext matters to you, mount `settings.toml` from a real secret
store (a Kubernetes secret, a bind mount from a host vault) rather than baking
it into an image layer.

## See also

- In the app: [Cloud Storage](../usage/cloud-storage.md), [Cloud Inventory](../usage/cloud-inventory.md), [Earlier Versions](../usage/earlier-versions.md#files-in-cloud-storage)
- MCP: [`list_objects`](../mcp/tools/list_objects.md), [`copy_object`](../mcp/tools/copy_object.md), [`move_object`](../mcp/tools/move_object.md), [`delete_object`](../mcp/tools/delete_object.md)
