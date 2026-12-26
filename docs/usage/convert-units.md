# Convert units

**Columns > Convert units...** turns a column of measurements into another
unit, such as kilograms into pounds or Fahrenheit into Celsius. The result is
a new column, named after the source and the unit (`weight_lb`), right after
the one you pick. One Undo takes it away again, and the source column is
never changed.

## The dialog

| Field              | What it does                                                                                          |
|--------------------|-------------------------------------------------------------------------------------------------------|
| Column             | The column holding the values.                                                                        |
| Unit of the values | Where the unit of each value comes from: **One unit**, **From a column** or **Written in the cells**. |
| From               | With **One unit**: the unit every value is in.                                                        |
| Unit column        | With **From a column**: the column naming the unit of each row, such as `kg` or `lb`.                 |
| To                 | The unit for the new column.                                                                          |

- **One unit** is for a column of bare numbers whose unit you know, such as a
  `temp_f` column. The list under **To** then shows only units of the same
  kind.
- **From a column** is for a table that keeps the unit beside the number, an
  `amount` column and a `unit` column.
- **Written in the cells** is for text such as `12 kg`, `500g` or
  `5.5 lbs`. When most cells of the column look like that, the dialog starts
  on this choice.

Whichever you pick, a cell that names its own unit (`12 kg` in a column of
pounds) is read in that unit.

Units are picked from lists that show their names in your language with the
symbol beside them, such as *kilograms (kg)*, grouped by what they measure.
In the cells and in a unit column, a unit is read by its symbol or by its
name in English or the language Octa is set to: `kg`, `kilos`, `Kilogramm`,
`°C`, `degC`, `km/h`, `kph`, `sq ft`, `m^2`.

An amount of money such as `5 €` or `EUR 5` is not converted here. Split the
number from its sign with [Clean-up suggestions](cleanup-suggestions.md), then
[Reference data](reference-data.md) converts it to another currency.

## Which units

| Kind        | Units                                                                                        |
|-------------|----------------------------------------------------------------------------------------------|
| Length      | mm, cm, m, km, in, ft, yd, mi, nautical miles                                                |
| Area        | cm², m², ha, km², in², ft², yd², acres, mi²                                                  |
| Volume      | ml, cl, dl, l, hl, cm³, m³, in³, ft³, fluid ounces, pints, quarts, gallons (US and imperial) |
| Weight      | mg, g, kg, t, oz, lb, st                                                                     |
| Temperature | °C, °F, K                                                                                    |
| Speed       | m/s, km/h, mph, knots, ft/s                                                                  |
| Data size   | B, kB, MB, GB, TB, PB (powers of 1000) and KiB, MiB, GiB, TiB (powers of 1024)               |
| Energy      | J, kJ, MJ, Wh, kWh, MWh, cal, kcal, Btu                                                      |

A plain **pint**, **gallon** or **fluid ounce** written in a cell is the
imperial one; the American ones say so (`US pints`, `US gal`) or are picked
from the list. **Cal** with a capital C is a food Calorie, a kilocalorie.

Results keep twelve significant digits, so `1 lb` in kilograms is
`0.45359237` and not a long tail of floating point noise.

## What stays empty

The new column is empty, and the status line counts it, where a value

- has no number or no unit Octa can read (`heavy`, `12 bananas`), or
- is in a unit of another kind (`3 km` in a column converted into pounds).

Empty cells stay empty and are not counted. Decimal commas and thousands
separators are settled over the whole column, as on load, so `1,200 km` and
`2,500.5 km` read as twelve hundred and two and a half thousand.

## In a recipe

The step is recorded in the [recipe](recipes.md) as `convert_units` by column
and unit names, so it replays on next month's file.

## On a database tab or a partly loaded file

The conversion uses the rows the tab holds, and the status line says so when
that is not the whole table.

## Command line and MCP

`octa --convert-units` (see [`--convert-units`](../cli/convert-units.md)) and
the [`convert_units`](../mcp/tools/convert_units.md) MCP tool do the same.

## Try it

`samples/features/units.csv` holds weights, temperatures and distances written
every way the dialog reads them.
