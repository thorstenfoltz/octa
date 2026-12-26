# copy_object

Copy a cloud object, or every object under a prefix, to another location.
**Write tool**: removed by `--mcp-read-only`, and hidden from a chat profile
without **Allow writes**.

## Input schema

| Name      | Type   | Required | Description                                                                                                                                                             |
|-----------|--------|----------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `from`    | string | yes      | Source cloud URL. Ending in `/` copies the whole folder recursively.                                                                                                    |
| `to`      | string | yes      | Destination cloud URL. For a folder source this is the target folder.                                                                                                   |
| `version` | string | no       | A stored version of the source file to copy instead of the current one: an `id` from [`list_objects`](list_objects.md) with `versions: true`. One file, never a folder. |

URL schemes: `s3://bucket/key`, `az://container/key`, `gs://bucket/key`,
`sftp://user@host/path`, `davs://host/path`, and `hf://datasets/owner/name/path`
as a source only (Hugging Face datasets are read-only).

## Behaviour

Source and destination may be different buckets, different accounts, or
different providers. Which path runs is decided from the URLs:

- **Same provider and bucket**: the backend copies server-side. No bytes travel
  through the server, so object size costs nothing. SFTP has no copy of its
  own, so a copy within one SFTP server is streamed and says
  `"server_side": false`.
- **Two buckets of one provider** (S3 on one service, Google Cloud, two
  containers of one Azure account signed in with the account key): the
  provider copies too, when the destination's sign-in may read the source,
  and says `"server_side": true`.
- **Anything else**: the object is streamed in 8 MiB blocks into a multipart
  upload on the destination. Memory stays flat regardless of object size.

The source is never modified. A folder's shape is recreated under the target
prefix (`data/nested/b.csv` → `backup/nested/b.csv`).

## Limits and refusals

- No object limit. A folder copy leaves out the objects the destination
  already holds unchanged (same size, written after the source last changed)
  and counts them in `skipped`, so a copy that stopped partway, called again,
  goes on where it stopped. One object named exactly is always copied.
- Copying a folder into itself or a descendant is refused.
- Copying an object onto itself is refused, unless `version` is given.

## Restoring an earlier version

With `version`, the tool reads that stored version of `from` once and writes it
as `to`. With `to` equal to `from` this restores it: the bucket keeps what the
file held until then as a version of its own, so the restore can be undone the
same way. A `to` ending in `/` gets the file's own name. The answer carries
`"version"` and `"objects": 1`. A store without versions (SFTP, WebDAV,
Hugging Face, or a bucket with versioning off) says so.

## Response shape

```json
{
  "from": "s3://a/data/",
  "to": "gs://b/backup/",
  "objects": 42,
  "bytes": 10485760,
  "server_side": false,
  "skipped": 3
}
```

`server_side` tells you which path ran.

## Credentials

The MCP server uses the ambient chain (AWS_* env, a cached SSO session, Azure
CLI login, Google application-default credentials); the in-app assistant uses
your saved cloud connections and additionally requires **Allow writing to cloud
storage** plus that connection's **Allow writes**.

## See also

- [`move_object`](move_object.md) - the same, then deletes the source
- [`delete_object`](delete_object.md)
- [`list_objects`](list_objects.md)
- In the app: [Cloud Storage](../../usage/cloud-storage.md), [Earlier Versions](../../usage/earlier-versions.md#files-in-cloud-storage)
- Command line: [Cloud storage from the CLI](../../cli/cloud.md)
