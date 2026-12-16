# Rows behind a number

A pivot says shop Berlin sold 412 in March. Which orders are those?
Right-click the number and choose **Show rows behind this number**. Octa goes
back to the table the result was counted from and filters it to exactly those
rows.

It works on the result tabs of these analyses:

| Result                            | A cell shows                                                                                     |
|-----------------------------------|--------------------------------------------------------------------------------------------------|
| [Pivot](pivot.md)                 | The rows of that group and that column. A group cell shows the whole group                       |
| [Summary](summary.md)             | Empty and filled counts: those rows. Min, max, most common value: the rows holding it            |
| [Cohorts](cohorts.md)             | What the people counted there did in that period. The cohort or its size: all their rows         |
| [Funnel](funnel.md)               | The rows of that step for the people who got that far. **dropped**: the last step they did reach |
| [Customer segments (RFM)](rfm.md) | The purchases of that customer                                                                   |

Double-clicking a cell still edits it, as in every other table.

## What happens to the filters

The filters this puts on the table are ordinary column filters. They take the
place of the filters, the search and the hidden rows the tab had, and you see
them in the column headers and the status bar, where you can change or remove
them as usual. Nothing in the data changes.

On a database tab the analysis counts only what the tab's own filters let
through, so those filters come back with it.

## When the entry is greyed

- **The result has no rows behind it.** An average, a sum over a whole column
  or a count of distinct values comes from every row, so there is nothing to
  narrow down. A cohort's period the data does not reach yet is empty for the
  same reason.
- **The table was closed.** The result keeps no copy of its source. Open the
  table again and run the analysis again.
- **A column is gone.** It was renamed or deleted in the source since.

If you edited the source after the analysis ran, the rows are those that match
now, so they can differ from the number.

## On a live database

A cohort table or funnel counted [by the database](analyses-on-live-databases.md)
asks the database who the people were, then filters the tab to them. The status
bar shows the query and can cancel it. A tab that holds only part of its table
filters the rows it has loaded, so use **Load whole table** first if you need
every one of them.

## Keyboard

**Show rows behind this number** has a shortcut without a key. Set one in
**Settings -> Shortcuts**, or find the command with Ctrl+K. It uses the
selected cell.
