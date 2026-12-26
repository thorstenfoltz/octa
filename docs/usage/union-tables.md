# Union Tables

**Data > Union tables...** stacks two or more open tabs on
top of each other into one new table, like appending several exports of the
same shape.

## How it works

Tick the tabs to combine. Octa builds a **reconciliation plan**: the result
has the union of all their columns. For each merged column you can keep or
drop it and choose its target type. Columns that appear in only some tables
are filled with empty cells for the rest. Mixed numeric types widen to a
common number type; otherwise the column falls back to text.

A chosen type converts the values too, text such as `2024-02-29` or `yes`
included. When a value does not read as the chosen type, the column stays text
and every value is kept as it was.

Dates and times in two time zones are moved to UTC, and the column's type
says so. When one table names a zone and another does not, nobody knows which
zone the second one means, so the column becomes text and the zoned values
keep their zone (`2024-07-01 09:00:00+02:00`).

By default column names must match exactly, because to some downstream tools a
renamed-only-in-case column really is a different column. Tick **Ignore upper
and lower case in column names** to merge `Amount` and `amount` into one
column; the first spelling encountered names the result, so the output is
named the way one of the real sources spells it. The same option is
`--union-ignore-case` on the command line and `ignore_case` on the
`union_tables` assistant tool. A table that holds both `ID` and `id` is refused
then, since only one of the two could be kept. Rename one, or leave the column
out.

Apply opens the combined result in a new tab, leaving the sources
untouched.

## An example

Two monthly exports that drifted apart, `jan.csv`:

| id | Amount |
|----|--------|
| 1  | 10     |
| 2  | 20     |

and `feb.csv`:

| id | amount | note |
|----|--------|------|
| 3  | 7.5    | late |

By default `Amount` and `amount` are two columns, each empty where the other
file has nothing:

| id | Amount | amount | note |
|----|--------|--------|------|
| 1  | 10     |        |      |
| 2  | 20     |        |      |
| 3  |        | 7.5    | late |

With **Ignore upper and lower case in column names** they are one column,
named `Amount` after the first file, and the whole numbers widen to decimals
to fit 7.5:

| id | Amount | note |
|----|--------|------|
| 1  | 10.0   |      |
| 2  | 20.0   |      |
| 3  | 7.5    | late |

## Saving the result back in its own format

When every source shares one format, the result tab remembers it. Save as then
opens pre-filled with a matching name, so unioning forty JSON files and writing
one JSON file back is a single click. With a mixed selection there is no single
answer, so the picker opens with no suggestion and you choose the format.

Nothing is written until you save: Apply only opens a tab.

One limit worth knowing for nested formats: Octa reconciles the *columns* of
each source, so nested JSON comes back flattened, with one column per leaf
(`address.city` rather than a nested object).

## Union files straight from the sidebar

You do not have to open a tab per file first. In the directory sidebar:

1. **Ctrl-click** each file you want (**Shift-click** selects a whole run
   between the last click and this one). Selected rows stay highlighted, and
   a ***N* selected** bar appears at the top of the sidebar.
2. Click **Union...** in that bar, or right-click any selected file and
   choose **Union selected files...**.

Octa reads the files and opens the same reconciliation plan as above, with
one checkbox per file instead of per tab. This is the quick way to stack a
folder of partitioned exports: forty `part-*.parquet` files become one
table without forty tabs. It is not parquet-specific, and the files need not
even share a format: any mix Octa can read (CSV, JSON, parquet, ...) unions
together, since the columns are reconciled either way.

A plain click still opens a file as before, and clears the selection.
Files that cannot be read are skipped, and the status bar reports how many.

Reading many files takes a moment, so it happens in the background: the window
stays responsive and the status bar shows a spinner with a running count
(`Reading files for union: 12/40`) until the dialog opens.

## Union files in the cloud

The same works in the [cloud sidebar](cloud-storage.md). **Ctrl-click** the
objects you want, then click **Union...** in the selection bar that appears
at the top of the cloud section.

Octa downloads the selected objects in the background and then opens the
same reconciliation dialog. A folder of partitioned parquet parts in S3,
Azure Blob or GCS becomes one table without opening a tab per object. As
with local files, a plain click still just opens the object.

The status bar tracks both stages, so a slow bucket never looks like a freeze:
first `Downloading files to union: 12/40`, then the reading count.

Objects download **eight at a time** by default, not one after another.
Fetching from an object store is mostly waiting for the round trip rather than
moving bytes, so a folder of small parquet parts used to spend nearly all of
its time idle between requests. Eight is about what a browser allows per host:
enough to hide the latency, low enough not to trip the rate limiting S3, Azure
and GCS apply to a burst from one client. The files are still handed to the
reconciler in the order the folder listed them, whatever order they arrive in.

Change that number under **Parallel cloud connections** in
[Settings > Performance](../reference/settings.md#performance), or give one
connection its own number in its form (see
[How many objects at once](cloud-storage.md#how-many-objects-at-once)). The minimum is
1, which restores the old one-at-a-time behaviour and is the setting to reach
for if a provider or a corporate proxy starts refusing requests. Raising it
helps most on a fast link to a distant region; pushed far enough it only earns
rate-limit errors, since each worker is a thread holding its own request
open.

Whole folders go in one action, with no object-by-object ticking: right-click a
folder in the cloud tree and choose **Union tables in this folder...**, or
**Union tables in this folder and subfolders...** for a recursive sweep. Octa
lists the prefix, keeps the objects it can read, and unions those, so a prefix
full of `part-*.parquet` becomes one table without picking the parts by hand.

A folder union reads every file fully into memory, so it stops after **500**
files by default and the status bar reports how many were skipped. Change that
number, or tick **Unlimited**, under **Folder union file cap** in
[Settings > Performance](../reference/settings.md#performance).

## Command line and MCP

Also available as `octa --union` (see the [`--union`](../cli/union.md)
reference) and as the [`union_tables`](../mcp/tools/union_tables.md) MCP /
assistant tool. To match rows side-by-side on a key instead of stacking
them, use [Join Tables](join-tables.md).
