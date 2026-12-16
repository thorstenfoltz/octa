# `--convert-units`

Add a column converted into another unit right after it and print the
table. Never modifies the file. The same engine as **Columns > Convert
units...**; see [Convert units](../usage/convert-units.md).

```sh
octa --convert-units parcels.csv --convert-column weight --to-unit lb
octa --convert-units weather.csv --convert-column temp --from-unit F --to-unit C
octa --convert-units trips.csv --convert-column distance --from-unit-column unit --to-unit km
```

## Flags

| Flag                 | Required? | Description                                               |
|----------------------|-----------|-----------------------------------------------------------|
| `--convert-units`    | yes       | The file.                                                 |
| `--convert-column`   | yes       | The column holding the values.                            |
| `--to-unit`          | yes       | The unit to convert into.                                 |
| `--from-unit`        | no        | The unit every value is in, for a column of bare numbers. |
| `--from-unit-column` | no        | A column naming the unit of each row.                     |

Without `--from-unit` or `--from-unit-column`, each cell names its own unit
(`12 kg`, `500g`). A cell naming its own unit keeps it in every case. Units
are given by symbol or name (`lb`, `pounds`, `°F`, `degF`, `km/h`, `MiB`);
[Convert units](../usage/convert-units.md#which-units) lists them all.

Both source flags at once, an unknown unit, a column that does not exist, or
a `--from-unit` of another kind than `--to-unit` exits 1 with the reason.

## Output

The whole table with the new column, named `<column>_<unit>`, right after
its source:

```text
item  weight  weight_lb      temp  unit
box   12 kg   26.4554714622  212   km
bag   500g    1.10231131092  32    mi
rock  heavy                  100   kg
```

How many values were converted, and how many stayed empty and why, goes to
stderr.

## See also

- MCP: [`convert_units`](../mcp/tools/convert_units.md)
- In the app: [Convert units](../usage/convert-units.md)
