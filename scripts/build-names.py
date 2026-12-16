"""Rebuild assets/cldr-names.tsv.gz: currency, country and unit names in
every language Octa speaks, from Unicode CLDR through Babel.

    source .venv/bin/activate && python scripts/build-names.py

One line per name: language, kind, code, name. Kinds: C currency, T
territory, U a unit's name (shown and read), D a unit's name that is only
shown (another unit of that language is called the same), R another form a
unit is read in (`kilogram` beside `kilograms`). Read by
src/data/reference/names.rs; unit codes are the ids in
src/data/unit_convert.rs.
"""

import gzip
import pathlib

from babel import Locale
from babel.units import get_unit_name

ROOT = pathlib.Path(__file__).resolve().parent.parent
BABEL = {"pt-br": "pt_BR", "pt-pt": "pt_PT", "sr-cyrl": "sr_Cyrl", "zh-hans": "zh_Hans", "zh-hant": "zh_Hant"}
# Octa's English is British: metres, litres, and a pint is an imperial pint.
# American spellings are read too, unless one names another unit there.
ENGLISH = ["en_GB", "en_US"]

# Octa's unit id -> CLDR's. Units CLDR has no name for (KiB, MJ, Wh, MWh,
# ft/s) keep the English name from unit_convert.rs in every language.
UNITS = {
    "mm": "length-millimeter", "cm": "length-centimeter", "m": "length-meter",
    "km": "length-kilometer", "in": "length-inch", "ft": "length-foot",
    "yd": "length-yard", "mi": "length-mile", "nmi": "length-nautical-mile",
    "cm2": "area-square-centimeter", "m2": "area-square-meter", "ha": "area-hectare",
    "km2": "area-square-kilometer", "in2": "area-square-inch", "ft2": "area-square-foot",
    "yd2": "area-square-yard", "acre": "area-acre", "mi2": "area-square-mile",
    "ml": "volume-milliliter", "cl": "volume-centiliter", "dl": "volume-deciliter",
    "l": "volume-liter", "hl": "volume-hectoliter", "cm3": "volume-cubic-centimeter",
    "m3": "volume-cubic-meter", "in3": "volume-cubic-inch", "ft3": "volume-cubic-foot",
    "fl_oz": "volume-fluid-ounce", "fl_oz_imp": "volume-fluid-ounce-imperial",
    "pt": "volume-pint", "pt_imp": "volume-pint-imperial", "qt": "volume-quart",
    "gal": "volume-gallon", "gal_imp": "volume-gallon-imperial",
    "mg": "mass-milligram", "g": "mass-gram", "kg": "mass-kilogram", "t": "mass-tonne",
    "oz": "mass-ounce", "lb": "mass-pound", "st": "mass-stone",
    "c": "temperature-celsius", "f": "temperature-fahrenheit", "k": "temperature-kelvin",
    "m_s": "speed-meter-per-second", "km_h": "speed-kilometer-per-hour",
    "mph": "speed-mile-per-hour", "kn": "speed-knot",
    "b": "digital-byte", "kb": "digital-kilobyte", "mb": "digital-megabyte",
    "gb": "digital-gigabyte", "tb": "digital-terabyte", "pb": "digital-petabyte",
    "j": "energy-joule", "kj": "energy-kilojoule", "kwh": "energy-kilowatt-hour",
    "cal": "energy-calorie", "kcal": "energy-kilocalorie", "btu": "energy-british-thermal-unit",
}
SPACES = "   "


def fold(name):
    return " ".join(name.casefold().split())


def unit_forms(loc):
    """(id, shown name, every form) for each unit CLDR names in `loc`."""
    out = []
    for uid, cldr in UNITS.items():
        try:
            shown = get_unit_name(cldr, length="long", locale=loc)
        except Exception:
            continue
        patterns = loc._data["unit_patterns"].get(cldr, {}).get("long", {})
        forms = {shown}
        for plural, pattern in patterns.items():
            if plural != "per" and "{0}" in pattern:
                forms.add(pattern.replace("{0}", "").strip(SPACES))
        out.append((uid, shown, {f for f in forms if f}))
    return out


def unit_lines(lang, locales):
    owner = {}  # folded form -> unit id, None once two units share it
    shown_by_id = {}
    first = True
    for loc in locales:
        for uid, shown, forms in unit_forms(Locale.parse(loc)):
            if first:
                shown_by_id[uid] = shown
            for form in forms:
                key = fold(form)
                if key not in owner:
                    owner[key] = uid
                elif owner[key] != uid and first:
                    owner[key] = None
        # Later locales (American English) only add forms nobody owns.
        first = False
    lines = []
    for uid, shown in shown_by_id.items():
        kind = "U" if owner.get(fold(shown)) == uid else "D"
        lines.append(f"{lang}\t{kind}\t{uid}\t{shown}")
    seen = {fold(s) for s in shown_by_id.values()}
    for key, uid in sorted(owner.items(), key=lambda kv: (str(kv[1]), kv[0])):
        if uid is not None and key not in seen:
            lines.append(f"{lang}\tR\t{uid}\t{key}")
    return lines


lines = []
for path in sorted((ROOT / "locales").glob("*.toml")):
    lang = path.stem
    loc = Locale.parse(BABEL.get(lang, lang))
    for code, name in sorted(loc.currencies.items()):
        if len(code) == 3 and code.isalpha():
            lines.append(f"{lang}\tC\t{code}\t{name}")
    for code, name in sorted(loc.territories.items()):
        if len(code) == 2 and code.isalpha():
            lines.append(f"{lang}\tT\t{code}\t{name}")
    lines.extend(unit_lines(lang, ENGLISH if lang == "en" else [BABEL.get(lang, lang)]))

out = ROOT / "assets" / "cldr-names.tsv.gz"
# mtime=0 so an unchanged rebuild is byte-identical.
with gzip.GzipFile(out, "wb", mtime=0) as f:
    f.write(("\n".join(lines) + "\n").encode())
print(f"{len(lines)} names -> {out} ({out.stat().st_size} bytes)")
