# Fill Missing Values

**Data > Fill missing values...** replaces empty or null
cells in one column using a strategy you pick. Only empty/null cells are
changed; existing values are left alone. Apply is a single undo step.

## Strategies

| Strategy      | What it does                                           |
|---------------|--------------------------------------------------------|
| Mean          | Fill with the column's average (numeric columns only). |
| Median        | Fill with the middle value (numeric columns only).     |
| Mode          | Fill with the most common value, on a tie the first.   |
| Constant      | Fill with a fixed value you type.                      |
| Forward fill  | Copy the nearest non-empty value from above.           |
| Backward fill | Copy the nearest non-empty value from below.           |

A constant with a leading zero, such as `00000`, is filled in as written,
never as the number 0. In a text column a constant is always text: `7`
among names is the text 7, as pandas fills it.

A whole-number column filled with a value that has decimals, such as the
mean of 1 and 2, becomes a decimal column, so a save keeps the 1.5.

A strategy that doesn't fit the data (for example Mean on a text column)
shows an inline error and changes nothing. The operation respects
read-only mode.

## Command line and MCP

Also available as `octa --impute COL=STRATEGY` (see the
[`--impute`](../cli/impute.md) reference) and as the
[`fill_missing`](../mcp/tools/fill_missing.md) MCP / assistant tool.
