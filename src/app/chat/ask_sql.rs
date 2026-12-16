//! One-shot "turn this sentence into a query" request for the SQL panel.
//!
//! Deliberately not the agent loop: no tools, one request and one reply, plus
//! one correction when DuckDB would not accept the query, so a text box in a
//! panel can never become an autonomous session. The answer lands in the
//! editor and is never run, and the parser refuses anything that is not a
//! single reading statement, so a plain-language box cannot hand back a
//! DELETE to fire off by reflex.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use octa::data::ColumnInfo;
use octa::db::QueryLanguage;
use octa::db::relationships::{ColumnRow, ForeignKey};

use super::ask::{Asker, column_lines};
use super::types::{ContentBlock, Message};

/// Token budget for the joinable-tables block, not a correctness limit: the
/// model writes better SQL for knowing its neighbours, but a wide warehouse
/// schema repeated on every question would undo the diet the chat panel is on.
const MAX_RELATED_TABLES: usize = 8;
const MAX_RELATED_COLUMNS: usize = 40;

/// What the server says `table` can be joined to, one hop out, as prompt text.
///
/// Declared foreign keys only, straight from [`octa::db::relationships::scan`],
/// so this costs the two catalog queries that module already runs and reads no
/// table data. Empty when nothing declares a key, which is the normal case on
/// Redshift, Snowflake, Databricks and BigQuery. That is the whole safety
/// story: no keys, no block, and the prompt is the one that shipped before.
///
/// `table` and the labels are `schema.table`, which is how `scan` spells them
/// and how the query must spell them.
pub fn related_tables_block(table: &str, columns: &[ColumnRow], fks: &[ForeignKey]) -> String {
    // Neighbour -> the conditions that reach it. Sorted, so the same schema
    // always produces the same prompt: a stable prefix is what lets a provider
    // cache it, and what makes the tests readable.
    let mut joins: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for fk in fks {
        let (child, parent) = (fk.child(), fk.parent());
        let cond = format!(
            "{}.{} = {}.{}",
            child, fk.child_column, parent, fk.parent_column
        );
        if child == table {
            joins.entry(parent).or_default().push(cond);
        } else if parent == table {
            joins.entry(child).or_default().push(cond);
        }
    }
    if joins.is_empty() {
        return String::new();
    }

    let kept: Vec<String> = joins.keys().take(MAX_RELATED_TABLES).cloned().collect();
    let omitted = joins.len() - kept.len();

    // Columns for the kept neighbours only. `columns` covers the whole schema,
    // so this walks it once rather than once per neighbour.
    let mut cols: HashMap<&str, Vec<&str>> =
        kept.iter().map(|l| (l.as_str(), Vec::new())).collect();
    for (schema, tbl, col) in columns {
        if let Some(v) = cols.get_mut(format!("{schema}.{tbl}").as_str()) {
            v.push(col.as_str());
        }
    }

    let mut out = format!(
        "Tables the database declares as joinable to {table}, with the key each \
         join uses:\n"
    );
    for label in &kept {
        if label == table {
            // A table whose foreign key points at itself. Its columns are
            // already listed above, so only the condition is news.
            out.push_str(&format!("{label} (this table, joined to itself)\n"));
        } else {
            let all = cols.get(label.as_str()).map(Vec::as_slice).unwrap_or(&[]);
            if all.is_empty() {
                // A parent in a schema the scan did not cover: the key query
                // filters on the child's schema, the column query on its own,
                // so a cross-schema parent arrives without its columns. Say so
                // rather than print an empty list, which would read as "this
                // table has no columns" and invite invented ones.
                out.push_str(&format!("{label} (columns not read)\n"));
            } else {
                let shown = all
                    .iter()
                    .take(MAX_RELATED_COLUMNS)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ");
                let extra = all.len().saturating_sub(MAX_RELATED_COLUMNS);
                out.push_str(&format!("{label} columns: {shown}"));
                if extra > 0 {
                    out.push_str(&format!(" (+{extra} more)"));
                }
                out.push('\n');
            }
        }
        for cond in &joins[label] {
            out.push_str(&format!("  join: {cond}\n"));
        }
    }
    if omitted > 0 {
        out.push_str(&format!(
            "({omitted} further related tables are not listed.)\n"
        ));
    }
    out
}

/// Cap on tables described from the SQL workspace. Same budget reasoning as
/// [`MAX_RELATED_TABLES`]: enough to answer a real question, not a whole
/// warehouse catalogue resent on every keystroke.
pub const MAX_WORKSPACE_TABLES: usize = 12;

/// What the local DuckDB workspace can query besides the active tab, as prompt
/// text: registered tables and the tables inside every ATTACHed database, each
/// with its columns.
///
/// Without this the prompt hardcoded "refer to the table only as data", so a
/// question spanning an attached server could not be answered at all - and the
/// tab that is *only* a server target has no `data` to refer to. Empty when the
/// workspace holds nothing but the active tab, which restores the old prompt.
pub fn workspace_block(tables: &[(String, Vec<(String, String)>)]) -> String {
    listed_block("The SQL workspace can also query these tables:\n", tables)
}

/// The MongoDB collections a question names, each as the query spells it
/// (`db.orders`) with its top-level fields; for [`AskSqlFacts::workspace`].
pub fn collections_block(collections: &[(String, Vec<(String, String)>)]) -> String {
    listed_block("These collections can be queried:\n", collections)
}

fn listed_block(heading: &str, tables: &[(String, Vec<(String, String)>)]) -> String {
    if tables.is_empty() {
        return String::new();
    }
    let mut out = String::from(heading);
    for (name, cols) in tables.iter().take(MAX_WORKSPACE_TABLES) {
        out.push_str(&format!("- {name}\n"));
        for (col, ty) in cols.iter().take(MAX_RELATED_COLUMNS) {
            out.push_str(&format!("  - {col} ({ty})\n"));
        }
        if cols.len() > MAX_RELATED_COLUMNS {
            out.push_str(&format!(
                "  - ... and {} more columns\n",
                cols.len() - MAX_RELATED_COLUMNS
            ));
        }
    }
    if tables.len() > MAX_WORKSPACE_TABLES {
        out.push_str(&format!(
            "- ... and {} more tables (not described)\n",
            tables.len() - MAX_WORKSPACE_TABLES
        ));
    }
    out
}

/// Whether `question` names table `label` (`table`, `schema.table` or longer):
/// its last part, as a whole word in any case, so a table called `s` is not named
/// by every question containing the letter.
///
/// With no table open this is the only way a table gets chosen.
// ponytail: a table called like an everyday word ("rows") counts as named by a
// question using that word; a picker of tables would settle it if that bites.
pub fn names_table(question: &str, label: &str) -> bool {
    let table = label.rsplit('.').next().unwrap_or(label).to_lowercase();
    question
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| word.to_lowercase() == table)
}

/// The tables of a live server that `question` names, as prompt text, for a tab
/// that has no table of its own there.
///
/// Each gets its columns, and declared keys between them become `join:` lines.
/// The others are left out on purpose: told about them, and that it may use only
/// those, a model picks one for a question about none. So this is empty when the
/// question names no table, and [`build_prompt`] then asks for placeholder names.
/// Meant for [`AskSqlFacts::workspace`]. Names are `catalog.schema.table` on the
/// three-level engines, which is how the query has to spell them.
pub fn server_tables_block(
    catalog: Option<&str>,
    columns: &[ColumnRow],
    fks: &[ForeignKey],
    question: &str,
) -> String {
    let prefix = catalog
        .filter(|c| !c.is_empty())
        .map(|c| format!("{c}."))
        .unwrap_or_default();
    let mut order: Vec<String> = Vec::new();
    let mut cols: HashMap<String, Vec<&str>> = HashMap::new();
    for (s, t, c) in columns.iter().filter(|(_, t, _)| names_table(question, t)) {
        let label = format!("{s}.{t}");
        cols.entry(label.clone())
            .or_insert_with(|| {
                order.push(label.clone());
                Vec::new()
            })
            .push(c.as_str());
    }
    if order.is_empty() {
        return String::new();
    }

    let mut out = String::from("The question names these tables of the database:\n");
    for label in order.iter().take(MAX_WORKSPACE_TABLES) {
        out.push_str(&format!("- {prefix}{label}\n"));
        let all = &cols[label];
        for c in all.iter().take(MAX_RELATED_COLUMNS) {
            out.push_str(&format!("  - {c}\n"));
        }
        if all.len() > MAX_RELATED_COLUMNS {
            out.push_str(&format!(
                "  - ... and {} more columns\n",
                all.len() - MAX_RELATED_COLUMNS
            ));
        }
    }
    if order.len() > MAX_WORKSPACE_TABLES {
        out.push_str(&format!(
            "- ... and {} more tables (not described)\n",
            order.len() - MAX_WORKSPACE_TABLES
        ));
    }

    let listed: std::collections::HashSet<&str> = order
        .iter()
        .take(MAX_WORKSPACE_TABLES)
        .map(String::as_str)
        .collect();
    let joins: Vec<String> = fks
        .iter()
        .filter(|f| listed.contains(f.child().as_str()) && listed.contains(f.parent().as_str()))
        .map(|f| {
            format!(
                "  join: {prefix}{}.{} = {prefix}{}.{}\n",
                f.child(),
                f.child_column,
                f.parent(),
                f.parent_column
            )
        })
        .collect();
    if !joins.is_empty() {
        out.push_str("Declared foreign keys:\n");
        out.extend(joins);
    }
    out
}

/// Everything the prompt says about the data, gathered on the UI thread and
/// moved to the worker.
///
/// A struct rather than six more parameters: `build_prompt` was already at the
/// argument count where `clippy::too_many_arguments` fires, and the no-`#[allow]`
/// rule means the escape hatch is not available.
#[derive(Default)]
pub struct AskSqlFacts {
    /// How the active table must be spelled: `data` locally, `schema.table`
    /// against a server.
    pub table_name: String,
    pub dialect: String,
    pub columns: Vec<ColumnInfo>,
    /// Rows in the whole table. `None` when only a page is loaded, which is
    /// the normal case for a live database tab - a page size stated as a table
    /// size is worse than saying nothing.
    pub row_count: Option<usize>,
    /// [`related_tables_block`] output (server mode, declared foreign keys).
    pub related: String,
    /// [`workspace_block`] output (local mode, registered + attached tables).
    pub workspace: String,
    /// Example values per column of the active table, empty while Settings
    /// sends none.
    pub samples: Vec<Vec<String>>,
    /// What the SQL editor holds, so a question can be about that query.
    pub editor: String,
    /// The question asked before this one, when its answer is in the editor.
    pub previous: Option<String>,
    pub today: String,
    /// What the query is written in: SQL, or MongoDB's shell language for a
    /// MongoDB target.
    pub language: QueryLanguage,
}

/// How much of the editor goes along. A query is short; a dump pasted into
/// the editor is not worth its tokens.
const MAX_EDITOR_CHARS: usize = 20_000;

impl AskSqlFacts {
    /// Nothing to describe: the query is written from the question alone.
    pub fn no_schema(&self) -> bool {
        self.columns.is_empty()
            && self.related.trim().is_empty()
            && self.workspace.trim().is_empty()
    }
}

/// The instruction sent as the system prompt. Short on purpose: one job, one
/// output shape. The question itself is the message that goes with it.
pub fn build_prompt(facts: &AskSqlFacts) -> String {
    if facts.language == QueryLanguage::MongoShell {
        return mongo_prompt(facts);
    }
    let AskSqlFacts {
        table_name,
        dialect,
        columns,
        row_count,
        related,
        workspace,
        samples,
        editor,
        previous,
        today,
        language: _,
    } = facts;

    let table_block = if columns.is_empty() {
        String::new()
    } else {
        let size = match row_count {
            Some(n) => format!(", has {n} rows,"),
            None => String::new(),
        };
        format!(
            "The table is named {table_name}{size} and has these columns:\n{}\n",
            column_lines(columns, samples)
        )
    };

    // Two different jobs. Alone, the model must not invent a second table.
    // With neighbours it may join, but only on keys the server declared, and
    // it has to be told that a join changes what an aggregate counts: joining
    // one row to its many children and then summing a column of the one is
    // the classic way to report a number that is silently several times too
    // big. The workspace block replaces the rule outright: a tab opened solely
    // to attach a server has no table of its own, and telling the model to
    // name one that is not registered produces SQL that cannot run.
    let table_rules = if facts.no_schema() {
        "- No table is open, so no table or column names are known. When the request is \
         about existing data, use short, clear placeholder names (orders, customer_id, \
         amount) the user will replace.\n"
            .to_string()
    } else {
        let names = if !workspace.trim().is_empty() {
            "- Use only the table names listed above, spelled exactly as given, \
             qualification included.\n"
                .to_string()
        } else if related.trim().is_empty() {
            format!("- Refer to the table only as {table_name}.\n")
        } else {
            format!(
                "- Refer to {table_name} and the tables above only by those exact names.\n\
                 - Join only on a listed key pair. Never invent a join condition.\n\
                 - Query {table_name} alone unless the question needs a joined table.\n\
                 - A join can multiply rows, so do not aggregate a column of {table_name} \
                 after joining a table that has several rows per row of it. Aggregate \
                 first, or count distinct.\n"
            )
        };
        format!(
            "- For data in the tables above, use only the column names listed there, \
             spelled exactly as given. Do not invent tables or columns.\n{names}"
        )
    };

    let editor_block = editor_block(editor, previous.as_deref(), "sql");
    let related = blank_or_block(related);
    let workspace = blank_or_block(workspace);
    let today_line = today_line(today);

    format!(
        "You turn a request into one SQL query.\n\
         \n\
         The SQL dialect is {dialect}. {today_line}{table_block}{related}{workspace}{editor_block}\n\
         Reply with the query alone, inside a ```sql block. No explanation.\n\
         \n\
         Rules:\n\
         - One statement that reads: SELECT, WITH or VALUES. Never INSERT, UPDATE, DELETE, \
         MERGE, DROP, CREATE or ALTER.\n\
         - UNION ALL, common table expressions, subqueries and window functions are all \
         part of one statement. Use them where they help.\n\
         - When the request asks for data of its own (numbers, made-up records, a list of dates) \
         build it in the query with VALUES, UNION ALL or generate_series, name its columns \
         after the request and leave every table out.\n\
         {table_rules}"
    )
}

/// [`build_prompt`] for a MongoDB target: the same facts, asked for one read
/// in the shell's language, which Octa reads itself and never runs as
/// JavaScript.
fn mongo_prompt(facts: &AskSqlFacts) -> String {
    let AskSqlFacts {
        table_name,
        columns,
        samples,
        workspace,
        editor,
        previous,
        today,
        ..
    } = facts;
    let fields = if columns.is_empty() {
        String::new()
    } else {
        format!(
            "The collection is {table_name} and its documents have these top-level fields:\n{}\n",
            column_lines(columns, samples)
        )
    };
    let names = if facts.no_schema() {
        "- No collection is open, so no names are known. When the request is about \
         existing data, use short, clear placeholder names (db.orders, customer_id, \
         amount) the user will replace.\n"
            .to_string()
    } else if columns.is_empty() {
        "- Use only the collections listed above, spelled exactly as given, and only \
         their listed fields. Do not invent collections or fields.\n"
            .to_string()
    } else {
        format!(
            "- Refer to the collection only as {table_name}, and use only the fields \
             listed above, spelled exactly as given. Reach into nested documents with \
             dotted paths.\n"
        )
    };
    format!(
        "You turn a request into one MongoDB query, written as in mongosh.\n\
         \n\
         {}{fields}{}{}\n\
         Reply with the query alone, inside a ```javascript block. No explanation.\n\
         \n\
         Rules:\n\
         - One query that reads: find, findOne, aggregate, countDocuments, \
         estimatedDocumentCount or distinct on one collection, with sort, skip, limit \
         and projection after find. Never a method that writes, and no $out or $merge \
         stage.\n\
         - The query alone, no JavaScript around it: no variables, functions, loops or \
         second statement.\n\
         - Group, count, join with $lookup and reshape with an aggregate pipeline.\n\
         - Write values as mongosh does: ObjectId(\"...\"), ISODate(\"...\"), \
         NumberDecimal(\"...\"), /pattern/i.\n\
         {names}",
        today_line(today),
        blank_or_block(workspace),
        editor_block(editor, previous.as_deref(), "javascript"),
    )
}

/// What the editor holds, for a request about that query; nothing when it is
/// empty or too long to be worth its tokens.
fn editor_block(editor: &str, previous: Option<&str>, fence: &str) -> String {
    if editor.trim().is_empty() || editor.chars().count() > MAX_EDITOR_CHARS {
        return String::new();
    }
    let mut block = format!(
        "\nThe editor holds this now:\n```{fence}\n{}\n```\n\
         When the request is about that query, write the whole changed query. \
         Otherwise ignore it.\n",
        editor.trim()
    );
    if let Some(q) = previous {
        block.push_str(&format!("It answered the question \"{q}\".\n"));
    }
    block
}

fn today_line(today: &str) -> String {
    if today.is_empty() {
        String::new()
    } else {
        format!("Today is {today}.\n")
    }
}

fn blank_or_block(block: &str) -> String {
    if block.trim().is_empty() {
        String::new()
    } else {
        format!("\n{block}")
    }
}

/// `sql` with the insides of strings, quoted names and comments blanked, so
/// what is left is the statement's own words. `''` inside a string stays
/// inside it.
fn bare_words(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '`' => {
                out.push(c);
                while let Some(inner) = chars.next() {
                    if inner == c {
                        if chars.peek() == Some(&c) {
                            chars.next();
                            continue;
                        }
                        break;
                    }
                }
                out.push(c);
            }
            '-' if chars.peek() == Some(&'-') => {
                for inner in chars.by_ref() {
                    if inner == '\n' {
                        break;
                    }
                }
                out.push('\n');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for inner in chars.by_ref() {
                    if last == '*' && inner == '/' {
                        break;
                    }
                    last = inner;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// A statement that writes, wherever in the query it stands: a WITH can end in
/// a DELETE, and Postgres lets one stand inside it.
static WRITES: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)\b(insert\s+into|delete\s+from|merge\s+into|update\s+\S+\s+set|truncate\s+table)\b",
    )
    .expect("a fixed pattern")
});

/// Check that `sql` is one statement and reads only. Handed back trimmed.
fn accept(sql: &str) -> Result<String, String> {
    let sql = sql.trim();
    let words = bare_words(sql);
    if words
        .trim_end_matches(|c: char| c == ';' || c.is_whitespace())
        .contains(';')
    {
        return Err(octa::i18n::t("errs.ask_many_statements"));
    }
    let verb = octa::sql::first_keyword(sql);
    if !reads(&verb) {
        return Err(octa::i18n::t("errs.ask_not_select").replace("{verb}", &verb));
    }
    if let Some(write) = WRITES.find(&words) {
        let verb = write.as_str().split_whitespace().next().unwrap_or_default();
        return Err(
            octa::i18n::t("errs.ask_not_select").replace("{verb}", &verb.to_ascii_uppercase())
        );
    }
    Ok(sql.to_string())
}

/// The words a reading statement starts with. DuckDB takes FROM first.
fn reads(verb: &str) -> bool {
    matches!(verb, "SELECT" | "WITH" | "VALUES" | "FROM")
}

/// The contents of every fenced block in `reply`, in order. A block the model
/// never closed runs to the end.
fn fenced_blocks(reply: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<(&str, String)> = None;
    for line in reply.lines() {
        let trimmed = line.trim_start();
        match open.as_mut() {
            None => {
                let fence = ["```", "~~~"].into_iter().find(|f| trimmed.starts_with(f));
                if let Some(fence) = fence {
                    open = Some((fence, String::new()));
                }
            }
            Some((fence, text)) => {
                if trimmed.trim_end().starts_with(*fence) {
                    blocks.push(std::mem::take(text));
                    open = None;
                } else {
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
    }
    if let Some((_, text)) = open {
        blocks.push(text);
    }
    blocks
}

/// The `sql` field of a JSON object in `text`, which is how the prompt asked
/// for the query until November 2026 and what models still fall back to.
fn json_query(text: &str) -> Option<String> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let v: serde_json::Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    Some(v.get("sql")?.as_str()?.trim().to_string()).filter(|sql| !sql.is_empty())
}

/// Find the query in a reply: in a code block, as JSON, or as the whole reply,
/// and check that it is one reading statement.
///
/// Every failure is an error rather than a partial result: inserting half of
/// a misunderstood sentence into the user's editor is worse than inserting
/// nothing. The error for a reply without any query carries what the model
/// said in its place.
pub fn parse_reply(reply: &str) -> Result<String, String> {
    for text in &fenced_blocks(reply) {
        if let Some(sql) = json_query(text) {
            return accept(&sql);
        }
        if reads(&octa::sql::first_keyword(text)) || octa::sql::is_mutation(text) {
            return accept(text);
        }
    }
    if let Some(sql) = json_query(reply) {
        return accept(&sql);
    }
    // A bare query. "With" and "From" start English sentences too.
    let bare = match octa::sql::first_keyword(reply).as_str() {
        "SELECT" | "VALUES" => true,
        "WITH" => {
            let words = bare_words(reply).to_lowercase();
            words.contains('(') && words.contains("select")
        }
        _ => false,
    };
    if bare {
        return accept(reply);
    }
    Err(no_query(reply))
}

/// The query in a reply about a MongoDB target: the first code block that is
/// one, else the whole reply when it is one. Whether Octa can run it is the
/// check's question, which goes back to the model.
pub fn parse_mongo_reply(reply: &str) -> Result<String, String> {
    let is_query = |t: &str| {
        let t = t.trim_start();
        t.starts_with("db.") || t.starts_with("db[")
    };
    fenced_blocks(reply)
        .into_iter()
        .find(|t| is_query(t))
        .or_else(|| is_query(reply).then(|| reply.to_string()))
        .map(|q| q.trim().to_string())
        .ok_or_else(|| no_query(reply))
}

/// The error for a reply without a query, quoting what the model said.
fn no_query(reply: &str) -> String {
    let said: String = reply
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(300)
        .collect();
    if said.is_empty() {
        return octa::i18n::t("errs.ask_no_query");
    }
    octa::i18n::t("errs.ask_no_query_said").replace("{reply}", &said)
}

/// Insert `insert` into `text` at `byte_idx`, clamped to the end and to the
/// nearest character boundary, separating it from its neighbours with a
/// newline where one is not already there.
pub fn splice_at(text: &str, byte_idx: usize, insert: &str) -> String {
    let mut idx = byte_idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    let (before, after) = text.split_at(idx);
    let mut out = String::with_capacity(text.len() + insert.len() + 2);
    out.push_str(before);
    if !before.is_empty() && !before.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(insert);
    if !after.is_empty() && !after.starts_with('\n') {
        out.push('\n');
    }
    out.push_str(after);
    out
}

/// What came out of a question.
#[derive(Debug)]
pub struct Answer {
    pub sql: String,
    /// Why DuckDB would not accept it, when even the corrected query fails.
    pub complaint: Option<String>,
}

/// Ask for a query, and once more when `check` finds that it would not run.
/// The correction can only improve the answer: if it fails in any way, the
/// first query stands, with what is wrong with it.
pub fn ask(
    asker: &Asker,
    system: &str,
    question: &str,
    language: QueryLanguage,
    check: &dyn Fn(&str) -> Result<(), String>,
    usage: &mut (u32, u32),
) -> Result<Answer, String> {
    let parse_reply = match language {
        QueryLanguage::Sql => parse_reply,
        QueryLanguage::MongoShell => parse_mongo_reply,
    };
    let mut messages = vec![Message::user_text(question)];
    let reply = asker.send(system, &messages, usage)?;
    let sql = parse_reply(&reply)?;
    let Err(complaint) = check(&sql) else {
        return Ok(Answer {
            sql,
            complaint: None,
        });
    };
    messages.push(Message::assistant(vec![ContentBlock::text(reply)]));
    messages.push(Message::user_text(format!(
        "The database refuses this query:\n{complaint}\n\
         Write the corrected query, in the same form."
    )));
    let corrected = asker
        .send(system, &messages, usage)
        .and_then(|reply| parse_reply(&reply));
    Ok(match corrected {
        Ok(sql) => Answer {
            complaint: check(&sql).err(),
            sql,
        },
        Err(_) => Answer {
            sql,
            complaint: Some(complaint),
        },
    })
}

#[cfg(test)]
#[path = "ask_sql_tests.rs"]
mod tests;
