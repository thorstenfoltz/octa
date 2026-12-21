# Change column type

Every reader guesses a column's type when it opens the file, and one
stray value is enough to make it guess "text". A column of prices where
a single row reads `n/a` arrives as text, so it sorts alphabetically and
refuses to sum.

**Change type** fixes that after the file is open. That is deliberate:
load-time problems get fixed once you can see the data, never behind a
gate before it.

## Two doors, one set of rules

- **Right-click a column header, then Change type** is the fast one.
  Pick a type and the column converts on the spot, with no dialog to
  answer. When some values in the column would not convert, it opens the
  dialog below instead of half-converting a column you clicked through
  in a single gesture. With several columns selected, right-clicking the
  header of any one of them converts all of them, as one step.
- **Columns -> Change type...** opens that dialog directly, for when you
  want to see what will happen first. The action also has a rebindable
  shortcut, shipped unbound; set one under **Settings > Shortcuts** if
  you use it often.

Both doors run the same conversion, so they cannot disagree about what a
value means.

## What the dialog shows

- The columns to convert, as a tick list. It opens on the columns you
  had selected (or the column of the selected cell), and you can tick
  more or fewer.
- The type to change them to.
- One line per column: its current type, how many of the loaded values
  convert, and how many will not. A column the conversion would leave
  alone is shown in red, with the reason when you hover it.
- For each column, the first ten values that will not convert, with
  their row numbers, so you can see what kind of thing is in the way
  before committing.

On a partly loaded file these counts describe the rows that are loaded,
not the whole file, and the dialog says so.

## Values that will not convert

They keep their original text. They are never blanked, and their
presence never causes the conversion to be refused, with one exception:
a number never drops [a leading zero](#leading-zeros).

This matters more than it sounds. Octa stores a type per column and a
value per cell, so a column declared as a whole number can still hold
the one cell that reads `unknown`. Blanking it would destroy data;
refusing the whole column would leave the other 999 values unusable.
Keeping it is the only answer that loses nothing.

Every such cell is flagged as a problem cell, so <kbd>F10</kbd> and
<kbd>Shift</kbd>+<kbd>F10</kbd> step through them exactly as they step
through validation failures and detected outliers.

## Leading zeros

A postcode such as `01067`, a phone number such as `0171 123 456` or a part
number such as `0007` is a code. A number has no place for the zero in
front, so turning `01067` into 1067 would change the value without a word.

When a column holds such a value, changing it to **Whole number** or
**Decimal number** is an error, and the column stays text. The dialog opens
with the message in red, naming the first value and its row: *"Column zip
cannot become a number, 01067 in row 2 would lose its leading zero"*. The
other ticked columns still convert. `0`, `0.5` and `0,5` lose nothing and
convert as usual.

If the zeros only pad the numbers to one width (`000123`) and you do want
them gone, say so in the [SQL panel](sql.md), where a cast drops them:
`SELECT CAST(amount AS BIGINT) AS amount FROM data`.

## The types

| Type           | Reads                                                |
|----------------|------------------------------------------------------|
| Text           | anything, so this can never fail                     |
| Whole number   | `42`, `1,234`, `1.234` (see below)                   |
| Decimal number | `3.14`, `3,14`, `1.234,56`                           |
| Boolean        | `true`, `false`, `1`, `0`, `yes`, `no`               |
| Date           | seven layouts, see below                             |
| Date and time  | the same layouts plus a time, with or without a zone |

Numbers go through the same reader as the load-time number pass, so
both the English `1,234.56` and the European `1.234,56` are understood.

Converting to **Text** can never fail, so it is always available as a
way back out of a conversion you did not want.

## Dates

Dates go through the same seven layouts the loader itself uses, and the
layout is chosen for **each column as a whole**: whichever one reads the most
values wins, and then every value is read that way.

That choice is what makes the feature safe. Reading each value on its
own would let `02.03.2020` in a `DD.MM.YYYY` column be read as March
2nd in one row and February 3rd in the next. Choosing once means a
German column of `18.09.2026` converts cleanly and comes out in the
canonical `2026-09-18` form, instead of being refused for not already
looking like ISO.

Two consequences worth knowing:

- A column that is mostly European with one stray ISO value converts the
  European ones and leaves the ISO one as text. That is the honest
  outcome: the minority value would otherwise be read under a calendar
  convention it was not written in.
- A genuinely ambiguous column, where `01/02/2020` reads equally well as
  DD/MM and MM/DD, is read as DD/MM.

A date and time may carry its zone at the end: `Z`, `UTC` or `GMT`
(`2020-07-01 07:35:48 UTC`, the way BigQuery writes its timestamps as
text), or an offset such as `+02:00`, `+0200` or `+02`, with or without a
space before it. The zone is kept (see Time zones below). Zone abbreviations such as
`CET` or `CST` are not read, because the same letters name different
zones in different places, and a wrong guess would move every value.

### Time zones

A date and time written with a zone (`UTC`, `GMT`, `Z`, `+02:00`,
`+0200`, `+02`) keeps it:

- **Every value has the same zone**: the column keeps that zone. The type
  in the column header names it (`Timestamp(UTC)`)
  and each cell shows the time as written, without the zone:
  `2020-07-01 09:35:48 +02:00` shows `2020-07-01 09:35:48` in a `+02:00`
  column.
- **The zones differ**: every value is moved to UTC and the type says
  UTC, since a column names one zone.
- **No value has a zone**: the column has none either
  (`Timestamp`).

For Date and time the dialog shows, beside each column's type now, the
type it will get, zone included.

Parquet, Arrow, DuckDB and Lance files save the zone and the right moment.
Excel, CSV, JSON and every other format have no place for a zone, so a save to
one of them [asks what should happen to it](saving.md#time-zones): lose it,
keep the column as text with the zone, or put the zone in a column of its own.
Save to database stores the right moment, in UTC, on every database
and in DuckDB and SQLite files.

**The hour that happens twice.** When the clocks go back in autumn, a column
in a zone with summer time, such as `Europe/Berlin`, shows the same hour twice.
Those cells keep their offset, `2024-10-27 02:30:00+02:00` and then
`2024-10-27 02:30:00+01:00`, so each is saved as its own moment and they sort
in the order they happened. pandas, DuckDB and Postgres show the offset beside
every such time; Octa shows it only where the time alone could mean two
moments. A time typed into that hour without an offset is read as the first
of the two, as Python and JavaScript read it.

When a column mixes zones, or has values with a zone and values without,
the dialog says so under the column, with the count per zone ("Mixes
time zones (UTC 980, +02:00 15, no zone 5)"). Choosing a type from the
column header opens the dialog for such a column instead of converting
at once. Two choices settle it:

- **Values without a zone**: **Keep as text** (the default, nothing is
  guessed), **Read as UTC**, or **Read in a zone you pick**. In a picked
  zone, a time inside a clock change (the hour that happens twice in
  autumn or never in spring) keeps its text. Values read this way count
  as having that zone: read as UTC beside `UTC` values, the column stays
  UTC with every time as written; beside `+02:00` values, the zones
  differ and the column becomes UTC. Values kept as text do not count.
- **Keep each value's zone in a new column** adds `<column>_zone` right
  after the column, holding the zone each value was written in, empty
  where the value had none.

Both choices are greyed until a ticked column mixes zones, and apply to
every ticked column that does. One <kbd>Ctrl</kbd>+<kbd>Z</kbd> undoes
the conversion together with its zone column. A recipe records the
choices.

### How the layout is chosen, and the knob that controls it

The vote does not read the whole column. It reads the first 10,000 values,
because deciding the layout means parsing each value under **all seven**
layouts: seven date parses per value, in one go, on the thread that draws the
window. Uncapped on a five-million-row column that is thirty-five million
parses, and the window would stop responding for several seconds on a single
menu click.

The sample never changes a reported count. Whichever layout wins, every loaded
row is then classified under it, so the preview's "converts / will not
convert" numbers always describe the whole loaded table.

**Settings > Performance > Change type > Date layout sample** changes the
number, and a companion **Unlimited** box reads the whole column. Raising it
is worth doing in exactly one situation: when a column's first values are not
representative of the rest. A file sorted so that every ISO-formatted row
comes first, with the European ones after, can elect the minority layout from
a small sample and leave the majority of the column as text. Raising the
sample fixes that, at the cost of the freeze described above.

If you are unsure, leave it alone. 10,000 values settle a vote that is
usually unanimous by value fifty.

## Every date column at once

**Columns -> Detect dates** finds the text columns that hold nothing but
dates and turns all of them into date columns in one go. It is the same
check **Settings > Opening files > Detect dates on load** runs when a
file opens, and the way to get dates with that setting off, which it is
by default.

It runs in the background, so the window keeps responding on a table of
millions of rows. Only columns whose first thousand values look like
dates are read in full. While it runs the tab is read-only and neither
sorts nor loads more rows, because the answer goes back in by row
number. One <kbd>Ctrl+Z</kbd> undoes every column it converted.

A column that two layouts fit (`01/02/2020`) gets the same question the
loader asks. A column where most but not all values are dates stays
text, with a note naming the values that are not; **Change type**
converts it anyway and keeps those values as text.

A column whose values all carry one zone converts and keeps that zone,
its cells showing the time as written. A column that mixes zones, or has values with
a zone beside values without, stays text and is listed in the banner
"Kept as text because the time zones differ in ...", with the count per
zone and a **Change type...** button that opens the dialog on those
columns with Date and time chosen, where you decide how to read the
values without a zone. `2020-07-01 07:35:48 UTC` beside
`2020-07-01 09:35:48` stays text and is listed, and so does `... UTC`
beside `... +02:00`. With **Detect dates on load** on, **Use as header
row** and **First row is header** check dates again and show the same
banner.

## Strict or mixed

By default the conversion is **mixed**: what parses is converted, and what
does not keeps its text. That is what makes the feature useful on a real
column, where one `n/a` should not cost you the other 999 numbers.

Sometimes that is exactly the wrong outcome. A column of "mostly numbers"
still sorts and sums as a number column while quietly leaving the
stragglers out, and you may prefer to know before the column is changed
rather than after.

Tick **Only convert if every value converts** and a column is refused
whenever anything in it would fail. That column is not changed at all:
not its values, not its declared type. The other ticked columns still
convert. The dialog then stays open on the columns it left alone, naming
each one and how many values blocked it, so you can look at them in the
failure list, fix them, or untick the box and convert the rest anyway.

A column where not a single value converts is never changed, strict or
not, since it would get the new type with every value still text. The
dialog names it in the same way.

## Undo

The whole conversion is one entry on the undo stack, not one per cell
or per column. A single <kbd>Ctrl</kbd>+<kbd>Z</kbd> puts every column
it converted back exactly as it was, including the values that kept
their text and each column's original declared type.

## Read-only mode

Changing a column's type is an edit, so it is off in read-only mode. The
menu entry and the Convert button explain why when you hover them.

## Command line and MCP

The same job without the GUI:

- MCP: [`transform_columns`](../mcp/tools/transform_columns.md). It works
  like **strict**: with nobody to look at the values that would keep their
  text, a cast where any value does not convert is refused and nothing is
  written.
