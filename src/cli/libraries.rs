//! `--list-libraries`, `--add-library`, `--remove-library`,
//! `--test-library`: manage the saved libraries without the Settings dialog.
//! Only `--test-library` connects; adding one checks its name and nothing
//! else.

use anyhow::{Result, anyhow, bail};

use octa::data::CellValue;
use octa::sql::library::{Library, LibrarySource, Subfolders};
use octa::ui::settings::AppSettings;

use super::OutputFormat;
use super::connections::{flag, opt, parse_spec, reject_unknown, required};
use super::output::write_table;

const KEYS: &[&str] = &[
    "name",
    "connection",
    "path",
    "catalog",
    "schema",
    "table",
    "key",
    "fetch_all",
    "subfolders",
];

/// `--list-libraries`: name, kind, what it maps, how a query writes it.
pub fn list(format: OutputFormat) -> Result<()> {
    let settings = AppSettings::load();
    let text = |s: &str| CellValue::String(s.to_string());
    let rows = octa::sql::library::env::listing(&settings)
        .into_iter()
        .map(|l| {
            vec![
                text(&l.name),
                text(l.kind),
                text(&l.source),
                l.write_as.as_deref().map_or(CellValue::Null, text),
                CellValue::Bool(l.fetch_all),
                text(l.subfolders),
                l.problem.as_deref().map_or(CellValue::Null, text),
            ]
        })
        .collect();
    write_table(
        &super::cloud::table(
            vec![
                ("name", "Utf8"),
                ("kind", "Utf8"),
                ("source", "Utf8"),
                ("write_as", "Utf8"),
                ("fetch_all", "Boolean"),
                ("subfolders", "Utf8"),
                ("problem", "Utf8"),
            ],
            rows,
        ),
        format,
    )
}

/// `--add-library SPEC`: add, or replace by name keeping the id (so its
/// cached tables stay its own).
pub fn add(spec: String) -> Result<()> {
    let spec = parse_spec(&spec)?;
    reject_unknown(&spec, KEYS)?;
    let name = required(&spec, "name")?;
    let mut settings = AppSettings::load();
    let source = match (opt(&spec, "connection"), opt(&spec, "path")) {
        (Some(_), Some(_)) => bail!("give `connection=` or `path=`, not both"),
        (None, None) => {
            bail!("`connection=` (a saved connection) or `path=` (a file or folder) is required")
        }
        (None, Some(path)) => {
            for k in ["catalog", "schema", "key"] {
                if spec.contains_key(k) {
                    bail!("`{k}=` belongs to a connection, not to `path=`");
                }
            }
            LibrarySource::Local {
                path: octa::ssh::expand_home(&path),
                table: opt(&spec, "table"),
            }
        }
        (Some(conn), None) => {
            use octa::ui::settings::named::{Named, describe_ambiguous, find_named};
            let db = match find_named(&settings.db_connections, &conn) {
                Named::Found(c) => Some(c),
                Named::Missing => None,
                Named::Ambiguous(f) => {
                    bail!("{}", describe_ambiguous("database connection", &conn, &f))
                }
            };
            let cloud = match find_named(&settings.cloud_connections, &conn) {
                Named::Found(c) => Some(c),
                Named::Missing => None,
                Named::Ambiguous(f) => {
                    bail!("{}", describe_ambiguous("cloud connection", &conn, &f))
                }
            };
            match (db, cloud, opt(&spec, "key")) {
                (_, Some(c), Some(key)) => LibrarySource::Cloud {
                    connection: c.id.clone(),
                    key,
                },
                (Some(d), _, None) => LibrarySource::Db {
                    connection: d.id.clone(),
                    catalog: opt(&spec, "catalog"),
                    schema: opt(&spec, "schema"),
                    table: opt(&spec, "table"),
                },
                (None, Some(c), None) => LibrarySource::Cloud {
                    connection: c.id.clone(),
                    key: String::new(),
                },
                (Some(_), None, Some(_)) => bail!("`key=` belongs to a cloud connection"),
                (None, None, _) => {
                    bail!("no saved connection called `{conn}` (try --list-connections)")
                }
            }
        }
    };
    let id = settings
        .libraries
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(&name))
        .map(|l| l.id.clone());
    let mut lib = Library::new(name.clone(), source);
    if let Some(id) = id {
        lib.id = id;
    }
    lib.fetch_all = flag(&spec, "fetch_all", false)?;
    if let Some(word) = opt(&spec, "subfolders") {
        lib.subfolders = Subfolders::parse(&word).ok_or_else(|| {
            let words: Vec<&str> = Subfolders::ALL.iter().map(|m| m.id()).collect();
            anyhow!("`subfolders={word}` is not one of {}", words.join(", "))
        })?;
    }
    octa::sql::library::check_name(&lib.name, &lib.id, &settings.libraries)
        .map_err(|p| anyhow!(octa::i18n::t_english(p.key())))?;
    let probe = octa::sql::library::LibraryEnv::for_library(&settings, &lib, false);
    if probe.shape(&lib).is_none() {
        bail!(octa::i18n::t_english("library.cannot_be_written"));
    }
    match settings.libraries.iter_mut().find(|l| l.id == lib.id) {
        Some(old) => *old = lib.clone(),
        None => settings.libraries.push(lib.clone()),
    }
    let path = settings.save_result().map_err(|e| anyhow!(e))?;
    let shape = probe.shape(&lib).expect("checked above");
    eprintln!(
        "library `{}`, written as {}\nsaved to {}",
        lib.name,
        lib.example(shape, "<schema>", "<table>"),
        path.display()
    );
    Ok(())
}

/// `--remove-library NAME`.
pub fn remove(name: String) -> Result<()> {
    let mut settings = AppSettings::load();
    let Some(i) = settings
        .libraries
        .iter()
        .position(|l| l.name.eq_ignore_ascii_case(&name) || l.id == name)
    else {
        bail!("no library called `{name}` (try --list-libraries)");
    };
    let lib = settings.libraries.remove(i);
    octa::sql::library::cache::LibraryCache::global().forget_library(&lib.id);
    let path = settings.save_result().map_err(|e| anyhow!(e))?;
    eprintln!(
        "removed library `{}`\nsaved to {}",
        lib.name,
        path.display()
    );
    Ok(())
}

/// `--test-library NAME`: reach it and say what is there. Exits 1 when it
/// cannot be reached.
pub fn test(name: String) -> Result<()> {
    let settings = AppSettings::load();
    let lib = settings
        .libraries
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(&name) || l.id == name)
        .ok_or_else(|| anyhow!("no library called `{name}` (try --list-libraries)"))?;
    let env = octa::sql::library::LibraryEnv::for_library(&settings, lib, false);
    let reached = octa::sql::library::reach::reach(lib, &env)?;
    println!("{}", reached.message(&lib.name, true));
    Ok(())
}
