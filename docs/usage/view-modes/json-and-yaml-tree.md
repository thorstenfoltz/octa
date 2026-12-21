# JSON & YAML tree View

A Firefox-style collapsible tree for inspecting JSON, JSONL, and
YAML documents. The same renderer handles both: the YAML tree is
fed by `serde_yaml` converted to the same `serde_json::Value` shape
that JSON uses.

![JSON tree view](../../assets/screenshots/json-tree-view.png){ .screenshot-placeholder }

## When the tree view is available

- `.json` and `.jsonl` files: JSON tree mode shows in the View
  menu after a successful parse.
- `.ipynb` files: a Jupyter notebook is JSON, so its tree is offered
  too, beside the [Notebook view](notebook.md) it opens in.
- `.yaml` / `.yml` files: YAML tree mode shows after parse.

Both modes parse the file once at load time and cache the result
on the tab.

You can also open JSON / YAML in [Table view](../table-view.md)
(the file's key-value pairs become columns) or
[Raw view](raw-text.md), or draw it as boxes and lines in the
[Graph](graph.md). The tree is just one of several lenses.

## Interaction

- **Click a value** to select its text
- **Ctrl+C** copies the selected text.
- **Right-click anywhere** for the context menu:
    - Copy JSON (whole document, pretty-printed)
    - Copy YAML (when the tree is YAML)

## Unfolding a value that is itself JSON

A field whose *string* holds a whole JSON document is a common shape in
logs and API dumps, and it arrives as one endless leaf. Such a leaf gets
a small `[+]` beside it: click to unfold the string into a tree of its
own, with keys, arrays and collapsible objects exactly like the file's
own structure, click `[-]` to fold it back. Unfolding opens every level,
since seeing the keys is the point.

This is display only. The unfolded document is not merged into the file:
its rows cannot be renamed, edited or added to, and nothing about the
file changes. They do take part in [search](../search-and-filter.md), so
a term buried inside the blob is findable. If the string is not valid
JSON after all, a single row says so instead of the content.

## Editing in place

The tree view supports in-place editing of both keys (on objects)
and values:

- **Double-click an object key** to enter rename mode. The cell
  becomes a TextEdit pre-filled with the current key. **Enter**
  commits; **Escape** cancels. Key order is preserved by rebuilding
  the underlying `serde_json::Map` (otherwise renaming an object
  key would re-alphabetise the document).
- **Double-click a value** to edit it. See below for the type it gets.
- The `+` button next to an expanded `{` opens a small TextEdit
  for adding a new key with a default empty-string value.
- **Array indices are NOT renamable**, since they're position-based.
- In [read-only mode](../editing.md#read-only-mode) (**F8**) none of this
  works, and the `+` button is greyed.

Edits propagate to the underlying buffer (`tab.raw_content`) by
re-serialising. The tab is flagged as modified; **Ctrl+S** writes
back (see [Saving](../saving.md) for per-format mechanics).

In a YAML file every text keeps its quotes as the file had them:
`country: 'NO'` stays quoted and `become: yes` stays bare, so neither
changes meaning for older YAML readers (YAML 1.1, such as Python's PyYAML
or Ansible), which read a bare `no` as false and `12:30` as 750. A text
you change into such a word is quoted, unless the file had a bare word
in that place. A key written as a number (`200:`) stays a number.

### Which type a changed value gets

- **A text stays a text**, whatever you type. A postcode `"01234"`
  corrected to `01235` keeps its leading zero.
- **A number, true, false or null takes the type of what you type**: `42`
  is a number, `true` and `false` a true/false value, `null` is null, and
  anything else is a text. Digits with a leading zero are a text too, since
  JSON has no such number.
- **An empty text** follows the second rule, so a new key, which starts
  empty, can hold any of them.

To turn one text into a number, change it in the [Raw view](raw-text.md), or
empty it first: press **Enter** on the empty field, then type the number. To
turn a whole column of them into numbers, go to the Table view and use
[Change type](../change-column-type.md).

## Expand-to-depth control

Above the tree, a small **Depth: N** input controls auto-expansion.
Type a number to expand the tree to that depth (1 = top-level keys,
2 = one level of nesting, etc.). The maximum depth of the current
document is cached on load and shown next to the input.

## Why the same renderer for both formats

JSON and YAML both serialise into the same recursive enum (objects,
arrays, strings, numbers, booleans, nulls). YAML adds a few
sugar-types (timestamps, sets) that `serde_yaml` lowers into JSON
equivalents during conversion, so by the time the tree renderer
sees the data it doesn't care which format produced it. This means:

- The same edit semantics work for both.
- Saving back uses the format-specific serializer
  (`serde_json::to_string_pretty` for JSON,
  `serde_yaml::to_string` for YAML).
- The right-click "Copy as JSON" / "Copy as YAML" menu items vary
  per format.

## Limitations

- **No JSON Schema validation.** Octa won't tell you if the
  document violates an attached schema.
- **No diff between JSON files.** Use the [Compare view](compare.md)
  with Row Hash Diff or Text Diff.
- **A YAML edit writes the whole document again.** Comments are dropped,
  anchors and aliases (`&name`, `*name`) are written out as copies, and
  tags such as `!Ref` are lost. Edit a file that has them in the
  [Raw view](raw-text.md).
- **Cycles aren't expected.** JSON/YAML can't represent cycles, but
  YAML anchors that loop would crash the renderer; `serde_yaml`
  flattens them on load.

## See also

- [Graph](graph.md) shows the same document as boxes joined by lines.
- [Settings → Search & text views](../../reference/settings.md#search-text-views)
  for default search mode.
- [SQL panel](../sql.md): JSON Lines opens as rows, queryable via SQL.
- [Parse in new tab](../editing.md#parse-in-new-tab) lifts JSON or
  YAML shaped text out of an individual cell, row, or column into its
  own tree.
