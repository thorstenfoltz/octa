//! Convert units: `12 kg` to pounds, Fahrenheit to Celsius, square feet to
//! square metres, as a new column beside the old one.
//!
//! The unit of each value comes from one of three places: one unit for the
//! whole column, a column naming it per row, or the cell itself (`12 kg`).
//! A cell that names its own unit is read in that unit whichever is chosen,
//! since that is what the cell says. The target is one unit of the same
//! quantity; a value in another quantity (`12 km` asked for in kilograms)
//! stays empty and is counted, never guessed at.
//!
//! Factors are the exact definitions (an inch is 0.0254 m), results are cut
//! to 12 significant digits so `2.5399999999999996` does not appear. Names
//! come from Unicode CLDR in the user's language (`kilograms (kg)`, see
//! `reference::names`); a unit is read from its symbol, its id, its name in
//! English or in the language Octa speaks, case ignored.

use std::collections::HashMap;

use crate::data::num_parse::{NumberOutcome, infer_column};
use crate::data::{CellValue, DataTable};

/// What a unit measures. Only units of one quantity convert into each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quantity {
    Length,
    Area,
    Volume,
    Mass,
    Temperature,
    Speed,
    Data,
    Energy,
}

impl Quantity {
    pub const ALL: [Quantity; 8] = [
        Self::Length,
        Self::Area,
        Self::Volume,
        Self::Mass,
        Self::Temperature,
        Self::Speed,
        Self::Data,
        Self::Energy,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Length => "unitconv.q_length",
            Self::Area => "unitconv.q_area",
            Self::Volume => "unitconv.q_volume",
            Self::Mass => "unitconv.q_mass",
            Self::Temperature => "unitconv.q_temperature",
            Self::Speed => "unitconv.q_speed",
            Self::Data => "unitconv.q_data",
            Self::Energy => "unitconv.q_energy",
        }
    }
}

/// One unit. A value `v` in it is `v * factor + offset` in the quantity's
/// base unit (metre, square metre, cubic metre, kilogram, kelvin, metre per
/// second, byte, joule); only temperatures have an offset.
#[derive(Debug, PartialEq)]
pub struct Unit {
    /// Stable id, used by the command line, MCP, recipes and the new
    /// column's name (`weight_lb`).
    pub id: &'static str,
    /// As shown beside the name.
    pub symbol: &'static str,
    /// The name when CLDR has none for it.
    pub english: &'static str,
    pub quantity: Quantity,
    pub factor: f64,
    pub offset: f64,
    /// Other ways people write it.
    pub aliases: &'static [&'static str],
}

const fn u(
    id: &'static str,
    symbol: &'static str,
    english: &'static str,
    quantity: Quantity,
    factor: f64,
    aliases: &'static [&'static str],
) -> Unit {
    Unit {
        id,
        symbol,
        english,
        quantity,
        factor,
        offset: 0.0,
        aliases,
    }
}

use Quantity::*;

/// Every unit, grouped by quantity, small to large within a system.
pub const UNITS: &[Unit] = &[
    u("mm", "mm", "millimetres", Length, 0.001, &[]),
    u("cm", "cm", "centimetres", Length, 0.01, &[]),
    u("m", "m", "metres", Length, 1.0, &["mtr"]),
    u("km", "km", "kilometres", Length, 1000.0, &["kms"]),
    u("in", "in", "inches", Length, 0.0254, &[]),
    u("ft", "ft", "feet", Length, 0.3048, &[]),
    u("yd", "yd", "yards", Length, 0.9144, &["yds"]),
    u("mi", "mi", "miles", Length, 1609.344, &[]),
    u("nmi", "nmi", "nautical miles", Length, 1852.0, &[]),
    u(
        "cm2",
        "cm²",
        "square centimetres",
        Area,
        1e-4,
        &["cm^2", "sq cm"],
    ),
    u(
        "m2",
        "m²",
        "square metres",
        Area,
        1.0,
        &["m^2", "sqm", "sq m", "qm"],
    ),
    u("ha", "ha", "hectares", Area, 1e4, &[]),
    u(
        "km2",
        "km²",
        "square kilometres",
        Area,
        1e6,
        &["km^2", "sq km"],
    ),
    u(
        "in2",
        "in²",
        "square inches",
        Area,
        0.00064516,
        &["in^2", "sq in"],
    ),
    u(
        "ft2",
        "ft²",
        "square feet",
        Area,
        0.09290304,
        &["ft^2", "sq ft", "sqft"],
    ),
    u(
        "yd2",
        "yd²",
        "square yards",
        Area,
        0.83612736,
        &["yd^2", "sq yd"],
    ),
    u("acre", "ac", "acres", Area, 4046.8564224, &[]),
    u(
        "mi2",
        "mi²",
        "square miles",
        Area,
        2589988.110336,
        &["mi^2", "sq mi"],
    ),
    u("ml", "ml", "millilitres", Volume, 1e-6, &[]),
    u("cl", "cl", "centilitres", Volume, 1e-5, &[]),
    u("dl", "dl", "decilitres", Volume, 1e-4, &[]),
    u("l", "l", "litres", Volume, 1e-3, &["ltr", "lt"]),
    u("hl", "hl", "hectolitres", Volume, 0.1, &[]),
    u(
        "cm3",
        "cm³",
        "cubic centimetres",
        Volume,
        1e-6,
        &["cm^3", "cc", "ccm"],
    ),
    u("m3", "m³", "cubic metres", Volume, 1.0, &["m^3", "cbm"]),
    u(
        "in3",
        "in³",
        "cubic inches",
        Volume,
        1.6387064e-5,
        &["in^3", "cu in"],
    ),
    u(
        "ft3",
        "ft³",
        "cubic feet",
        Volume,
        0.028316846592,
        &["ft^3", "cu ft"],
    ),
    u(
        "fl_oz",
        "fl oz",
        "US fluid ounces",
        Volume,
        2.95735295625e-5,
        &["floz", "fl. oz"],
    ),
    u(
        "fl_oz_imp",
        "imp fl oz",
        "fluid ounces",
        Volume,
        2.84130625e-5,
        &[],
    ),
    u("pt", "pt", "US pints", Volume, 4.73176473e-4, &[]),
    u("pt_imp", "imp pt", "pints", Volume, 5.6826125e-4, &[]),
    u("qt", "qt", "US quarts", Volume, 9.46352946e-4, &[]),
    u("gal", "gal", "US gallons", Volume, 3.785411784e-3, &[]),
    u("gal_imp", "imp gal", "gallons", Volume, 4.54609e-3, &[]),
    u("mg", "mg", "milligrams", Mass, 1e-6, &[]),
    u("g", "g", "grams", Mass, 1e-3, &[]),
    u(
        "kg",
        "kg",
        "kilograms",
        Mass,
        1.0,
        &["kgs", "kilo", "kilos"],
    ),
    u("t", "t", "tonnes", Mass, 1000.0, &[]),
    u("oz", "oz", "ounces", Mass, 0.028349523125, &[]),
    u("lb", "lb", "pounds", Mass, 0.45359237, &["lbs"]),
    u("st", "st", "stones", Mass, 6.35029318, &[]),
    Unit {
        id: "c",
        symbol: "°C",
        english: "degrees Celsius",
        quantity: Temperature,
        factor: 1.0,
        offset: 273.15,
        aliases: &["C", "degC", "deg C", "celsius", "centigrade"],
    },
    Unit {
        id: "f",
        symbol: "°F",
        english: "degrees Fahrenheit",
        quantity: Temperature,
        factor: 5.0 / 9.0,
        // 0 K is -459.67 °F.
        offset: 459.67 * 5.0 / 9.0,
        aliases: &["F", "degF", "deg F", "fahrenheit"],
    },
    u("k", "K", "kelvins", Temperature, 1.0, &["kelvin"]),
    u("m_s", "m/s", "metres per second", Speed, 1.0, &["mps"]),
    u(
        "km_h",
        "km/h",
        "kilometres per hour",
        Speed,
        1.0 / 3.6,
        &["kmh", "kph", "km/hr", "kmph"],
    ),
    u("mph", "mph", "miles per hour", Speed, 0.44704, &["mi/h"]),
    u("kn", "kn", "knots", Speed, 1852.0 / 3600.0, &["kts"]),
    u("ft_s", "ft/s", "feet per second", Speed, 0.3048, &["fps"]),
    u("b", "B", "bytes", Data, 1.0, &["byte"]),
    u("kb", "kB", "kilobytes", Data, 1e3, &[]),
    u("mb", "MB", "megabytes", Data, 1e6, &[]),
    u("gb", "GB", "gigabytes", Data, 1e9, &[]),
    u("tb", "TB", "terabytes", Data, 1e12, &[]),
    u("pb", "PB", "petabytes", Data, 1e15, &[]),
    u("kib", "KiB", "kibibytes", Data, 1024.0, &[]),
    u("mib", "MiB", "mebibytes", Data, 1048576.0, &[]),
    u("gib", "GiB", "gibibytes", Data, 1073741824.0, &[]),
    u("tib", "TiB", "tebibytes", Data, 1099511627776.0, &[]),
    u("j", "J", "joules", Energy, 1.0, &[]),
    u("kj", "kJ", "kilojoules", Energy, 1e3, &[]),
    u("mj", "MJ", "megajoules", Energy, 1e6, &[]),
    u("wh", "Wh", "watt hours", Energy, 3600.0, &[]),
    u("kwh", "kWh", "kilowatt hours", Energy, 3.6e6, &[]),
    u("mwh", "MWh", "megawatt hours", Energy, 3.6e9, &[]),
    u("cal", "cal", "calories", Energy, 4.184, &[]),
    // A food Calorie, capital C, is a kilocalorie.
    u("kcal", "kcal", "kilocalories", Energy, 4184.0, &["Cal"]),
    u(
        "btu",
        "BTU",
        "British thermal units",
        Energy,
        1055.05585262,
        &[],
    ),
];

pub fn unit_by_id(id: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| u.id == id)
}

pub fn units_of(q: Quantity) -> impl Iterator<Item = &'static Unit> {
    UNITS.iter().filter(move |u| u.quantity == q)
}

/// The unit's name in the language Octa speaks.
pub fn name(unit: &Unit) -> &'static str {
    crate::data::reference::names::unit_name(unit.id).unwrap_or(unit.english)
}

/// `kilograms (kg)`, for a picker.
pub fn label(unit: &Unit) -> String {
    format!("{} ({})", name(unit), unit.symbol)
}

/// The unit `text` names: its symbol, id or another usual spelling (the
/// exact case first, so `Cal` is a kilocalorie and `cal` a calorie), then
/// any case, then its name in the language Octa speaks or in English.
pub fn read_unit(text: &str) -> Option<&'static Unit> {
    let t = text.trim().trim_end_matches('.');
    if t.is_empty() {
        return None;
    }
    let spellings = |u: &'static Unit| {
        [u.symbol, u.id]
            .into_iter()
            .chain(u.aliases.iter().copied())
    };
    if let Some(u) = UNITS.iter().find(|u| spellings(u).any(|s| s == t)) {
        return Some(u);
    }
    let lower = t.to_lowercase();
    if let Some(u) = UNITS
        .iter()
        .find(|u| spellings(u).any(|s| s.to_lowercase() == lower))
    {
        return Some(u);
    }
    // `°C`, `° C`: the degree sign is part of no name.
    if let Some(rest) = t.strip_prefix('°') {
        return read_unit(rest);
    }
    crate::data::reference::names::unit_by_name(t)
        .and_then(unit_by_id)
        .or_else(|| {
            let folded = crate::data::country_match::normalise(t);
            UNITS
                .iter()
                .find(|u| crate::data::country_match::normalise(u.english) == folded)
        })
}

/// `value` in `from`, said in `to`. Both must measure the same quantity.
pub fn convert(value: f64, from: &Unit, to: &Unit) -> f64 {
    let base = value * from.factor + from.offset;
    tidy((base - to.offset) / to.factor)
}

/// 12 significant digits: enough for any measurement, and the float noise
/// of the factors (`2.5399999999999996`) is gone.
pub(super) fn tidy(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.11e}").parse().unwrap_or(x)
}

/// `12 kg` into `("12", "kg")`; `None` when the text does not start with a
/// number or nothing follows it.
fn split_number(text: &str) -> Option<(&str, &str)> {
    let t = text.trim();
    let end = t
        .char_indices()
        .find(|&(i, c)| {
            !(c.is_ascii_digit()
                || matches!(c, '.' | ',' | '\'' | ' ' | '\u{a0}' | '\u{202f}')
                || (i == 0 && matches!(c, '-' | '+' | '\u{2212}')))
        })
        .map_or(t.len(), |(i, _)| i);
    let (head, tail) = t.split_at(end);
    let head = head.trim();
    (head.chars().any(|c| c.is_ascii_digit())).then_some((head, tail.trim()))
}

/// Where the unit of each value comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum FromUnit {
    /// One unit for the whole column.
    Fixed(&'static Unit),
    /// A column naming the unit on each row.
    Column(usize),
    /// Written in the cell: `12 kg`.
    InCells,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConvertSpec {
    pub column: usize,
    pub from: FromUnit,
    pub to: &'static Unit,
}

/// What a conversion did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// The new column.
    pub name: String,
    pub converted: usize,
    /// Values with no number in them, or no unit Octa knows.
    pub unreadable: usize,
    /// Values in a unit of another quantity than the target's.
    pub other_quantity: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertError {
    /// The fixed unit measures something else than the target.
    FixedOtherQuantity,
    /// The unit column is the column to convert.
    UnitColumnIsSource,
    NoSuchColumn,
}

impl ConvertError {
    pub fn key(self) -> &'static str {
        match self {
            Self::FixedOtherQuantity => "unitconv.err_other_quantity",
            Self::UnitColumnIsSource => "unitconv.err_same_column",
            Self::NoSuchColumn => "unitconv.err_no_column",
        }
    }
}

/// The converted values, one per row (`Null` where nothing converts), and
/// the counts. Empty cells stay empty and count nowhere.
pub fn convert_values(
    table: &DataTable,
    spec: &ConvertSpec,
) -> Result<(Vec<CellValue>, Outcome), ConvertError> {
    let cols = table.col_count();
    if spec.column >= cols {
        return Err(ConvertError::NoSuchColumn);
    }
    match spec.from {
        FromUnit::Fixed(u) if u.quantity != spec.to.quantity => {
            return Err(ConvertError::FixedOtherQuantity);
        }
        FromUnit::Column(c) if c == spec.column => return Err(ConvertError::UnitColumnIsSource),
        FromUnit::Column(c) if c >= cols => return Err(ConvertError::NoSuchColumn),
        _ => {}
    }
    let rows = table.row_count();
    let cell = |r: usize, c: usize| table.get(r, c).cloned().unwrap_or(CellValue::Null);
    // The decimal convention is settled over the whole column, as the
    // unit split does: `1,200 kg` alone could be either.
    let texts: Vec<(Option<String>, String)> = (0..rows)
        .map(|r| match cell(r, spec.column) {
            CellValue::String(s) => match split_number(&s) {
                Some((head, tail)) => (Some(head.to_string()), tail.to_string()),
                None => (None, s.trim().to_string()),
            },
            _ => (None, String::new()),
        })
        .collect();
    let cores: Vec<Option<&str>> = texts.iter().map(|(h, _)| h.as_deref()).collect();
    let style = match infer_column(&cores) {
        NumberOutcome::Promote(s) => Some(s),
        _ => None,
    };
    let mut row_units: HashMap<String, Option<&'static Unit>> = HashMap::new();
    let mut out = Outcome::default();
    let mut values = Vec::with_capacity(rows);
    for (r, (head, tail)) in texts.iter().enumerate() {
        let number = match cell(r, spec.column) {
            CellValue::Null => None,
            CellValue::String(s) if s.trim().is_empty() => None,
            CellValue::Int(i) => Some(Some(i as f64)),
            CellValue::Float(f) => Some(Some(f)),
            CellValue::String(_) => Some(
                head.as_deref()
                    .and_then(|h| crate::data::units::number(h, style)),
            ),
            other => Some(other.to_string().trim().parse::<f64>().ok()),
        };
        let Some(number) = number else {
            values.push(CellValue::Null);
            continue;
        };
        // The cell's own unit wins; otherwise the one chosen for it.
        let unit = if !tail.is_empty() {
            read_unit(tail)
        } else {
            match spec.from {
                FromUnit::Fixed(u) => Some(u),
                FromUnit::Column(c) => {
                    let text = cell(r, c).to_string();
                    *row_units.entry(text).or_insert_with_key(|t| read_unit(t))
                }
                FromUnit::InCells => None,
            }
        };
        match (number, unit) {
            (Some(n), Some(u)) if u.quantity == spec.to.quantity => {
                out.converted += 1;
                values.push(CellValue::Float(convert(n, u, spec.to)));
            }
            (Some(_), Some(_)) => {
                out.other_quantity += 1;
                values.push(CellValue::Null);
            }
            _ => {
                out.unreadable += 1;
                values.push(CellValue::Null);
            }
        }
    }
    Ok((values, out))
}

/// A conversion asked for by names, as the command line, MCP and recipes
/// give it: the column, the target unit, and the unit of the values (one
/// unit, or a column naming it per row, or neither when the cells name it).
/// Units may be written any way [`read_unit`] reads.
pub fn resolve(
    table: &DataTable,
    column: &str,
    to: &str,
    from: Option<&str>,
    unit_column: Option<&str>,
) -> anyhow::Result<ConvertSpec> {
    let unit = |text: &str| read_unit(text).ok_or_else(|| anyhow::anyhow!("unknown unit `{text}`"));
    let from = match (from, unit_column) {
        (Some(_), Some(_)) => {
            anyhow::bail!("give the unit of the values or a column naming it, not both")
        }
        (Some(u), None) => FromUnit::Fixed(unit(u)?),
        (None, Some(c)) => FromUnit::Column(table.column_index(c)?),
        (None, None) => FromUnit::InCells,
    };
    Ok(ConvertSpec {
        column: table.column_index(column)?,
        from,
        to: unit(to)?,
    })
}

/// The new column's name: `<column>_<unit id>`, numbered when taken.
pub fn column_name(table: &DataTable, spec: &ConvertSpec) -> String {
    let wanted = format!("{}_{}", table.columns[spec.column].name, spec.to.id);
    crate::data::unique_name(&wanted, |n| table.columns.iter().any(|c| c.name == n))
}

/// Add the converted column right after the source, through undoable
/// writes; the caller folds the undo entries.
pub fn add_converted_column(
    table: &mut DataTable,
    spec: &ConvertSpec,
) -> Result<Outcome, ConvertError> {
    let (values, mut out) = convert_values(table, spec)?;
    out.name = column_name(table, spec);
    let at = spec.column + 1;
    table.insert_column(at, out.name.clone(), "Float64".to_string());
    for (r, v) in values.into_iter().enumerate() {
        if !matches!(v, CellValue::Null) {
            table.set(r, at, v);
        }
    }
    Ok(out)
}

/// A one-line account of a conversion, for the status bar and stderr.
pub fn summary(out: &Outcome) -> String {
    let mut msg = crate::i18n::t("unitconv.done")
        .replace("{name}", &out.name)
        .replace("{n}", &out.converted.to_string());
    if out.unreadable > 0 {
        msg = format!(
            "{msg} {}",
            crate::i18n::t("unitconv.unreadable").replace("{n}", &out.unreadable.to_string())
        );
    }
    if out.other_quantity > 0 {
        msg = format!(
            "{msg} {}",
            crate::i18n::t("unitconv.other_quantity")
                .replace("{n}", &out.other_quantity.to_string())
        );
    }
    msg
}

#[cfg(test)]
#[path = "unit_convert_tests.rs"]
mod tests;
