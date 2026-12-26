# move_object

Move a cloud object, or every object under a prefix, to another location.
**Write tool**: removed by `--mcp-read-only`, and hidden from a chat profile
without **Allow writes**.

## Input schema

| Name   | Type   | Required | Description                                                           |
|--------|--------|----------|-----------------------------------------------------------------------|
| `from` | string | yes      | Source cloud URL. Ending in `/` moves the whole folder recursively.   |
| `to`   | string | yes      | Destination cloud URL. For a folder source this is the target folder. |

## Behaviour

Object stores have no rename, so this is genuinely **copy then delete**, with
the same server-side / streamed split as [`copy_object`](copy_object.md).

Each object is deleted at the source as soon as it has arrived, never before. An
interrupted move therefore leaves every object whole in one of the two places,
and re-running it moves the rest. An object that lands under `from` while the
move runs stays there.

## Limits and refusals

No object limit, and no moving a folder into itself, as for
[`copy_object`](copy_object.md). A move inside one store that would put an
object where another one of the same folder still is, is refused. Unlike a copy
it leaves nothing out: every object is copied, also over one of the same size at
the destination, so `skipped` is always 0.

## Response shape

```json
{ "from": "s3://a/old/", "to": "s3://a/archive/", "objects": 7, "bytes": 4096, "server_side": true, "skipped": 0 }
```

## See also

- [`copy_object`](copy_object.md) - when the source should survive
- [`delete_object`](delete_object.md)
- In the app: [Cloud Storage](../../usage/cloud-storage.md)
- Command line: [Cloud storage from the CLI](../../cli/cloud.md)
