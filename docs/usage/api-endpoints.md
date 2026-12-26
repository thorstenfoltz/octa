# API Endpoints

Octa reads saved REST and JSON endpoints as tables. It applies the endpoint's
authentication and walks its pagination, so opening one gives you every page's
rows rather than the first page.

## Setting one up

Go to **Settings → API endpoints** and fill in the form:

| Field                      | What it is                                                                                     |
|----------------------------|------------------------------------------------------------------------------------------------|
| **Name**                   | What you call it. This is the name `octa --api NAME` and the assistant use.                    |
| **Base URL**               | Scheme, host and any common prefix, e.g. `https://api.example.com/v1`.                         |
| **Default path**           | The path this endpoint reads, e.g. `/orders`.                                                  |
| **Authentication**         | None, bearer token, a key in a header, a key in a query parameter, or a username and password. |
| **Credential**             | The token, key or password. In your OS keyring, or `settings.toml` as plain text without one.  |
| **Records path**           | Which array in the response holds the rows. Leave empty to let Octa find it.                   |
| **Pagination**             | How to get past page one. See below.                                                           |
| **Page size**, **Timeout** | Optional tuning.                                                                               |

**Ask before the Assistant uses this endpoint** is on by default: the
[assistant](chatbot.md#connections-ask-first) asks you before it calls the
endpoint, once per chat. Off, it calls the endpoint without asking.

Press **Test**. It fetches the first page and reports how many rows came back
and what columns they make, without saving anything. It also lists every array
of objects it found in the response, so you can pick the records path instead
of typing it.

**Leaving the records path empty.** Octa takes the list of objects nearest the
top of the response, the first when there are several. With pagination on, it
looks deeper into the response too, and an empty list is a page without rows,
which ends the read. A response without such a list is one row.

**Change the order** of saved endpoints with the `::` handle in front of
each one: drag it up or down, or click the arrows to move it one place.
Every list that offers endpoints shows them in this order once you press
**Apply** or **Save**.

Each endpoint needs its own name: Save is greyed while another endpoint has
the same name, ignoring capitals. The command line and the assistant find an
endpoint by its name or id, so a name that two endpoints share (only possible
in a settings file from before this rule) is refused with both listed, rather
than resolved by their order.

## Pagination

| Mode                       | What it does                                                                                                  |
|----------------------------|---------------------------------------------------------------------------------------------------------------|
| **One request only**       | Reads a single response.                                                                                      |
| **Page number**            | `?page=1`, `?page=2`, … stopping on the first empty page.                                                     |
| **Offset and limit**       | `?offset=0&limit=100`, `?offset=100&limit=100`, … stopping on an empty page or one shorter than those before. |
| **Cursor in the response** | Reads a cursor from a path in the body and sends it back as a parameter. Stops when it is missing or empty.   |
| **Link header**            | Follows `Link: <…>; rel="next"`, the GitHub style. Stops when there is no next link.                          |

With **Page number** and **Offset and limit**, a server may also answer 404 for
the page after the last one. That ends the read, and the rows before it are
kept. On the first page, and for an address the server named itself, a 404 stays
an error.

A server may send fewer rows per page than you asked for. **Offset and limit**
counts the rows that really arrived, so nothing is left out. When a server
sends the same page again, because it does not know the parameter, the read
ends and those rows are kept once.

With **Link header**, the address may be a full one or only its end, such as
`</orders?page=2>`. It has to stay on the host you saved.

**A server that asks to slow down** (HTTP 429, or 503 with a `Retry-After`) is
asked again after the time it names, or after 1, 2, 4, 8 and 16 seconds when it
names none. After six tries, or when it wants more than a minute, the read ends
with the server's answer.

Reading also stops at Octa's row cap (**Settings → Performance**) and at a
fixed page ceiling. When it stops on a limit the status bar says so, because a
truncated table that looks complete is worse than a slow one.

**To stop a read**, press **Cancel** in the status bar. Nothing is opened, and
a tab you were refreshing keeps the rows it has.

## Opening one

**File → Open API endpoint...**, pick the endpoint, optionally give a different
path, and press Open. The result is an ordinary tab: filter it, chart it, run
SQL against it, save it to a file.

<kbd>Ctrl</kbd>+<kbd>R</kbd> re-runs the fetch, the same key that reloads a file
from disk.

## Command line and MCP

```bash
octa --api Orders
octa --api Orders --api-path /customers -f csv > customers.csv
```

See [`--api`](../cli/api.md). The assistant reaches the same endpoints through
the [`query_api`](../mcp/tools/query_api.md) and
[`list_api_connections`](../mcp/tools/list_api_connections.md) tools.

## Why a saved endpoint rather than a URL

The host and the credential are chosen once, by you, in Settings. Everything
else invokes what you saved:

- A **path** is always joined *under* the endpoint's base URL. An absolute URL
  passed as a path is treated as a path, so no command-line argument and no
  tool call from the assistant can move the request to a different host.
- **Redirects are not followed.** An endpoint that bounces elsewhere is a URL
  to fix in Settings, not a hop to take silently.
- A **next-page link pointing at another host stops the read** with an error.
  Those links are data the endpoint chose, and an endpoint should not be able
  to walk the fetch onto an address you never approved.

That is what makes these endpoints safe to expose to the assistant: it can use
them, but it cannot invent one.

Unlike the cloud and database connections, an API endpoint has no write path.
It is a read-only source.

## When you just want one address

For a one-off, there is nothing to configure: **File → Open URL...** downloads
an `http(s)://` address and opens it. That path is unauthenticated and makes a
single request by design. API endpoints exist for the cases it cannot reach.
