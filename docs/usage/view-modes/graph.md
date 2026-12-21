# Graph

**View → Graph** draws a JSON or YAML document as boxes joined by lines.
Every object and every list is a box, every entry is a row in it, and a
line runs from a row to the box it holds. Where the
[tree](json-and-yaml-tree.md) shows how deep something sits, the graph
shows what belongs to what.

It is offered for every file that has a JSON or YAML tree: `.json`,
`.jsonl`, `.yaml` / `.yml` and `.ipynb`. **F4** cycles to it like to any
other view, and **Find a command** lists it as *Graph view (JSON, YAML)*.

## Reading the boxes

- The name above a box is the key it sits under, or its place in a list
  (`0`, `1`, `2`...).
- A row that holds another object or list says how much is in it, for
  example `{} (3 keys)` or `[] (12 items)`. **Click the row** to open or
  fold its box.
- Text, numbers, true and false, and null have the colours of the tree.
- A long value is cut short. Hover it to read the rest.

The graph and the tree share what is open. Fold something in one and it is
folded in the other. If nothing has been opened yet, the graph starts with
the document's own box and the boxes directly in it.

A box shows up to **50** entries. The last row then says how many more there
are, such as `+950`. Click it for the next 50. How many a box shows at first
is **Settings → Performance → Graph view: entries per box**, where
**Unlimited** shows them all.

## Moving around

| To...                                      | Do this                                                                    |
|--------------------------------------------|----------------------------------------------------------------------------|
| Move the picture                           | Drag empty space, or <kbd>Shift</kbd> + wheel for sideways                 |
| Zoom in or out at the pointer              | Turn the wheel, <kbd>Ctrl</kbd> + wheel, or pinch on a touchpad            |
| Zoom in steps                              | **-** and **+** beside the percentage; click the percentage for 100%       |
| Zoom into one part                         | **Zoom to area**, then drag a rectangle; or drag with <kbd>Ctrl</kbd> held |
| See everything that is open                | **Fit to window**                                                          |
| Open every box, or fold all into the first | **Expand All** / **Collapse All**                                          |
| Find a key or a value                      | [Search](../search-and-filter.md); the next match is brought into view     |

At 100% the text is as big as the text in the rest of the window, so the
window's own zoom (the status bar's `- 100% +`, <kbd>Ctrl</kbd>+<kbd>Plus</kbd>
and <kbd>Ctrl</kbd>+<kbd>Minus</kbd>) makes the graph bigger and smaller
too.

The search looks at the rows that are shown. Press **Expand All** first to
search the whole document.

## Moving boxes

**Drag a box** to put it somewhere else. The boxes it opens move along with
it, so a branch stays together. Hold <kbd>Shift</kbd> while you drag to move
the one box alone.

The boxes stay where you put them while you open and fold, edit and search.
**Reset layout** puts every box back where Octa placed it. Moving boxes
changes nothing in the file.

## Showing part of the graph

Right-click a box:

- **Show only this branch** shows that box and the boxes it opens, and
  nothing else.
- **Hide this branch** takes that box and everything it opens out of the
  picture. The row that leads to it stays; click it to bring the box back.

**Show everything** brings back the whole document and every hidden branch.
The document's own box is always shown, so both entries are greyed on it.

Hiding is the graph's own: the [tree](json-and-yaml-tree.md) keeps the
branch open.

## Editing

**Double-click a value or a key** to change it. **Enter** keeps the change,
**Escape** drops it. It is the same edit the tree makes: the file's text
follows at once, the tab counts as modified and **Ctrl+S** saves. A value
you did not change stays exactly as it was.

As in the tree, a [text stays a text](json-and-yaml-tree.md#which-type-a-changed-value-gets)
and every other value takes the type of what you type.

Places in a list cannot be renamed, and new keys are added in the tree. In
[read-only mode](../editing.md#read-only-mode) (**F8**) boxes still open and
fold, and nothing can be changed.

Right-click copies the whole document, as it does in the tree.

## Export

**Export PDF**, **Export PNG** and **Export SVG** save what the graph
shows, also what lies outside the window, in the colours of the current
theme and with the boxes where you put them. To save one part, right-click
its box, pick **Show only this branch**, then export. A large picture is
written in the background, and the status bar says when it is done.

- PDF and SVG stay sharp at any size.
- A PNG has a limit of 64 million pixels. Above it Octa says so instead of
  writing the file. Take PDF or SVG then, or fold some boxes first.

The boxes inside a folded row or a hidden branch, and the entries behind a
`+N` row, are not in the export.

## Limitations

- A text that itself holds a JSON document is shown as text. The
  [tree](json-and-yaml-tree.md#unfolding-a-value-that-is-itself-json) can
  unfold it.
- XML and TOML files have no graph.

## See also

- [JSON & YAML tree](json-and-yaml-tree.md) for the same document as a list.
- [Raw text](raw-text.md) for the text itself.
- [Relationship Map](../relationship-map.md) for boxes and lines between
  tables.
