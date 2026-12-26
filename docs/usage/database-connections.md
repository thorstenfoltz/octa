# Database Connections

Connect Octa to twenty-two live database engines, and to DuckDB and SQLite files: browse schemas and tables in
the sidebar, open a table read-only, query the server in its own SQL
dialect, join server tables against local files, copy tables between
servers, and (only when you opt in) write data back.

Supported engines:

- **PostgreSQL**
- **MySQL / MariaDB**
- **Microsoft SQL Server**
- **Oracle Database** (12.1 and later)
- **Amazon Redshift** (speaks the PostgreSQL wire protocol)
- **CockroachDB** and **YugabyteDB** (both speak the PostgreSQL wire protocol)
- **SAP HANA** (HANA Cloud and on-premise HANA 2.0)
- **ClickHouse** (HTTP interface)
- **Exasol**
- **Trino** (HTTP statement API)
- **Amazon Athena** (JSON API, requests signed with SigV4)
- **Snowflake** (SQL API)
- **Databricks** (SQL warehouse Statement Execution API)
- **Google BigQuery** (REST `jobs.query`)
- **MongoDB** (including MongoDB Atlas; queried in its own language, see [MongoDB](#mongodb))
- **Apache Cassandra** (CQL; see [Apache Cassandra](#apache-cassandra))
- **Elasticsearch** and **OpenSearch** (REST; see [Elasticsearch and OpenSearch](#elasticsearch-and-opensearch))
- **Amazon DynamoDB** (PartiQL; see [Amazon DynamoDB](#amazon-dynamodb))
- **Azure Cosmos DB** for NoSQL (see [Azure Cosmos DB](#azure-cosmos-db))
- **Google Firestore** (no SQL; see [Google Firestore](#google-firestore))
- **DuckDB** and **SQLite** files on this computer (see [DuckDB and SQLite files](#duckdb-and-sqlite-files))

Any managed or self-hosted service that speaks one of these wire
protocols works too, through the matching engine. In particular the
**PostgreSQL** and **MySQL / MariaDB** engines cover **Amazon RDS and
Aurora** (PostgreSQL- or MySQL-flavoured), **Azure Database for
PostgreSQL / MySQL**, **Google Cloud SQL**, and plain self-hosted
servers - pick PostgreSQL or MySQL and point the host at the managed
endpoint. These managed services also unlock their cloud IAM sign-in
options (AWS IAM, Microsoft Entra, Google Cloud SQL IAM) in the
authentication picker. [Which engine for my service](compatible-databases.md)
lists the managed services by name, with the engine each one takes.

Every driver is built into Octa, so nothing has to be installed beside it:
no Oracle Instant Client, no SAP HANA client, no MongoDB or Cassandra tools.

## Setting up a connection

![Database connection settings](../assets/screenshots/db-settings-connection.png)

Connections live under **Settings > Databases**. Each one stores:

- **Engine** - one of the twenty-two above. The authentication picker below
  only offers the methods that engine supports. For DuckDB and SQLite the
  form asks only for the **File** (with **Browse...**) and **Allow writes**;
  see [DuckDB and SQLite files](#duckdb-and-sqlite-files).
- **Host / Port / Database / Username** - the port pre-fills the
  engine's default (5432 PostgreSQL, 3306 MySQL, 1433 SQL Server, 1521
  Oracle, 5439 Redshift, 26257 CockroachDB, 5433 YugabyteDB, 8443
  ClickHouse, 8563 Exasol, 8443 Trino, 27017 MongoDB, 9042 Cassandra, 443
  for Athena / Snowflake / Databricks / BigQuery / SAP HANA Cloud). For
  MongoDB and Cassandra the **Host** may list several servers, separated
  by commas. For Oracle, Trino, SAP HANA, MongoDB, Cassandra and the
  warehouse engines the **Database** field does double duty:
    - **Oracle**: put the **service name** there (`FREEPDB1`,
      `ORCLPDB1`), not a database name. A listener that only accepts an
      old-style SID is not reachable.
    - **Trino**: the **default catalog** (`hive`, `iceberg`, `tpch`), used
      when nothing else names one. The sidebar browses every catalog
      regardless.
    - **Athena**: the **Glue database**. Athena also needs a workgroup and,
      unless the workgroup sets one, an S3 result location; both have
      their own fields in the form.
    - **Snowflake**: the account identifier is taken from the **Host**
      (the label before the first dot).
    - **Databricks**: put the **SQL warehouse id** in the Database
      field (the Statement API targets a warehouse).
    - **BigQuery**: put the **GCP project id** in the Database field;
      BigQuery datasets show up as schemas.
    - **SAP HANA**: the **tenant database** (`HXE` on HANA Express).
      Leave it empty for HANA Cloud and a single-tenant server.
    - **MongoDB**: the database to list. Empty lists every database the
      user may see.
    - **Cassandra**: the **keyspace**. Empty lists every keyspace.
- **Authentication** - the methods offered depend on the engine (see
  the table below).
- **Allow writes** - off by default; see [Writes](#writes).
- **Ask before the Assistant uses this connection**: on by default, so the
  [assistant](chatbot.md#connections-ask-first) asks you before it uses this
  connection, once per chat. Off, it uses the connection without asking.
- **Read datetimeoffset as a timestamp (UTC)** - SQL Server only, off by
  default. Off, a `datetimeoffset` column reads as text with its own
  offset (`2024-01-02 03:04:05.1234567 +02:00`), and a save writes exactly
  that back. On, it reads as a timestamp in UTC, so charts and date
  features work with it, and a save stores the same moment with offset
  +00:00.
- **DNS seed list (mongodb+srv)** and **Auth database** - MongoDB only. Tick
  the first for an address that starts with `mongodb+srv://`, as MongoDB
  Atlas gives it; the Auth database is where the user was created (empty
  means `admin`). See [MongoDB](#mongodb).
- **SSL mode / CA file / Connect via** - PostgreSQL, Redshift, CockroachDB,
  YugabyteDB, MySQL / MariaDB, SAP HANA, MongoDB and Cassandra: whether the
  connection is encrypted and whether the server's certificate is checked.
  See [Encryption (SSL mode)](#encryption-ssl-mode).

**Change the order** of saved connections with the `::` handle in front of
each one: drag it up or down, or click the arrows to move it one place. The
Databases sidebar, the SQL editor's **Run on** list and every connection
picker show them in this order once you press **Apply** or **Save**.

Each connection needs its own name: Save is greyed while another connection
has the same name, ignoring capitals. The command line and the assistant find
a connection by its name or id, so a name that two connections share (only
possible in a settings file from before this rule) is refused with both
listed, rather than resolved by their order.

### Authentication methods by engine

| Engine                    | Methods                                                                                            |
|---------------------------|----------------------------------------------------------------------------------------------------|
| PostgreSQL, MySQL/MariaDB | Password, AWS IAM (RDS), Microsoft Entra (Azure AD), Google Cloud SQL IAM                          |
| SQL Server                | Password, Microsoft Entra (Azure AD)                                                               |
| Oracle                    | Password                                                                                           |
| Trino                     | Password (basic over TLS), OAuth (browser SSO), Personal access token                              |
| Amazon Athena             | AWS IAM (every request is signed)                                                                  |
| Amazon Redshift           | Password, AWS IAM                                                                                  |
| ClickHouse, Exasol        | Password                                                                                           |
| Snowflake                 | Key-pair (JWT), Password, OAuth (browser SSO), OAuth (client credentials)                          |
| Databricks                | Personal access token, Microsoft Entra (Azure AD), OAuth (client credentials), OAuth (browser SSO) |
| Google BigQuery           | Application Default Credentials, Service-account key                                               |
| CockroachDB, YugabyteDB   | Password                                                                                           |
| SAP HANA                  | Password                                                                                           |
| MongoDB, Cassandra        | Password, or none (leave the username empty for a server without sign-in)                          |
| Elasticsearch             | Password, or none (empty username), API key (as Personal access token)                             |
| OpenSearch                | Password, or none (empty username), AWS IAM (every request is signed)                              |
| Amazon DynamoDB           | AWS IAM (every request is signed), Password (an access key id and secret access key)               |
| Azure Cosmos DB           | Password (the account key), Microsoft Entra (Azure AD)                                             |
| Google Firestore          | Application Default Credentials, Service-account key                                               |

A password is only one of the options. Several engines never use one at
all: they authenticate with a token, a private key, a browser sign-in, or
ambient cloud credentials. What each method needs:

- **Password**: a username and password. Stored in the system keyring,
  or in `settings.toml` as plain text when there is none. The same goes for
  every other secret of a connection. Offered by most engines but not all (BigQuery,
  for example, has no password mode).
- **AWS IAM (RDS)**: a token minted per connection via the aws CLI
  (`aws rds generate-db-auth-token`). Sign in first with
  `aws sso login`. An optional region overrides your aws CLI default.
  You can instead fill the **IAM Identity Center** fields (start URL,
  account ID, IAM role) to sign in with your browser from inside Octa
  (no `aws sso login`); Octa runs the Identity Center device flow, mints
  role credentials, and uses them to generate the RDS token. The aws CLI
  is still needed for that last signing step.
- **Microsoft Entra (Azure AD)**: no password. Octa gets a token either
  from the `az` CLI (`az account get-access-token`, after `az login`) or
  by signing you in through your browser from inside Octa (see
  [Two ways to sign in](#two-ways-to-sign-in-cli-or-browser)). It requests
  the right token audience per engine (SQL Server, Azure Database for
  PostgreSQL / MySQL, Databricks, or Azure Cosmos DB).
- **Google Cloud SQL IAM** (PostgreSQL / MySQL): no password. Octa gets a
  token either from the `gcloud` CLI (`gcloud sql generate-login-token`,
  after `gcloud auth login`) or via browser sign-in from inside Octa. The
  username must be the IAM principal (for example `user@example.com`, or
  the service-account name without the `.gserviceaccount.com` suffix for
  MySQL).
- **Key-pair (JWT)** (Snowflake): point **Private key path** at an
  unencrypted PKCS#8 RSA private key. Octa mints a signed login JWT
  locally on each connect.
- **OAuth (browser SSO)** (Snowflake, Databricks): sign-in opens in your
  browser and the redirect is caught on a local port. For Databricks this
  is user-to-machine OAuth against the workspace; the built-in
  `databricks-cli` public client is used by default, so no client ID or
  secret is required (set **OAuth client ID** only for a custom app).
- **OAuth (client credentials)** (Snowflake / Databricks): a
  machine-to-machine grant. Supply the **Client ID** (and client
  secret in the keyring); the token URL defaults per engine when left
  blank.
- **Personal access token** (Databricks): a Databricks PAT, stored in
  the keyring.
- **Application Default Credentials** (BigQuery, Firestore): uses gcloud ADC. Sign
  in first with `gcloud auth application-default login`.
- **Service-account key** (BigQuery, Firestore): point **Service-account key
  path** at the JSON key file; Octa exchanges it for an access token.

The **Test connection** button connects with the values currently in
the form (saved or not) and runs `SELECT 1`, so a wrong host, password,
or database name surfaces immediately instead of on first use.

### Two ways to sign in: CLI or browser

For **Microsoft Entra (Azure AD)**, **Google Cloud SQL IAM** and **AWS
IAM (RDS)** connections, Octa can obtain the credential it needs in two
ways. Both end up connecting the same way; they differ only in how you
authenticate and what has to be installed. (**Databricks** also offers a
browser sign-in as its own **OAuth (browser SSO)** auth mode, described
below; it has no vendor-CLI path.)

**1. Vendor CLI (the default, and nothing to fill in).** Press **Sign in
with browser** and Octa runs the vendor's own sign-in for you: `az login`,
`gcloud auth login` or `aws sso login`. That command opens your browser,
you sign in there, and from then on Octa asks the CLI for a fresh token on
every connect. The CLI keeps a long-lived session on disk and refreshes it
silently, so you rarely authenticate again. Which program each sign-in needs,
and how to install it, is listed under
[Other programs Octa works with](../reference/external-programs.md).

There is deliberately **no OAuth client ID to supply** on this path. The
vendor CLI is itself a registered OAuth application, which is why nothing
has to be registered by you. This is the same route DBeaver's *Default
credentials* option takes.

- Pros: no setup at all; the CLI refreshes for you; the recommended path
  on a workstation you control.
- Cons: the CLI must be installed. If it is not, Octa says so and shows
  the install command for your operating system, along with the
  alternative below.

**2. Browser sign-in with your own OAuth app (for locked-down machines).**
If you cannot install the vendor CLI, or your organisation blocks it, open
**Advanced** on the connection and paste the client ID of an OAuth app you
register once in your own cloud console. Octa then opens your system
browser itself and captures the credential directly, with no CLI involved.

- Pros: needs no CLI; works anywhere a browser does.
- Cons: a one-time app registration; and in this version the browser
  session lasts about an hour with no background refresh, so you sign in
  again when it expires.

Both can be set up at once. If a connection has a client ID, Octa uses its
own browser flow; otherwise it runs the vendor CLI's sign-in. Either way a
valid cached token is used first.

#### Setting up your own OAuth app

Only needed for path 2, and only once per provider:

- **Google**: in the Google Cloud console, create an OAuth client of type
  **Desktop app**. Put its client ID in **OAuth client ID** and its
  client secret in **OAuth client secret (Google)**, both under
  **Advanced** on the connection.
- **Azure**: in Microsoft Entra ID, register an application as a **public
  client** with the redirect URI `http://localhost` and public-client
  flows enabled. Put its client ID in **OAuth client ID** and your
  directory (tenant) ID in **Azure tenant**, both under **Advanced**.
- **AWS IAM Identity Center**: no registration. On an **AWS IAM (RDS)**
  connection, fill the **Identity Center start URL** (for example
  `https://acme.awsapps.com/start`), **AWS account ID** and **IAM role
  name** (plus the Identity Center region if it differs from the DB
  region). Octa runs the Identity Center device sign-in in your browser,
  mints temporary role credentials, and uses them to generate the RDS
  token (the aws CLI is still needed for that final signing step).
- **Databricks**: no registration and no fields. On a Databricks
  connection pick **OAuth (browser SSO)**; Octa signs in against the
  workspace with the built-in `databricks-cli` public client. Set an
  **OAuth client ID** only if you registered a custom app.

#### What the button does

**Sign in with browser** is always available on Azure AD, GCP IAM and AWS
IAM connections. Next to it Octa shows whether you are signed in and
roughly how long the token has left, with a **Sign out** button that
forgets it. The connection list marks a signed-in connection **Signed in
via browser**.

The sign-in is kept in your system keyring until the token expires, so it
survives a restart of Octa, and the [command line](../cli/databases.md) and
the MCP server use it too.

When a connection in the **Databases** sidebar cannot get a token (it
expired, or the CLI is signed out), the sidebar shows the error with a
**Sign in with browser** button right under it. That covers Azure AD, GCP
IAM, AWS IAM Identity Center, and Databricks and Snowflake browser sign-in. Once you are
signed in, the connection lists again on its own.

If the vendor CLI is missing, the button says which one, gives the install
command for your operating system (winget on Windows, Homebrew on macOS, a
link on Linux), and points at **Advanced** as the way that needs no CLI at
all. The message is selectable so you can copy the command straight out of
it.

## Reaching a database through a jump host

Most managed databases inside a company only answer from inside the network,
and the way in is a bastion you can reach over SSH. Without this the answer was
"open a tunnel in a terminal first"; now a connection can carry its own.

Open **SSH tunnel** on the connection and tick **Reach this database through a
jump host**. Fill in the bastion's host, your account on it, and how you sign
in:

- **SSH agent** (the default): uses the keys your agent already holds, so there
  is nothing to fill in and no passphrase to type. Needs an agent running:
  `ssh-agent` on Linux and macOS, Pageant or the OpenSSH agent on Windows.
- **Private key file**: the path to your key, for example
  `~/.ssh/id_ed25519`. Give the private key, not the `.pub` one. If it is
  encrypted, its passphrase goes in the field below and is kept in your system
  keyring (or `settings.toml`, as plain text, when there is none), in an entry
  separate from the database password.
- **Password**: your account password on the bastion, kept the same way.
  Many hardened bastions refuse passwords outright and want a key.

Octa opens the SSH connection when you first use the database connection, binds
a port on `127.0.0.1` and forwards it to the real server. One tunnel is shared
by every tab, query and write on that connection, and it stays up until Octa
closes. **Test connection** exercises the tunnel too, so a bad bastion reports
as an SSH error rather than a confusing database one.

Nothing else changes: `--db-*` on the command line and the database MCP tools
read the same saved connection, so they tunnel as well without any extra flags.

!!! note "The connection still names the real database"
    Only the socket goes to `127.0.0.1`. The **Host** field keeps naming the
    database itself, so TLS certificates, Microsoft Entra token audiences and
    error messages are all unchanged by tunnelling. Wherever a certificate is
    checked (PostgreSQL, Redshift and MySQL in the verify
    [SSL modes](#encryption-ssl-mode), SQL Server with Microsoft Entra), it is
    checked against the real hostname exactly as it would be without a tunnel.

    ClickHouse over HTTPS and Exasol are the exceptions: their clients cannot be
    told to dial one address and validate another, so through a tunnel they
    check the certificate against the tunnel endpoint. ClickHouse over plain
    HTTP, which is the usual internal case, is unaffected.

### Host keys

Octa checks the bastion's key against your `~/.ssh/known_hosts`, the same file
`ssh` uses.

- A **known and matching** key connects.
- An **unknown** host is refused, and the message says so. Connect to it once
  with `ssh` to record its key, or tick **Accept a new host key** to have Octa
  accept and remember it the first time, which is what `ssh`'s
  `StrictHostKeyChecking=accept-new` does.
- A **changed** key is always refused, whatever that tick box says. Either the
  server was rebuilt or something is impersonating it, and Octa will not guess
  which. Check, then remove the stale line from `known_hosts` yourself.

## Encryption (SSL mode)

PostgreSQL, Redshift, CockroachDB, YugabyteDB, MySQL / MariaDB, SAP HANA,
MongoDB and Cassandra connections have an **SSL mode** in the connection
form, named the way `psql` and the `mysql` client name it (the other engines
in the list use the PostgreSQL words):

| PostgreSQL       | MySQL           | Encrypted                 | Certificate checked                |
|------------------|-----------------|---------------------------|------------------------------------|
| disable          | disabled        | never                     | no                                 |
| prefer (default) | preferred       | when the server offers it | no                                 |
| require          | required        | always                    | no                                 |
| verify-ca        | not offered     | always                    | who signed it                      |
| verify-full      | verify_identity | always                    | who signed it, and the server name |

**prefer** is what `psql`, DBeaver and the `mysql` client do by default: the
connection is encrypted whenever the server can do it, and a self-signed or
privately signed certificate is fine. What it does not do is prove which
server answered. For that, pick **verify-ca** or **verify-full**. Those also
refuse a server that offers no encryption at all, which prefer would accept
and read in the clear.

A connection saved by an earlier version of Octa has no SSL mode yet and gets
prefer. Earlier versions behaved differently in two ways. They checked a
PostgreSQL or Redshift server's certificate even then, so a server with a
private or self-signed certificate that was refused before now connects. And
they did not encrypt a MySQL connection that signs in with a password at all,
which prefer now does whenever the server can. To keep a certificate checked,
set the connection to verify-full (verify_identity on MySQL).

**CA file** is a PEM file holding the authority that signed the server's
certificate. The verify modes need it whenever that authority is not one
your system already trusts: a Kubernetes operator's own CA, the AWS RDS
certificate bundle, a company CA. It is trusted for this connection only,
next to the system's. PostgreSQL checks against your system's authorities
plus this file; MySQL checks against the list of authorities built into Octa
plus this file.

The file lives **on the computer Octa runs on**, not on the server: Octa
reads it from that path each time it connects (pick it with **Browse...**,
or type a path; `~/` means your home folder). For the command line and the
MCP server it is the machine running them. It holds only public
certificates, nothing secret, so it needs no protecting. Where to get it:

| Server                       | Where its CA comes from                                                                                                                     |
|------------------------------|---------------------------------------------------------------------------------------------------------------------------------------------|
| Kubernetes (CloudNativePG)   | the cluster's secret `<cluster>-ca`, key `ca.crt` (see the [kubectl command](#postgresql-in-kubernetes-through-kubectl-port-forward) below) |
| AWS RDS / Aurora             | AWS's [certificate bundle](https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/UsingWithRDS.SSL.html), e.g. `global-bundle.pem`          |
| A company or self-run server | the server's administrator, or the `root.crt` / `ca.pem` the server was set up with                                                         |
| A self-signed certificate    | the server's certificate itself, e.g. `/etc/ssl/certs/ssl-cert-snakeoil.pem` on Debian and Ubuntu, copied to your computer                  |

One kind of self-signed certificate cannot be checked this way: one marked
as a certificate authority, which `openssl req -x509` makes by default.
Octa's TLS library refuses it in the verify modes even as the CA file,
where psql accepts it; see
[Troubleshooting](../troubleshooting.md#the-servers-certificate-was-not-accepted).

Keep it wherever you like. If you already use `psql` with a verify mode, the
file is probably at libpq's default place, `~/.postgresql/root.crt`
(`%APPDATA%\postgresql\root.crt` on Windows); point Octa there with
**Browse...**, since Octa expands `~/` in a typed path but not `%APPDATA%`.
Octa does not look there on its own: an empty CA file means only the
system's authorities.
If your company's CA is installed in your operating system's certificate
store, PostgreSQL connections already trust it and need no CA file.

**Connect via** is an IP address to dial instead of **Host**. Host then only
names the certificate, so verify-full keeps working when the server is
reached through a port-forward. It is not used while the connection goes
through a [jump host](#reaching-a-database-through-a-jump-host), because the
tunnel already decides where to dial.

A sign-in with a token (AWS IAM, Microsoft Entra, Google Cloud SQL IAM)
always travels encrypted: there, disable and prefer act as require.

MySQL has no verify_ca in Octa: its driver cannot check who signed a
certificate without also checking the name. verify_identity with Connect via
covers the same cases. The same holds for SAP HANA and MongoDB, which offer
no verify-ca either.

Two engines read prefer their own way:

- **MongoDB** cannot fall back from TLS to plain text, so prefer means TLS
  for a DNS seed list (MongoDB Atlas requires it) and plain text for a
  host name, as `mongosh` does. Pick require for a self-run server that
  encrypts.
- **SAP HANA** and **Cassandra** try TLS first and, when the server does
  not answer it, connect again in plain text, as prefer does on MySQL.

When a server's certificate is refused, the error says so and points at the
SSL mode, the CA file and Connect via.

### Host localhost, and how other tools compare

**Host `localhost` works** with prefer, require and verify-ca (the last
with the CA file, unless your system already trusts the authority). Only
**verify-full** looks at the name, and it compares the name you typed in
**Host** with the names written in the certificate. A server's certificate
almost never names `localhost`, so verify-full through a port-forward refuses
`localhost`. That is the check doing its job: psql, DBeaver and the mysql
client refuse in exactly the same place. To have the name checked anyway,
put a name from the certificate in **Host** and `127.0.0.1` in **Connect
via**.

| Tool             | Default without SSL settings              | Checks the certificate by default | verify-full through a port-forward                                                    |
|------------------|-------------------------------------------|-----------------------------------|---------------------------------------------------------------------------------------|
| psql (libpq)     | `sslmode=prefer`                          | no                                | `host=` a name from the certificate, `hostaddr=127.0.0.1`                             |
| DBeaver (pgJDBC) | `ssl=false`, which pgJDBC reads as prefer | no                                | no field for it on PostgreSQL connections; the usual workaround is a hosts-file entry |
| mysql client     | `--ssl-mode=PREFERRED`                    | no                                | VERIFY_IDENTITY checks the name you connect to, so the same hosts-file workaround     |
| Octa             | prefer / preferred                        | no                                | **Host** = a name from the certificate, **Connect via** = `127.0.0.1`                 |

So Octa's default connects wherever these tools do with theirs. The
hosts-file workaround (a line such as `127.0.0.1 mycluster-rw.mynamespace.svc`
in `/etc/hosts`, or in `C:\Windows\System32\drivers\etc\hosts` on Windows)
works in Octa too, but Connect via does the same for one connection without
touching the system.

### PostgreSQL in Kubernetes through kubectl port-forward

`kubectl port-forward svc/mycluster-rw 5432:5432 -n mynamespace` makes a
CloudNativePG cluster reachable on `localhost`, but its certificate is signed
by the cluster's own CA and names the cluster service, not `localhost`.

- **prefer** or **require**: connects as it is. Encrypted, certificate not
  checked.
- **verify-ca**: save the cluster's CA and give it as the CA file, Host
  `localhost`.

    ```bash
    kubectl get secret mycluster-ca -n mynamespace \
      -o jsonpath='{.data.ca\.crt}' | base64 -d > mycluster-ca.crt
    ```

- **verify-full**: the same CA file, Host `mycluster-rw.mynamespace.svc`
  (a name the certificate carries) and Connect via `127.0.0.1`.

The same connection from the command line:

```bash
PGPASS=... octa --add-connection 'kind=postgres,name=k8s,host=mycluster-rw.mynamespace.svc,hostaddr=127.0.0.1,database=app,user=app,sslmode=verify-full,sslrootcert=/home/me/mycluster-ca.crt' --secret-env PGPASS
```

!!! warning "kubectl port-forward stops after an encrypted connection closes"
    When a client closes an encrypted connection, the PostgreSQL server ends
    it with a TCP reset, and `kubectl port-forward` treats that reset as fatal
    and exits ("lost connection to pod"). It is not specific to Octa: `psql`
    triggers it the same way, while unencrypted connections do not. It is a
    known kubectl problem
    ([kubectl#1169](https://github.com/kubernetes/kubectl/issues/1169),
    [postgres-operator#3547](https://github.com/CrunchyData/postgres-operator/issues/3547));
    a fix was proposed but not merged
    ([kubernetes#117493](https://github.com/kubernetes/kubernetes/pull/117493)).

    Browsing, open tabs and the SQL panel share one connection that stays
    open, so ordinary work does not trigger it. Closing one does:
    **Test connection** (it connects on its own and hangs up), applying
    Settings (Octa then reconnects), jobs that open a connection of their
    own (exporting tables, copying between servers, comparing with a
    table), and command-line or MCP queries. Keep the forward running in a
    loop that restarts it:

    ```bash
    while true; do kubectl port-forward svc/mycluster-rw 5432:5432 -n mynamespace; done
    ```

### Attach and server-to-server copy

**Attach** in the SQL panel and the fast copy between two servers go through
DuckDB's own PostgreSQL and MySQL clients, which follow the connection's SSL
mode too. YugabyteDB goes through the PostgreSQL client as well. CockroachDB
does not, since it refuses the binary copy that client reads with, so a
library fetches its tables one by one and a copy streams through Octa. Two
limits come from those clients:

- PostgreSQL: verify-ca needs the CA file. verify-full without one checks
  your system's authorities.
- MySQL: verify_identity needs the CA file, and DuckDB then checks who signed
  the certificate but not the server name.

Where DuckDB could not check the certificate at all, in the two cases
without a CA file, Octa refuses to read a library over the connection,
with a message, instead of reading it unchecked.

When a library or a copy fails, DuckDB's error repeats the whole connection
string. Octa shows the password in it as `password=***`, so the message can
be copied into a report as it is.

## DuckDB and SQLite files

A DuckDB or SQLite database file can be saved like a server: pick **DuckDB**
or **SQLite** as the engine, give it a name and the **File** (type the path,
`~/` works, or use **Browse...**). Host, port, user, sign-in, the jump host
and SSL mode do not apply and are hidden. **Test connection** opens the file
and checks it is a database of that kind.

Octa **opens the file for each action and closes it straight after**:
listing the tables, opening one, a query, a save. In between, other programs
can use the file. That matters for DuckDB, which lets no other program write
a file while one holds it, even read-only, and none read it while one writes.
Two things follow from it:

- A transaction keeps the file open from `BEGIN` until `COMMIT` or
  `ROLLBACK`, so a save, Save to database and your own `BEGIN ... COMMIT` in
  the SQL editor are all or nothing. Another program cannot write the file
  while that runs.
- In the SQL editor, **Run on** the connection starts every run on a fresh
  connection, so a `TEMP` table or a `SET` does not survive into the next
  run. Make the file a [library](libraries.md) instead (read-only, under the
  name you give it) when you need a session.

**Allow writes** off opens the file read-only, so the file itself refuses a
write, not only Octa. A file that is not there is refused, never created;
**Save to database** is how a new file is made.

**SQLite tabs do sorting, filtering and analysis on the rows they loaded**,
like a file tab (up to the row limit in Settings, 2 million by default, with
**Load all rows** for the rest). SQLite has no square root, standard
deviation, percentile, `md5` or regex, and its `LIKE` and `lower()` know
ASCII only, so Octa does not send it that SQL. DuckDB tabs do sorting,
filtering and analysis on the file, like a server, except that a SHA-512
hash column fails there (DuckDB has MD5 and SHA-256 but no SHA-512).
**Explain** works on DuckDB; on SQLite the button is disabled.

A read-only connection runs statements that start with SELECT, WITH, SHOW,
DESCRIBE, EXPLAIN or VALUES; a SQLite `PRAGMA` or a DuckDB `SUMMARIZE` needs
Allow writes, or the table-valued form (`SELECT * FROM pragma_table_info('t')`).

## Connection examples

One example per engine, plus a managed-service variant. The values are
made up; substitute your own.

### DuckDB file

Engine **DuckDB**, File `~/data/warehouse.duckdb`, Allow writes off.
Every schema in the file is listed; `main` holds what was created without
one.

### SQLite file

Engine **SQLite**, File `/srv/app/app.sqlite`. The sidebar lists one schema,
`main`, with its tables and views. A table with a primary key or a plain
unique index opens editable when Allow writes is on; one without either is
edited by matching the whole row.

### PostgreSQL

| Field          | Value            |
|----------------|------------------|
| Engine         | PostgreSQL       |
| Host           | `db.example.com` |
| Port           | `5432`           |
| Database       | `analytics`      |
| Username       | `reporting`      |
| Authentication | Password         |

### Amazon RDS / Aurora (PostgreSQL, AWS IAM)

| Field          | Value                                           |
|----------------|-------------------------------------------------|
| Engine         | PostgreSQL                                      |
| Host           | `mydb.abc123xyz.eu-central-1.rds.amazonaws.com` |
| Port           | `5432`                                          |
| Database       | `analytics`                                     |
| Username       | `iam_user`                                      |
| Authentication | AWS IAM (RDS)                                   |

The engine is plain **PostgreSQL** - Aurora and RDS speak the PostgreSQL
wire protocol (use **MySQL / MariaDB** for the MySQL-flavoured ones).
**AWS IAM (RDS)** mints a short-lived token instead of a password, so no
secret is stored. Sign in with `aws sso login` first, or fill the
**IAM Identity Center** fields to sign in from your browser inside Octa.
The database user must be enabled for IAM auth (`GRANT rds_iam TO
iam_user` on PostgreSQL; the `AWSAuthenticationPlugin` on MySQL), and an
optional **region** overrides your aws CLI default. The same shape works
for **Azure Database** (Microsoft Entra) and **Google Cloud SQL** (Cloud
SQL IAM) by picking that authentication method.

### MySQL / MariaDB

| Field          | Value               |
|----------------|---------------------|
| Engine         | MySQL / MariaDB     |
| Host           | `mysql.example.com` |
| Port           | `3306`              |
| Database       | `shop`              |
| Username       | `app`               |
| Authentication | Password            |

### Microsoft SQL Server

| Field          | Value                         |
|----------------|-------------------------------|
| Engine         | SQL Server                    |
| Host           | `mssql.example.com`           |
| Port           | `1433`                        |
| Database       | `Sales`                       |
| Username       | `svc_octa`                    |
| Authentication | Password (or Microsoft Entra) |

### Amazon Redshift

| Field          | Value                                                      |
|----------------|------------------------------------------------------------|
| Engine         | Amazon Redshift                                            |
| Host           | `my-cluster.abc123xyz.eu-central-1.redshift.amazonaws.com` |
| Port           | `5439`                                                     |
| Database       | `prod`                                                     |
| Username       | `analyst`                                                  |
| Authentication | AWS IAM (region `eu-central-1`)                            |

Sign in first with `aws sso login`.

### CockroachDB

| Field          | Value                                                      |
|----------------|------------------------------------------------------------|
| Engine         | CockroachDB                                                |
| Host           | `my-cluster-1234.abc.aws-eu-central-1.cockroachlabs.cloud` |
| Port           | `26257`                                                    |
| Database       | `defaultdb`                                                |
| Username       | `octa`                                                     |
| Authentication | Password                                                   |
| SSL mode       | verify-full, CA file `~/.postgresql/root.crt`              |

CockroachDB Cloud's **Connect** dialog offers the cluster's CA certificate
for download; point the CA file at it. A self-run cluster started with
`--insecure` takes SSL mode disable.

CockroachDB speaks the PostgreSQL protocol and works like PostgreSQL in
Octa, with three differences:

- **Explain** is greyed, since CockroachDB has no `EXPLAIN (FORMAT JSON)`.
- A **random sample** reads every row (exact only): CockroachDB has no
  `TABLESAMPLE`.
- A [library](libraries.md) fetches its tables one by one, and a copy to
  or from another server streams through Octa (see
  [Attach and server-to-server copy](#attach-and-server-to-server-copy)).

A save runs in one transaction, as on PostgreSQL. When CockroachDB aborts it
because another transaction touched the same rows (error 40001, "restart
transaction"), the server's message is shown and nothing is written; save
again.

### YugabyteDB

| Field          | Value            |
|----------------|------------------|
| Engine         | YugabyteDB       |
| Host           | `yb.example.com` |
| Port           | `5433` (YSQL)    |
| Database       | `yugabyte`       |
| Username       | `yugabyte`       |
| Authentication | Password         |

YugabyteDB's SQL side (YSQL) is PostgreSQL, and Octa treats it as such:
Explain, libraries through DuckDB, the fast copy and the read-only session
all work as they do on PostgreSQL. Its Cassandra-compatible side (YCQL, port
9042) is reached with the [Apache Cassandra](#apache-cassandra) engine.

### ClickHouse

| Field          | Value                    |
|----------------|--------------------------|
| Engine         | ClickHouse               |
| Host           | `clickhouse.example.com` |
| Port           | `8443` (HTTPS interface) |
| Database       | `metrics`                |
| Username       | `default`                |
| Authentication | Password                 |

**The address.** Octa talks to ClickHouse's HTTP interface. A bare host name
is reached over HTTPS, on any port, since every request carries the
password. A server without TLS (port `8123`, a local one in Docker, say)
needs `http://` in front of the host (`http://clickhouse.example.com`); Port
is added unless the address names its own. If you write a bare host for
such a server, the error says what to write instead. Through a
[jump host](#reaching-a-database-through-a-jump-host) write the bare host:
inside the SSH tunnel it stays plain HTTP, which SSH already encrypts, unless
Port is 443 or 8443.

**No password over plain HTTP.** As for
[Elasticsearch and OpenSearch](#elasticsearch-and-opensearch): Octa refuses
to send the password over an `http://` address to another computer and says
to use `https://`. A server on this computer and one reached through a jump
host are fine, and so is a user without a password. For a network you
trust, tick **Send the password over plain HTTP** in the connection; from the
command line that is `password_over_http=true`.

### Exasol

| Field             | Value                |
|-------------------|----------------------|
| Engine            | Exasol               |
| Host              | `exasol.example.com` |
| Port              | `8563`               |
| Database (schema) | `SALES`              |
| Username          | `sys`                |
| Authentication    | Password             |

### Oracle

| Field                   | Value                |
|-------------------------|----------------------|
| Engine                  | Oracle               |
| Host                    | `oracle.example.com` |
| Port                    | `1521`               |
| Database (service name) | `FREEPDB1`           |
| Username                | `octa`               |
| Authentication          | Password             |

Octa speaks Oracle's TNS protocol directly, in pure Rust, so **no Oracle
Instant Client is needed** - nothing to install beside Octa itself.
Oracle 12.1 and later.

The **Database** field is the **service name** (`FREEPDB1`, `ORCLPDB1`),
not a database in the PostgreSQL sense. A listener that only answers to an
old-style SID cannot be reached.

#### Authentication and transport

Password only, and the connection is **plain TNS, not TLS**: Oracle
wallets, TCPS and Kerberos are not supported yet. In practice that means
**Autonomous Database on OCI is out of reach** (it always requires TLS,
usually with the wallet it hands you), and so is any on-prem listener
configured for TCPS only. A directly reachable on-prem or containerised
Oracle works, and one behind a bastion works through [a jump
host](#reaching-a-database-through-a-jump-host), which also encrypts the
hop.

#### Names are upper case

Oracle folds an unquoted name to **upper case** in its catalogue, so a
schema created as `sales` is listed as `SALES`, and that is the spelling
to type in the sidebar and in SQL. The reverse applies to what Octa
writes: a table it creates keeps the exact case of the source columns
(`id`, not `ID`), because the DDL quotes every identifier, so those
columns have to be addressed quoted afterwards - `SELECT "id" FROM ...`.
Appending works the other way round too: rows headed `id` and `note`
land in a table created as `ORDERS (ID, NOTE)`, even with the table name
typed as `orders`.

The schema list shows only schemas that are **not** Oracle-maintained, so
the three dozen that ship with the database stay out of the way even for
a DBA account. Each schema lists its tables **and its views**.

#### How Oracle types are read

| Oracle type                                       | Read as                 | Note                                                               |
|---------------------------------------------------|-------------------------|--------------------------------------------------------------------|
| `NUMBER(p, 0)`                                    | Whole number            | Beyond about 19 digits it degrades to a decimal                    |
| `NUMBER(p, s)`, `FLOAT`                           | Decimal                 |                                                                    |
| `NUMBER` with no precision                        | Whole number or decimal | A literal or computed column: the first 200 rows decide            |
| `DATE`                                            | Timestamp               | An Oracle `DATE` always carries a time of day                      |
| `TIMESTAMP`, `TIMESTAMP WITH TIME ZONE`           | Timestamp               | The zone offset is kept in the text                                |
| `VARCHAR2`, `CHAR`, `CLOB`                        | Text                    | See the LOB note below                                             |
| `RAW`, `BLOB`                                     | Binary                  | See the LOB note below                                             |
| `JSON` (21c+)                                     | Nested value            |                                                                    |
| `BINARY_FLOAT`, `BINARY_DOUBLE`                   | Not readable            | See the limitations below                                          |
| `VECTOR` (23ai), `REF CURSOR`, object collections | Diagnostic text         | There is no flat rendering for these; the cell shows what it holds |

**LOBs.** A `CLOB` or `BLOB` under 1 MB is fetched and shown in full, at
the cost of one round trip per cell. A larger one is not fetched: the cell
reads `[CLOB of 5242880 characters, too large to read]` so it is clear
that something is there and why you are not seeing it.

#### Writing to Oracle

Write-back and **Copy table** create Oracle types from the source
columns: text becomes `VARCHAR2(4000)`, whole numbers `NUMBER(19,0)`,
decimals `NUMBER`, booleans `NUMBER(1)` (Oracle had no `BOOLEAN` before
23c), dates and timestamps `DATE` and `TIMESTAMP`. Decimals deliberately
do **not** become `BINARY_DOUBLE`, the closer match, because Octa could
not then read back the column it had just written. Two further
consequences worth knowing:

- **Text is capped at 4000 bytes.** A longer value is refused by the
  server (`ORA-12899`) rather than silently truncated. A column that wide
  needs a `CLOB` created by hand, and Oracle will not take a string
  literal longer than 4000 bytes into one either.
- **Binary columns are written as hex text**, into a `VARCHAR2`, because
  that is the form the generated `INSERT` carries. Reading such a column
  back gives you the hex, not the original bytes.

A statement you run yourself in the SQL panel is **committed when it
succeeds**, as on every other engine Octa supports. Oracle's own clients
leave a transaction open until you say `COMMIT`, so if you are used to
typing `ROLLBACK` after a mistaken `UPDATE`, note that there is nothing
left to roll back.

#### Oracle limitations

The Oracle driver is young, and four of its gaps are visible from Octa.
All four are the driver's, not the server's:

- **Very wide rows can be refused.** One answer of the server has to fit
  into 64 KB (less if the server is set up so). Octa asks for as few rows at
  a time as that takes, so a table with long text columns reads more slowly.
  A single row over the limit, or wide rows together with a `CLOB` or
  `BLOB` column, end in an error. Leave some of the columns out then. A
  result is never cut short without an error.
- **One large append can be refused.** Appending a big open table with
  **Save to database** is one transaction, and Oracle hangs up after about
  300 statements, which is reached at some 2 MB of text. Nothing is written
  then. Save the table as a file and use **Load into database**, or copy it
  from another connection: both write in smaller steps, and so do
  **Create new** and **Replace**.
- **A rejected statement ends the connection.** Oracle itself keeps the
  session alive after an error, but the driver loses it, and reports its
  own generic text instead of the `ORA-` code and message. Octa
  reconnects on the next action, so a typo in the SQL panel costs a round
  trip; what it cannot do is tell you what the server objected to. Check
  the statement in SQL*Plus or SQL Developer when the reason matters.
- **`BINARY_FLOAT` and `BINARY_DOUBLE` are not decoded.** Those cells say
  so rather than show wrong numbers. `SELECT CAST(the_column AS NUMBER)`
  reads them correctly, because Oracle's own `NUMBER` path works.

A running statement also **cannot be cancelled** on Oracle: see
[Cancelling a running query](working-with-databases.md#cancelling-a-running-query).

Everything else is exercised against a real Oracle 23ai server on every
run of the test suite that has one: browsing, reading, primary-key
discovery, appending to upper-case tables and the full write-back round
trip.

### SAP HANA

| Field          | Value                                                        |
|----------------|--------------------------------------------------------------|
| Engine         | SAP HANA                                                     |
| Host           | `abcd1234-5678-90ef.hana.prod-eu10.hanacloud.ondemand.com`   |
| Port           | `443`                                                        |
| Database       | (empty on HANA Cloud; the tenant, such as `HXE`, on premise) |
| Username       | `DBADMIN`                                                    |
| Authentication | Password                                                     |
| SSL mode       | verify-full                                                  |

Octa speaks HANA's own protocol in pure Rust, so **no SAP HANA client is
needed**. HANA Cloud always encrypts, and its certificate is signed by an
authority your system already trusts, so verify-full needs no CA file.

**On premise**, HANA listens on `3<instance>13` for the system database and
on `3<instance>15` or `3<instance>41` for a tenant (HANA Express, instance
90: `39013` and `39041`). On a tenant's own port leave Database empty. On the
system database's port, put the tenant's name in Database and the system
database hands the connection on.

**Names are upper case**, as on Oracle: HANA folds an unquoted name to upper
case, so a table created as `sales` is listed as `SALES`. A table Octa
creates keeps the exact case of its columns, because Octa quotes every name.

**Saving edits** runs in one transaction, with the rows locked while Octa
checks them against the server. DDL commits on HANA, so a save that adds a
column checks again after the `ALTER TABLE`, as on Oracle and MySQL. Text
and binary columns Octa creates are `NVARCHAR(5000)` and `VARBINARY(5000)`,
since HANA cannot compare a LOB and a save finds rows by comparing values.

**What is missing**: Explain is greyed (HANA's plan is no JSON Octa reads),
and **Cancel** needs the `SESSION ADMIN` privilege, since it runs
`ALTER SYSTEM CANCEL SESSION`; without it the query runs to its end. HANA
holds no session read-only, so a connection without **Allow writes** relies
on Octa's check of the statement (see [Writes](#writes)).

Tested against HANA Express 2.0 in Docker, not yet against HANA Cloud.

### Snowflake

| Field          | Value                                              |
|----------------|----------------------------------------------------|
| Engine         | Snowflake                                          |
| Host           | `xy12345.eu-central-1.snowflakecomputing.com`      |
| Port           | `443`                                              |
| Database       | (optional; browse databases in the sidebar)        |
| Username       | `SVC_OCTA`                                         |
| Authentication | Key-pair (JWT), private key `~/.snowflake/octa.p8` |

The **account** is taken from the host label before the first dot
(`xy12345` here). Key-pair, password, browser SSO and OAuth client
credentials are all offered.

### Databricks

| Field          | Value                                         |
|----------------|-----------------------------------------------|
| Engine         | Databricks                                    |
| Host           | `dbc-a1b2c3d4-e5f6.cloud.databricks.com`      |
| Port           | `443`                                         |
| Database       | `1234567890abcdef` (the SQL **warehouse id**) |
| Username       | (leave blank)                                 |
| Authentication | Personal access token                         |

The Database field holds the SQL warehouse id, not a database name; the
warehouse's httpPath is `/sql/1.0/warehouses/<warehouse id>`, and only
the id goes here. Catalogs, schemas and tables appear in the sidebar
tree once connected. Besides a personal access token, Databricks also
offers Microsoft Entra (Azure AD), OAuth client credentials (M2M) and
**OAuth (browser SSO)** for browser sign-in with the built-in client.

### Google BigQuery

| Field              | Value                                          |
|--------------------|------------------------------------------------|
| Engine             | Google BigQuery                                |
| Host               | (not used)                                     |
| Port               | `443`                                          |
| Database           | `my-gcp-project` (your own GCP **project id**) |
| Also show projects | (empty, or `bigquery-public-data`)             |
| Username           | (not used)                                     |
| Authentication     | Application Default Credentials                |

Sign in first with `gcloud auth application-default login`. The Database
field is your own project. BigQuery runs every query, a plain `SELECT` too,
as a job, and Octa runs every job in the Database project, which pays for
it, also a query on another project's data. The sidebar lists every project
your credentials belong to, with the Database project among them.

**Also show projects.** Google lists only the projects you are a member of,
so a **public dataset** such as `bigquery-public-data` is missing from the
tree. Name it under **Also show projects** (several separated by commas) and
the tree lists it beside yours, with every dataset. Anyone may read
`bigquery-public-data`, but nobody except Google may run a job there, so it
never goes in Database: a connection with only that in Database fails with
"User does not have bigquery.jobs.create permission in project
bigquery-public-data". A query on it runs and is billed in your project.

```sql
SELECT word, SUM(word_count) AS n
FROM `bigquery-public-data.samples.shakespeare`
GROUP BY word ORDER BY n DESC LIMIT 10
```

From the command line, `--add-connection` takes it as `also_show=`, several
separated by `;`. A connection saved before 0.23.2 with a **Billing project**
is moved over when Octa starts: the billing project becomes Database and the
project that was in Database goes under Also show projects, so it reaches the
same data. `billing_project=` on the command line is read the same way.

### MongoDB

| Field                       | Value                                  |
|-----------------------------|----------------------------------------|
| Engine                      | MongoDB                                |
| Host                        | `cluster0.ab1cd.mongodb.net`           |
| DNS seed list (mongodb+srv) | ticked                                 |
| Port                        | (not used with a seed list)            |
| Database                    | (optional; empty lists every database) |
| Auth database               | `admin`                                |
| Username                    | `octa`                                 |
| Authentication              | Password                               |

**The address.** MongoDB Atlas gives an address like
`mongodb+srv://cluster0.ab1cd.mongodb.net`: put the part after `//` in Host
and tick **DNS seed list**. Octa then looks the servers up in DNS, as every
MongoDB tool does, and encrypts (Atlas requires it). For a self-run server,
leave the box unticked and put the host and port; a replica set takes its
members in Host, separated by commas (`db1.example.com,db2.example.com:27018`).
With a single host, Octa talks to that server alone, so a replica set member
reached through a [jump host](#reaching-a-database-through-a-jump-host) or a
mapped port works. Leave the username empty for a server without sign-in.

**What you see.** A database is a schema in the sidebar and a collection a
table (`admin`, `local`, `config` and `system.*` collections are left out).
A collection opens in the **JSON view**, showing the documents as they are.
**View > Table view** shows one column per top-level field: a nested object or
array is JSON text in its cell, an ObjectId its 24 hex digits, a
`Decimal128` an exact decimal. A tab holds the first
[Live database page size](../reference/settings.md#performance) documents (100,000 by
default), sorted by `_id`; **Load all rows** is greyed, since a later page can
hold fields the tab has no column for. To read a whole collection, use a
[library](libraries.md), **Export tables...** or a copy: these first ask the
server for every top-level field the collection holds, so every row has the
same columns. A field that holds different types in different documents
becomes text.

**Queries in MongoDB's own language.** MongoDB has no SQL, so with **Run
on** set to a MongoDB connection the SQL editor takes a query written as in
`mongosh`:

```javascript
db.orders.find({ status: "A", total: { $gt: 100 } }, { _id: 0, customer: 1, total: 1 })
  .sort({ total: -1 })
  .limit(20)
```

```javascript
db.orders.aggregate([
  { $match: { placed: { $gte: ISODate("2026-01-01") } } },
  { $group: { _id: "$customer", spent: { $sum: "$total" } } },
  { $sort: { spent: -1 } },
])
```

| Method                         | Answers                                          |
|--------------------------------|--------------------------------------------------|
| `find(filter, projection)`     | The documents, one column per top-level field    |
| `findOne(filter, projection)`  | The first of them                                |
| `aggregate([stages], options)` | What the pipeline returns                        |
| `countDocuments(filter)`       | One `count` cell                                 |
| `estimatedDocumentCount()`     | One `count` cell, from the collection's metadata |
| `distinct("field", filter)`    | One column of the field's values                 |

After a `find`, `.sort()`, `.skip()`, `.limit()` and `.projection()` work as
in the shell, and `.count()` counts instead; `.toArray()` and `.pretty()`
are accepted and change nothing.

- **Values** are the shell's: keys with or without quotes, either quote,
  trailing commas, `//` and `/* */` comments, `ObjectId("...")`,
  `ISODate("...")` and `new Date("...")` (a time without a zone is UTC),
  `NumberDecimal("...")`, `NumberLong(...)`, `NumberInt(...)`,
  `UUID("...")`, `MinKey()`, `MaxKey()` and `/regular expressions/i`.
- **Names.** `db.orders` reads the connection's database.
  `db.getSiblingDB("shop").orders` names another one, and is needed when
  the connection's Database field is empty. `db.getCollection("2026 orders")`
  and `db["2026 orders"]` name a collection a dot cannot carry, and
  `db.system.views` is the collection `system.views`, as in the shell.
- **Reads only.** A write method (`insertOne`, `updateMany`, `deleteMany`,
  `drop` and the rest) or a pipeline with `$out` or `$merge` is refused
  before anything is sent, whatever **Allow writes** says. Save to database
  is the way to write.
- **One query at a time**, as the text is not run as JavaScript: no
  variables, loops or `use shop`.
- The result stops at the rows-loaded setting, as every query does; a
  table tab opened from MongoDB starts its editor on the collection.
- **The editor works as it does for SQL**, in MongoDB's language. It
  colours the query as JavaScript and marks where Octa stops reading it
  (an unclosed bracket, a method it does not run). **Format** lays a
  query out one stage or field a line, keeping short brackets on one line
  and comments where they are. **Ask** writes a MongoDB query from a
  question in plain words, using the fields of the collection the tab
  holds, or of the collections it names; an answer Octa cannot run goes
  back to the assistant once with the reason. **Explain** shows the plan
  MongoDB's own `explain` gives (at `queryPlanner`, so nothing runs): which
  index or whole collection a query reads and what each pipeline stage
  does. Autocomplete offers the methods, pipeline stages and `$` operators,
  **Toggle comment** writes `//`, and editor files are saved as `.js`.
  Export, Write result to DB and Open as tab take the result like any
  other.

The same queries run from the command line (`octa --db shop --db-query
'db.orders.find({ status: "A" })'`) and through the MCP tool
[`query_db`](../mcp/tools/query_db.md). To join collections with files or
other databases, map them in a [library](libraries.md) and query on Local
DuckDB. Tabs are read-only, and their sorting, filtering and analyses work
on the loaded documents, like a file tab.

**Writing.** **File > Save to database...**, a copy and the MCP
`write_db_table` tool write a table into a collection: **Create** (the
collection must not exist yet), **Append**, **Replace** (the collection is
dropped first), or [**Update matching
rows**](working-with-databases.md#updating-matching-rows) (by `_id`). Each row becomes one document. A nested value Octa read from
MongoDB goes back as the object or array it was, and an `_id` column of 24
hex digits goes back as an ObjectId. MongoDB has no read-only session, so a
connection without **Allow writes** relies on Octa refusing the write; to be
certain, sign in as a user with the `read` role.

### Apache Cassandra

| Field          | Value                                 |
|----------------|---------------------------------------|
| Engine         | Apache Cassandra                      |
| Host           | `cass1.example.com,cass2.example.com` |
| Port           | `9042`                                |
| Database       | `shop` (the keyspace; optional)       |
| Username       | `cassandra`                           |
| Authentication | Password                              |

**The address.** Host takes one node or several, separated by commas; the
driver learns the rest of the cluster from them and reaches each node at the
address it announces. With a single host, Octa sends everything to that node,
which forwards it, so a cluster behind a
[jump host](#reaching-a-database-through-a-jump-host) or a mapped port works.
Leave the username empty for a cluster without sign-in. ScyllaDB speaks the
same protocol; it has not been tested.

**What you see.** A keyspace is a schema in the sidebar (the `system`
keyspaces are left out). A table opens in the Table view, read-only.
Collections (`list`, `set`, `map`), tuples and user-defined types read as
their CQL text, `decimal` and `varint` as exact numbers, `uuid` and `inet` as
text.

**CQL.** The SQL editor runs CQL on the server with Run on set to the
connection. CQL has no joins and filters or groups only on a table's key
columns, so a tab's sorting, filtering and analyses work on the loaded rows,
like a file tab. For joins, map the keyspace in a [library](libraries.md) and
query it on Local DuckDB.

**Writing.** Cassandra takes **Append** and [**Update matching
rows**](working-with-databases.md#updating-matching-rows) (by its primary key),
into a table that exists: CQL creates a table only with a primary key, which Octa cannot choose for you, so
Create and Replace are greyed in **Save to database...** and the copy dialog,
with that reason. Create the table in CQL first. Two Cassandra rules apply:
an insert whose key exists already **replaces that row**, and there are no
transactions, so a write that stops part way leaves the rows before it
written. Cassandra has no read-only session either: a connection without
**Allow writes** relies on Octa's check of the statement.

### Elasticsearch and OpenSearch

| Field          | Value                                                          |
|----------------|----------------------------------------------------------------|
| Engine         | Elasticsearch, or OpenSearch                                   |
| Host           | `search.example.com`                                           |
| Port           | `9200` (`9243` or `443` for Elastic Cloud)                     |
| Database       | (not used)                                                     |
| Username       | `elastic` (empty for a server without security)                |
| Authentication | Password; also API key (Elasticsearch) or AWS IAM (OpenSearch) |

**The address.** Octa talks to the server's REST interface. A bare host name
is reached over HTTPS, on any port, since every request carries the password.
A server without TLS (a local one in Docker, say) needs the whole address
with `http://` in Host, port included (`http://localhost:9200`): a typed
address is used as it is, and Port and the
[jump host](#reaching-a-database-through-a-jump-host) are then not used. If
you write a bare host for such a server, the error says what to write
instead. Through a jump host a bare host stays plain HTTP inside the SSH
tunnel, which already encrypts the way. The server's certificate must be one
your system trusts.

**No password over plain HTTP.** Over an `http://` address anyone on the way
could read the password or API key, so Octa refuses to send one there ("Octa
did not send this to ...") and says to use `https://` instead. A server on
this computer (`localhost`, `127.0.0.1`) and one reached through a jump host
are fine. For a network you trust, tick **Send the password over plain HTTP**
in the connection; from the command line that is `password_over_http=true`.
A server without security, signed in with an empty username, sends nothing
secret and is never refused.

**Signing in.** With **Password**, Octa signs in with the username and
password (basic authentication); leave the username empty for a server
without security. Elasticsearch also takes an **API key** (Authentication:
Personal access token), either the encoded key Kibana shows or its id and
key joined by a colon. Amazon OpenSearch Service takes **AWS IAM**: every
request is signed, with the region from the AWS IAM region field or, when
that is empty, from the endpoint's name
(`search-logs.eu-central-1.es.amazonaws.com`). Credentials come from IAM
Identity Center, the `AWS_ACCESS_KEY_ID` environment variables, or the aws
CLI, as for Athena. OpenSearch Serverless is not supported.

**What you see.** Everything sits under one schema, `main`: the indices,
aliases and data streams, without the hidden ones (a name starting with a
dot). An index opens in the **JSON view**, one document per entry with its
`_id` first; **View > Table view** shows one column per top-level field, as for
MongoDB, and **Load all rows** is greyed for the same reason. A tab reads up
to 10,000 documents with a plain search and pages through the index with a
scroll past that. **Show metadata...** lists the fields of the index mapping
with their types.

**Queries: the Query DSL or SQL.** The SQL editor takes a search written as
in Kibana's Dev Tools, the method and path on the first line and the JSON
body under it:

```text
GET orders/_search
{
  "query": { "range": { "total": { "gte": 100 } } },
  "sort": [{ "total": "desc" }],
  "_source": ["customer", "total"],
  "size": 20
}
```

- `_search` answers its hits, one row per document with its `_id` first. A
  search with `"size": 0` and aggregations answers their buckets instead,
  one row each, the key under the aggregation's name and `doc_count` and
  each sub-aggregation's value beside it; metric aggregations alone give
  one row of their values.
- `_count` answers one `count` cell.
- The path takes an index, an alias, a pattern (`logs-*`) or a list
  (`orders,returns`), or none (`GET _search`), and a query string
  (`GET orders/_count?q=status:A`). With no `size`, a search answers 10
  hits, as in Dev Tools; the rows-loaded setting caps the rest.
- **Reads only.** Any other request (`PUT`, `DELETE`, `_bulk`,
  `_delete_by_query`, `_doc`, `_mapping`) is refused before anything is
  sent, whatever **Allow writes** says. Save to database is the way to
  write.
- **Format** indents the JSON body and changes nothing else; one request
  at a time, without Dev Tools' comments.

Anything else is Elasticsearch SQL (OpenSearch SQL on OpenSearch), run on
the server, reads only: a statement that would change data is refused.
The same requests run from `octa --db-query` and the MCP tool
[`query_db`](../mcp/tools/query_db.md). For joins, map the indices in a
[library](libraries.md).

**Writing.** **Save to database...**, a copy and the MCP `write_db_table`
tool write an index: **Create** (it must not exist yet), **Append**,
**Replace** (the index is deleted and written again), or [**Update matching
rows**](working-with-databases.md#updating-matching-rows) (by `_id`). Rows go in bulk
requests of 1,000, and an `_id` column becomes each document's id. The server
maps one type per field, so a field holding a number in one row and text in
another is refused by it. There is no read-only session: a connection
without **Allow writes** relies on Octa refusing the write.

### Amazon DynamoDB

| Field          | Value                                   |
|----------------|-----------------------------------------|
| Engine         | Amazon DynamoDB                         |
| Host           | (empty; `localhost` for DynamoDB Local) |
| Port           | (not used; `8000` for DynamoDB Local)   |
| Database       | `eu-central-1` (the AWS region)         |
| Authentication | AWS IAM, or Password (an access key)    |

**The address.** Leave Host empty: Octa reaches the DynamoDB service of the
region in Database (the AWS IAM region field works too). For DynamoDB Local,
put its host and port; a region is then not needed.

**Signing in.** **AWS IAM** signs every request with the credentials of
IAM Identity Center, the `AWS_ACCESS_KEY_ID` environment variables or the
aws CLI, as for Athena. **Password** takes an access key instead: the access
key id as the username and the secret access key as the password. DynamoDB
Local accepts any key.

**What you see.** The tables sit under one schema, `main`. A table opens in
the **JSON view** with its key attributes first; **View > Table view** shows one
column per top-level attribute. Numbers keep every digit (a number a float
would round reads as text), sets read as arrays, binary values as base64
text. A tab reads with Scan, and **Load all rows** is greyed. DynamoDB bills
a Scan by what it reads, and counting a table's items scans the whole table.
**Show metadata...** lists the attributes with their types and the key.

**SQL.** The SQL editor runs PartiQL, DynamoDB's SQL, on the server: reads,
and with **Allow writes** on, `INSERT`, `UPDATE` and `DELETE`. PartiQL reads
one table at a time; for joins, map the tables in a
[library](libraries.md).

**Writing.** **Save to database...**, a copy and the MCP `write_db_table`
tool write a table. **Create** makes an on-demand table keyed on the column
`id`, or the first column when there is none (a number column makes a number
key, binary a binary key, anything else a text key), and waits until it is
ready. **Append** writes into a table that exists, keyed as it is. **Replace**
deletes the table and creates it again, with its old key when the data has
those columns. An item whose key exists already **is replaced**, a key that
comes twice in the data keeps its last row, and an empty cell leaves the
attribute out. [**Update matching
rows**](working-with-databases.md#updating-matching-rows) sets only the
attributes your data has, and an empty cell removes its attribute. A row
without its key is refused before anything is sent.
Items go 25 to a request, without a transaction, so a write that stops part
way leaves the items before it written.

### Azure Cosmos DB

| Field          | Value                                          |
|----------------|------------------------------------------------|
| Engine         | Azure Cosmos DB                                |
| Host           | `myaccount.documents.azure.com`                |
| Port           | `443`                                          |
| Database       | `shop` (optional; empty lists every database)  |
| Authentication | Password (the account key), or Microsoft Entra |

This is Cosmos DB for NoSQL, the account kind the Azure portal calls the core
API. An account made for MongoDB or Apache Cassandra is reached with the
[MongoDB](#mongodb) or [Apache Cassandra](#apache-cassandra) engine instead,
see [Which engine for my service](compatible-databases.md).

**Signing in.** **Password** takes the account key, as the Azure portal shows
it under **Keys**; the username is not used. **Microsoft Entra** signs you in
with the `az` CLI or the browser, as for SQL Server; your user then needs a
Cosmos DB data role on the account (Cosmos DB Built-in Data Reader to read,
Data Contributor to write), which the Azure portal's role list does not
show: it is given with `az cosmosdb sql role assignment create`. Entra
sign-in has not been tried against a real account yet.

**What you see.** A database is a schema and a container a table. A
container opens in the **JSON view**; **View > Table view** shows one column per
top-level property. The fields Cosmos DB adds to every document (`_rid`,
`_self`, `_etag`, `_attachments`) are left out; `_ts`, the time of the last
change, stays. **Load all rows** is greyed. Cosmos DB bills every read in
request units. **Show metadata...** lists the partition key, the default
time to live, the indexing mode and the unique keys.

**SQL.** The SQL editor runs Cosmos DB's own query language on the server,
reads only, on the container named after `FROM` (`SELECT * FROM orders o`).
Cosmos DB's habit of writing `FROM c` works when the database has one
container. A query reads one container; for joins, map the database in a
[library](libraries.md).

**Writing.** **Save to database...**, a copy and the MCP `write_db_table`
tool write a container. **Create** makes it with the partition key `/id`
(and the database, when it does not exist yet). **Replace** deletes the
container and makes it again, keeping its old partition key when the data has
that field. **Append** writes into a container as it is. [**Update matching
rows**](working-with-databases.md#updating-matching-rows) reads each document
that is there and writes it back with your fields, so the others stay. Each row
is one request that creates the document or replaces the one with the same `id` and
partition key. The `id` is stored as text, and a row without one gets a
random id. There are no transactions across documents, so a write that stops
part way leaves the documents before it written.

### Google Firestore

| Field          | Value                                                   |
|----------------|---------------------------------------------------------|
| Engine         | Google Firestore                                        |
| Host           | (empty; `localhost` for the emulator)                   |
| Port           | (not used; `8080` for the emulator)                     |
| Database       | `my-project` (the Google Cloud project id)              |
| Authentication | Application Default Credentials, or Service-account key |

**The address.** Leave Host empty to reach Firestore in Google Cloud; for the
Firestore emulator, put its host and port. Sign-in works as for BigQuery;
the emulator needs none. Firestore in Datastore mode is not supported.

**What you see.** The project's databases are the schemas (`(default)` is the
usual one) and their top-level collections the tables; subcollections are not
listed. A collection opens in the **JSON view**, documents in the order of
their ids, with the id as `_id` first. **View > Table view** shows one column per
top-level field: timestamps as text, references as their path, geo points as
an object with latitude and longitude, bytes as base64 text. **Load all
rows** is greyed. Firestore bills by documents read. **Show metadata...**
lists the fields of the first 100 documents with their types.

**No SQL.** Firestore has no SQL, so the SQL editor's **Run on** list greys
it. Map the collection in a [library](libraries.md) and query it on Local
DuckDB.

**Writing.** **Save to database...**, a copy and the MCP `write_db_table`
tool write a collection. An `_id` column becomes each document's id, and a
row without one gets a random id. **Create** is refused when the collection
holds a document already. **Append** writes each document whole, replacing
one with the same id, and [**Update matching
rows**](working-with-databases.md#updating-matching-rows) sets only the fields
your data has. **Replace** deletes the collection's documents first (their
subcollections stay). Writes go 500 documents at a time, each batch
on its own, so a write that stops part way leaves the batches before it
written. A date and time without a zone is stored as UTC.

## Writes

Every connection is **read-only by default**. Server-side mutations
(INSERT / UPDATE / DELETE / DDL), the write-back target, the CLI
`--db-write-table`, and the MCP `write_db_table` tool are all refused
until you switch on **Allow writes** for that specific connection in
Settings. A "writes ON" badge in the sidebar marks opted-in
connections.

A read-only connection only runs statements that start with `SELECT`,
`WITH`, `SHOW`, `DESCRIBE` or `EXPLAIN` (or `VALUES`, `TABLE`, `USE`, `LIST`,
`HELP`, `EXISTS`). Anything else could write, a procedure call or a code
block among them, so it is refused.

Where the server can, it also holds the connection read-only itself. A write
hidden inside a read, such as `WITH x AS (DELETE FROM t RETURNING *) SELECT *
FROM x` or `SELECT * INTO copy FROM t`, is then refused by the server:

| Engine          | How the server keeps it read-only                         |
|-----------------|-----------------------------------------------------------|
| PostgreSQL      | a read-only session, set again before every statement     |
| CockroachDB     | the same as PostgreSQL                                    |
| YugabyteDB      | the same as PostgreSQL                                    |
| MySQL / MariaDB | a read-only session                                       |
| ClickHouse      | the `readonly` setting on every request                   |
| SQL Server      | each batch runs in a transaction that is then rolled back |

SQL Server needs no semicolon between statements, so a batch can hold a
write after its `SELECT`, and the rollback undoes it. So that nothing can end
that transaction early, a read-only SQL Server batch must start with
`SELECT`, `WITH`, `DECLARE`, `IF`, `BEGIN`, `WHILE` or `PRINT`, and may not
run `COMMIT`, `ROLLBACK`, `EXEC` or `EXECUTE`. Those words are fine in text, a
comment or a `[bracketed]` name, such as `WHERE step = 'EXECUTE'`; only in a
batch with an unclosed quote or comment are they refused anywhere.

On MySQL / MariaDB and BigQuery, a read-only connection also refuses any
query with a semicolon before its end, even one inside text or a comment.
Those servers run every statement they are sent, so `SELECT 1; DELETE FROM t`
would otherwise delete. Send one statement at a time, or switch on **Allow
writes**.

The other engines rely on these checks and on what the database user may do.
Three more rules cover what they could hide in a read: on Amazon Redshift
`INTO` is refused, since `SELECT ... INTO` creates a table, but not in text, a
comment or a quoted name (only a query holding a backslash or a dollar sign,
which Redshift may read as quoting, has it refused anywhere); on Databricks
a `WITH` query has to lead into a query (`SELECT`, `VALUES`, `TABLE` or one in
brackets), not into `INSERT`, `MERGE` or another write; and `EXPLAIN ANALYZE`,
which runs what it explains, is refused. A Databricks `WITH` may mention
`INSERT`, `UPDATE`, `DELETE` or `MERGE` in text, a comment or a column name,
such as `WHERE operation = 'MERGE'` on a table's history. Only when the query
holds a backslash or a comment inside a comment, where Databricks could read
the text differently, are those words refused anywhere in it. To be certain,
connect as a database user that can only read.

The switch is **per connection, and that is the only switch there is**. Mark
production read-only and leave staging writable; there is no global database
write toggle to turn off for convenience, and every surface routes through the
same check.

!!! note "The column switch covers database files, not connections"
    **Refuse column changes in database files** (Settings -> Databases) is for
    SQLite, DuckDB and GeoPackage opened as *files*, in the app and for the
    MCP server, not for database connections. A
    connection with **Allow writes** on stays writable whether that setting is
    on or off, and a connection without it stays read-only either way.

## Decimals

`DECIMAL` and `NUMERIC` columns open as exact decimals on every engine, every
digit kept, and a save writes every digit back. SQL Server `MONEY` and small
Exasol decimals are the exceptions, see
[Exact numbers](exact-numbers.md#databases).

## Times and durations

Server `TIME` and interval columns open as Time and Duration cells, and a
table Octa creates gets the matching column type, per engine. MySQL's
`TIME` is a duration. A MySQL `TIME` value outside -838:59:59 to
838:59:59 is refused before anything is sent, since MySQL would cut it
short without a word. The per-engine tables are in
[Times and durations](times-and-durations.md#databases).

## When something fails

The first sentence of every database error says who stopped it, so you know
whether to fix the statement, the connection or a setting.

| The message starts with                                                       | Meaning                                                                                                                                                          |
|-------------------------------------------------------------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| **Octa did not send this to** *connection*                                    | Octa refused it before it reached the server, for the reason the message gives, such as a read-only connection. The statement it read is named, so a typo shows. |
| *Engine* **returned an error.** (such as **Databricks returned an error.**)   | The database itself refused it. What follows is the server's own text, such as a wrong table or column name, missing permission or a syntax error.               |
| **Octa could not connect to** or **could not finish talking to** *connection* | Neither of the two. The network, a timeout, a cancel, a missing password or an answer Octa could not read.                                                       |

This holds in the SQL editor, the sidebar, when saving to a database, and on
the command line and the MCP server alike.

## Once you are connected

Browsing, opening and editing tables, writing back, copying between servers
and exporting to files are on [Working with Databases](working-with-databases.md).
A list of every table and column in them is
[Database overview](database-overview.md).
The same actions from a script are on
[Databases from the CLI](../cli/databases.md). Agents find the saved
connections with [`list_db_connections`](../mcp/tools/list_db_connections.md)
and their tables with [`list_db_tables`](../mcp/tools/list_db_tables.md); the
other database tools are listed under
[MCP and the assistant](working-with-databases.md#mcp-and-the-assistant).
