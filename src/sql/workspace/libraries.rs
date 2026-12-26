//! What a workspace knows about the libraries its queries used: each one's
//! state, its tables once listed, and the cached copies its views read
//! (held, so a copy is not deleted while a view still points at it).

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Result, anyhow};

use super::SqlWorkspace;
use crate::sql::engine::quote_ident;
use crate::sql::library::cache::CachedCopy;
use crate::sql::library::{Library, LibraryEnv, LibraryLanded, LibraryState, Member, Prepare};

/// One library as this workspace has it.
#[derive(Debug, Clone)]
pub struct LibraryUse {
    pub state: LibraryState,
    /// Its tables, once a query listed them.
    pub members: Option<Vec<Member>>,
    /// Tables the row cap cut, with the rows kept.
    pub cut: Vec<(String, usize)>,
    /// How a query writes its tables.
    pub shape: Option<crate::sql::library::Shape>,
    /// The copies its views read, by view.
    held: BTreeMap<String, CachedCopy>,
    scanned: Vec<PathBuf>,
}

impl LibraryUse {
    /// The fetched copy behind `view` (as a query writes the table), for its
    /// age in the tree.
    pub fn copy_of(&self, view: &str) -> Option<&CachedCopy> {
        self.held.get(view)
    }

    /// Every fetched copy, by view.
    pub fn copies(&self) -> impl Iterator<Item = (&String, &CachedCopy)> {
        self.held.iter()
    }
}

impl SqlWorkspace {
    /// The libraries this workspace's queries used, by name.
    pub fn libraries(&self) -> &BTreeMap<String, LibraryUse> {
        &self.libraries
    }

    /// Make the libraries `query` names reachable, then run nothing: the
    /// CLI's, the MCP server's and the tests' way in (the GUI runs the same
    /// [`Prepare`] on its worker inside [`Self::run_job`]). Returns a note
    /// per library that failed or table that was cut, for the caller to
    /// show (the query itself then fails on a name DuckDB cannot find), and
    /// the statement to run in place of `query`.
    pub fn use_libraries(&mut self, env: LibraryEnv, query: &str) -> Result<LibrariesUsed> {
        let unchanged = |notes| LibrariesUsed {
            notes,
            query: query.to_string(),
            pushed: Vec::new(),
        };
        let Some(prepare) = Prepare::new(env, query) else {
            return Ok(unchanged(Vec::new()));
        };
        let prepared = {
            let conn = self
                .runner
                .lock()
                .map_err(|_| anyhow!("the SQL worker stopped"))?;
            // The answers the last query read are not read again.
            crate::sql::library::assign::drop_pushed(&conn, &std::mem::take(&mut self.pushed));
            prepare.run(&conn)?
        };
        let notes = notes(&prepared.landed);
        for l in &prepared.landed {
            for (table, rows) in &l.cut {
                crate::formats::partial_reads::note_cut(table, *rows);
            }
        }
        let pushed = pushed(&prepared.landed);
        self.note_libraries(prepared.landed);
        self.pushed = prepared.pushed;
        Ok(match prepared.query {
            Some(query) => LibrariesUsed {
                notes,
                query,
                pushed,
            },
            None => unchanged(notes),
        })
    }

    /// Drop answers of servers nothing reads any more (see
    /// [`super::RunDone::pushed`]). On the window's own connection, which
    /// sees the same tables and waits for no worker.
    pub fn drop_pushed(&self, tables: &[String]) {
        crate::sql::library::assign::drop_pushed(&self.conn, tables);
    }

    /// Take in what a [`Prepare`] did.
    pub fn note_libraries(&mut self, landed: Vec<LibraryLanded>) {
        for l in landed {
            let entry = self
                .libraries
                .entry(l.name.clone())
                .or_insert_with(|| LibraryUse {
                    state: LibraryState::Ready,
                    members: None,
                    cut: Vec::new(),
                    shape: l.shape,
                    held: BTreeMap::new(),
                    scanned: Vec::new(),
                });
            entry.state = l.state;
            entry.shape = l.shape;
            if l.members.is_some() {
                entry.members = l.members;
            }
            // A re-fetched table's new copy replaces the old one, which goes
            // once nothing else holds it.
            for (view, copy) in l.held {
                entry.held.insert(view, copy);
            }
            entry
                .cut
                .retain(|(t, _)| !l.cut.iter().any(|(c, _)| c == t));
            entry.cut.extend(l.cut);
            for p in l.scanned {
                if !entry.scanned.contains(&p) {
                    entry.scanned.push(p);
                }
            }
        }
        self.invalidate_attached_cache();
    }

    /// Take `lib` out of this workspace: it was changed or removed in
    /// Settings, or its Refresh was pressed. The next query that names it
    /// sets it up again.
    pub fn forget_library(&mut self, lib: &Library) {
        let hidden = crate::sql::library::assign::hidden_alias(lib);
        for catalog in [lib.name.as_str(), hidden.as_str()] {
            let _ = self.conn.execute_batch(&format!(
                "DETACH DATABASE IF EXISTS {}",
                quote_ident(catalog)
            ));
        }
        let _ = self
            .conn
            .execute_batch(&format!("DROP VIEW IF EXISTS {}", quote_ident(&lib.name)));
        self.libraries.remove(&lib.name);
        self.invalidate_attached_cache();
    }

    /// The workspace tree's Refresh on a fetched table (`view`, as a query
    /// writes it): its copy is let go of, here and in the shared cache, so
    /// the next query that names it fetches it again. The view stays and
    /// still reads the old file until then.
    pub fn refresh_library_table(&mut self, library: &str, view: &str) {
        let Some(usage) = self.libraries.get_mut(library) else {
            return;
        };
        if let Some(copy) = usage.held.get(view) {
            crate::sql::library::cache::LibraryCache::global().forget(&copy.key);
        }
    }

    /// Each known table of a library a query used, by the parts a query
    /// writes (library first).
    pub fn library_tables(&self) -> Vec<Vec<String>> {
        use crate::sql::library::Shape;
        let mut out = Vec::new();
        for (name, u) in &self.libraries {
            let (Some(members), Some(shape)) = (&u.members, u.shape) else {
                continue;
            };
            for m in members {
                out.push(match shape {
                    Shape::Bare => vec![name.clone()],
                    Shape::Two => vec![name.clone(), m.name.clone()],
                    Shape::Three => vec![
                        name.clone(),
                        m.schema.clone().unwrap_or_else(|| "main".into()),
                        m.name.clone(),
                    ],
                });
            }
        }
        out
    }

    /// Every file a library view reads: the cached copies and the local
    /// files scanned in place. A sealed workspace still allows exactly these.
    pub fn library_files(&self) -> Vec<PathBuf> {
        self.libraries
            .values()
            .flat_map(|u| {
                u.held
                    .values()
                    .map(|c| c.file.path.clone())
                    .chain(u.scanned.iter().cloned())
            })
            .collect()
    }
}

/// What [`SqlWorkspace::use_libraries`] did for a query.
#[derive(Debug)]
pub struct LibrariesUsed {
    /// A note per library that failed and per copy too large to keep.
    pub notes: Vec<String>,
    /// The statement to run: the query, or what DuckDB reads the servers'
    /// answers with when parts of it ran on their servers.
    pub query: String,
    /// The tables those parts grouped, as a query writes them.
    pub pushed: Vec<String>,
}

/// The tables of `landed` a SELECT grouped on their servers, as a query
/// writes them.
pub fn pushed(landed: &[LibraryLanded]) -> Vec<String> {
    landed.iter().flat_map(|l| l.pushed.clone()).collect()
}

/// One line per library that failed and per copy too large to keep. A
/// table the row cap cut is not here: `partial_reads` carries it, so the CLI
/// and MCP say it the way they say a cut file read.
pub fn notes(landed: &[LibraryLanded]) -> Vec<String> {
    let mut out = Vec::new();
    for l in landed {
        match &l.state {
            LibraryState::Ready => {}
            LibraryState::Failed(e) => out.push(
                crate::i18n::t_english("library.failed")
                    .replace("{name}", &l.name)
                    .replace("{error}", e),
            ),
            LibraryState::NeedsSignIn { .. } => out.push(
                crate::i18n::t_english("library.failed")
                    .replace("{name}", &l.name)
                    .replace("{error}", &crate::i18n::t_english("library.sign_in_first")),
            ),
        }
        for table in &l.not_kept {
            out.push(crate::i18n::t_english("library.not_kept").replace("{table}", table));
        }
        if l.skipped > 0 {
            out.push(
                crate::i18n::t_english("library.files_skipped")
                    .replace("{count}", &l.skipped.to_string())
                    .replace("{name}", &l.name),
            );
        }
        if l.lakes_left_out > 0 {
            out.push(
                crate::i18n::t_english("library.lakes_left_out")
                    .replace("{count}", &l.lakes_left_out.to_string())
                    .replace("{name}", &l.name),
            );
        }
    }
    out
}
