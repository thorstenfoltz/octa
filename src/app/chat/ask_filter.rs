//! One-shot "turn this sentence into filters" request.
//!
//! Deliberately not the agent loop: no tools, one request and one reply (and
//! one correction of a reply that could not be used), so typing in the search
//! box can never turn into an autonomous session. The reply is parsed into ordinary filters the user can then edit
//! or delete by hand, which is what makes a wrong guess repairable rather
//! than mysterious.

use octa::data::ColumnInfo;
use octa::data::conditional_format::CondOp;
use octa::data::predicate_filter::PredicateFilter;

use super::ask::{Asker, column_lines};
use super::types::{ContentBlock, Message};

/// What the model asked for, resolved against the real columns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AskResult {
    /// Comparisons (`amount > 1000`).
    pub predicates: Vec<PredicateFilter>,
    /// Categorical constraints, as (column index, allowed values).
    pub values: Vec<(usize, Vec<String>)>,
    /// Optional sort: (column index, ascending).
    pub sort: Option<(usize, bool)>,
}

/// What the prompt says about the table.
pub struct AskFilterFacts {
    pub columns: Vec<ColumnInfo>,
    pub row_count: usize,
    /// Example values per column, empty while Settings sends none.
    pub samples: Vec<Vec<String>>,
    pub today: String,
}

/// The instruction sent as the system prompt. Short on purpose: one job, one
/// output shape. The question itself is the message that goes with it.
pub fn build_prompt(facts: &AskFilterFacts) -> String {
    let AskFilterFacts {
        columns,
        row_count,
        samples,
        today,
    } = facts;
    let cols = column_lines(columns, samples);
    format!(
        "You turn a question about a table into filters. Reply with JSON only, no prose.\n\
         \n\
         The table has {row_count} rows and these columns:\n{cols}\n\
         Today is {today}.\n\
         \n\
         Reply shape:\n\
         {{\"predicates\":[{{\"column\":\"NAME\",\"op\":\"OP\",\"value\":\"V\"}}],\n\
         \x20 \"values\":[{{\"column\":\"NAME\",\"allowed\":[\"A\",\"B\"]}}],\n\
         \x20 \"sort\":{{\"column\":\"NAME\",\"ascending\":true}}}}\n\
         \n\
         OP is one of: = != contains !contains > < >= <= empty !empty\n\
         Use \"predicates\" for comparisons, \"values\" for membership in a set.\n\
         Omit \"sort\" unless the question asks for an order.\n\
         Use only the column names listed above, spelled exactly as given."
    )
}

fn op_from_str(s: &str) -> Option<CondOp> {
    Some(match s.trim() {
        "=" | "==" | "eq" => CondOp::Eq,
        "!=" | "<>" | "ne" => CondOp::Ne,
        "contains" => CondOp::Contains,
        "!contains" | "not contains" => CondOp::NotContains,
        ">" | "gt" => CondOp::Gt,
        "<" | "lt" => CondOp::Lt,
        ">=" | "ge" => CondOp::Ge,
        "<=" | "le" => CondOp::Le,
        "empty" => CondOp::Empty,
        "!empty" | "not empty" => CondOp::NotEmpty,
        _ => return None,
    })
}

/// Pull the JSON object out of a reply that may be fenced or prefixed with
/// chat, then resolve every column name against the real schema.
///
/// Every failure is an error rather than a partial result: applying half of a
/// misunderstood sentence is worse than applying none of it.
pub fn parse_reply(reply: &str, columns: &[ColumnInfo]) -> Result<AskResult, String> {
    let start = reply
        .find('{')
        .ok_or_else(|| octa::i18n::t("errs.ask_no_json"))?;
    let end = reply
        .rfind('}')
        .ok_or_else(|| octa::i18n::t("errs.ask_no_json"))?;
    if end <= start {
        return Err(octa::i18n::t("errs.ask_no_json"));
    }
    let v: serde_json::Value = serde_json::from_str(&reply[start..=end])
        .map_err(|e| octa::i18n::t("errs.ask_bad_json").replace("{error}", &e.to_string()))?;

    let index_of = |name: &str| -> Result<usize, String> {
        columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| octa::i18n::t("errs.ask_bad_column").replace("{name}", name))
    };

    let mut out = AskResult::default();
    let empty = Vec::new();

    for p in v
        .get("predicates")
        .and_then(|x| x.as_array())
        .unwrap_or(&empty)
    {
        let name = p.get("column").and_then(|x| x.as_str()).unwrap_or_default();
        let op_str = p.get("op").and_then(|x| x.as_str()).unwrap_or_default();
        let op = op_from_str(op_str)
            .ok_or_else(|| octa::i18n::t("errs.ask_bad_op").replace("{op}", op_str))?;
        out.predicates.push(PredicateFilter {
            col: index_of(name)?,
            op,
            // Numbers arrive either quoted or bare depending on the model.
            value: match p.get("value") {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(other) if !other.is_null() => other.to_string(),
                _ => String::new(),
            },
            case_sensitive: false,
        });
    }

    for entry in v.get("values").and_then(|x| x.as_array()).unwrap_or(&empty) {
        let name = entry
            .get("column")
            .and_then(|x| x.as_str())
            .unwrap_or_default();
        let allowed: Vec<String> = entry
            .get("allowed")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        if allowed.is_empty() {
            continue;
        }
        out.values.push((index_of(name)?, allowed));
    }

    if let Some(sort) = v.get("sort").filter(|s| s.is_object()) {
        let name = sort
            .get("column")
            .and_then(|x| x.as_str())
            .unwrap_or_default();
        let ascending = sort
            .get("ascending")
            .and_then(|x| x.as_bool())
            .unwrap_or(true);
        out.sort = Some((index_of(name)?, ascending));
    }

    if out.predicates.is_empty() && out.values.is_empty() && out.sort.is_none() {
        return Err(octa::i18n::t("errs.ask_no_filter"));
    }
    Ok(out)
}

/// Ask for the filters, and once more when the reply could not be used: a
/// misspelt column or operator is the usual reason, and the model puts it
/// right when told.
pub fn ask(
    asker: &Asker,
    facts: &AskFilterFacts,
    question: &str,
    usage: &mut (u32, u32),
) -> Result<AskResult, String> {
    let system = build_prompt(facts);
    let mut messages = vec![Message::user_text(question)];
    let reply = asker.send(&system, &messages, usage)?;
    let first = parse_reply(&reply, &facts.columns);
    let Err(why) = &first else {
        return first;
    };
    messages.push(Message::assistant(vec![ContentBlock::text(reply)]));
    messages.push(Message::user_text(format!(
        "That could not be used: {why}\nReply again, with JSON only, in the shape asked for."
    )));
    asker
        .send(&system, &messages, usage)
        .and_then(|reply| parse_reply(&reply, &facts.columns))
        // What was wrong at first is what the user can act on.
        .or(first)
}

#[cfg(test)]
#[path = "ask_filter_tests.rs"]
mod tests;
