# `list_objects`

List **one folder level of a cloud object store** by URL: Amazon S3 (and
S3-compatible providers), Azure Blob Storage, or Google Cloud Storage.
Read-only analytics (stays available under `--mcp-read-only`).

## When to use

- "What files are in `s3://reports/2026/`?"
- Browse a bucket before opening a file with [`read_table`](read_table.md).

## Input schema

| Parameter   | Type   | Required? | Default      | Description                                                                                                                                                                               |
|-------------|--------|-----------|--------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `url`       | string | yes       | (no default) | `s3://bucket/prefix`, `az://container/prefix`, `gs://bucket/prefix`, `sftp://user@host/folder/`, `davs://host/folder/` or `hf://datasets/owner/name/folder/` (empty prefix = bucket root) |
| `recursive` | bool   | no        | `false`      | List everything under the prefix instead of one folder level: flat, files only, at most 100,000 objects                                                                                   |
| `versions`  | bool   | no        | `false`      | `url` names one file: list the versions its bucket keeps of it instead (S3, Azure, Google Cloud with versioning on), newest first                                                         |

## Credentials

The MCP/CLI server authenticates with **ambient credentials**:

- **S3**: `AWS_*` environment variables or a cached SSO session.
- **Azure**: an Azure CLI login, plus `AZURE_STORAGE_ACCOUNT` (an `az://` URL
  cannot carry the storage account name).
- **GCS**: Google application-default credentials, or `GOOGLE_*` environment
  variables.
- **SFTP**: your SSH agent, as the URL's user, with strict `known_hosts`
  checking. A saved connection supplies a key file or password instead.
- **WebDAV**: only through a saved connection (the URL cannot carry the
  password).

The in-app assistant additionally uses your **saved cloud connections**
(Settings > Cloud storage), so it can reach buckets configured with static
keys or per-connection sign-in.

## Response shape

```json
{
  "url": "s3://reports/2026/",
  "count": 2,
  "objects": [
    { "name": "q1", "key": "2026/q1/", "url": "s3://reports/2026/q1/", "is_folder": true, "size": null, "modified": null },
    { "name": "summary.parquet", "key": "2026/summary.parquet", "url": "s3://reports/2026/summary.parquet", "is_folder": false, "size": 81234, "modified": "2026-06-20T11:02:00+00:00" }
  ]
}
```

Open a listed file by passing its `url` as the `path` of any read tool. An
SFTP `url` keeps the `user@` of the address you listed, so it signs in as the
same user.

With `versions: true` the answer lists the stored versions of one file:

```json
{
  "url": "s3://reports/2026/summary.parquet",
  "count": 2,
  "versions": [
    { "id": "3HL4kqtJlcpXroDTDmJ.rmSpXd3dIbrHY", "modified": "2026-11-30T10:00:00+00:00", "size": 81234, "current": true },
    { "id": "null", "modified": "2026-11-28T09:12:00+00:00", "size": 80911, "current": false }
  ]
}
```

Pass an `id` as [`copy_object`](copy_object.md)'s `version` to copy that
version, or to restore it by copying it onto the file itself. A store without
versions says so.

## Example call

```json
{
  "name": "list_objects",
  "arguments": {
    "url": "s3://reports/2026/"
  }
}
```

## See also

- [`read_table`](read_table.md): open a listed file (pass its `url` as `path`).
- [`grep_files`](grep_files.md): grep across local files in a directory.
- In the app: [Cloud Storage](../../usage/cloud-storage.md), [Cloud Inventory](../../usage/cloud-inventory.md), [Earlier Versions](../../usage/earlier-versions.md#files-in-cloud-storage)
- Command line: [Cloud storage from the CLI](../../cli/cloud.md)
