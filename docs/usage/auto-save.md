# Auto-save

Octa can save your open files automatically on a timer, so you do not have to
remember to press Save. It is **off by default**.

## Turning it on

Open **Settings > Saving files**:

- **Auto-save**: the on/off switch.
- **Auto-save every (minutes)**: how often a save happens, in whole minutes
  (minimum 1). For example, set 5 and Octa saves every five minutes.

The timer starts fresh whenever you apply Settings, so you always get a full
interval before the first save.

## What it saves

Each time the timer fires, Octa writes every open tab that has **unsaved changes**
and already exists as a **file on disk**, using the same Save you would run by
hand. When it writes at least one file, the status bar shows a brief
"Auto-saved N files" note.

## What it skips

Auto-save never interrupts you with a dialog. It quietly skips:

- Tabs that have never been saved to disk (they have no file yet, so use
  **Save as** once first).
- Cloud-backed tabs whose cloud connection does not have **Allow writes**
  switched on.
- A save that would normally ask a question first, namely a tab with a per-column
  rounding format, a new `.xlsx` carrying colours, frozen columns or number
  formats (see [Formatting in Excel files](saving.md#formatting-in-excel-files)),
  or a database file where you added or removed columns. Save those by hand so
  you can answer the prompt.
- A column with a time zone in a file that has no place for one, such as Excel
  or CSV (see [Time zones](saving.md#time-zones)). Press Ctrl+S once and
  answer; from then on auto-save follows that answer. A permanent answer in
  Settings avoids the question.
- A Parquet, Arrow or ORC file that would
  [leave values empty](saving.md#values-that-do-not-fit-their-column). Press
  Ctrl+S once and answer.
- An Excel sheet whose rows or columns you deleted or inserted in a way
  the workbook's cells cannot take (see [Excel](saving.md#excel-xlsx-xlsm)).
  The status bar says why; press Ctrl+S to choose what happens.
- A tab you are editing at that exact moment; it saves on the next tick once the
  edit is committed.
- A tab whose file has been changed on disk by something else since you opened
  it (see [When the file changed underneath you](saving.md#when-the-file-changed-underneath-you)).
  Auto-save leaves it alone so the question is put to you when you next save by
  hand.
