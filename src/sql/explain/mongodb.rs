//! MongoDB. A query in the shell's language is planned by the `explain`
//! command at `queryPlanner`, which runs nothing. A find, count or distinct
//! answers a tree of stages under `queryPlanner.winningPlan` (`inputStage`,
//! `inputStages`; the slot-based engine wraps it in `queryPlan`, a sharded
//! cluster in `shards`), an aggregation a list of `stages` whose first,
//! `$cursor`, holds that tree and whose others run on its output in order.
//! No stage carries a row estimate.

use anyhow::{Result, ensure};
use serde_json::Value;

use super::{Plan, PlanStep, StepKind};
use crate::db::DbConnector;

pub(crate) fn explain(conn: &mut dyn DbConnector, query: &str) -> Result<Plan> {
    let answer = conn.explain_json(query)?;
    Ok(Plan {
        steps: parse(&answer)?,
        server_text: serde_json::to_string_pretty(&answer).unwrap_or_default(),
        bytes_scanned: None,
    })
}

/// The steps of an `explain` answer, the step handing out the result first.
pub fn parse(answer: &Value) -> Result<Vec<PlanStep>> {
    let mut out = Vec::new();
    if let Some(stages) = answer["stages"].as_array() {
        // The last stage hands out the result, so it is the root.
        for (depth, stage) in stages.iter().rev().enumerate() {
            let Some((name, body)) = stage
                .as_object()
                .and_then(|o| o.iter().find(|(k, _)| k.starts_with('$')))
            else {
                continue;
            };
            if name == "$cursor" {
                walk(
                    winning(&body["queryPlanner"]["winningPlan"]),
                    depth,
                    &mut out,
                );
            } else {
                out.push(pipeline_step(name, body, depth));
            }
        }
    } else {
        walk(winning(&answer["queryPlanner"]["winningPlan"]), 0, &mut out);
    }
    ensure!(
        !out.is_empty(),
        "MongoDB returned a plan Octa could not read"
    );
    Ok(out)
}

/// The stage tree of a winning plan, out of the slot-based engine's wrapper.
fn winning(plan: &Value) -> &Value {
    plan.get("queryPlan").unwrap_or(plan)
}

fn walk(n: &Value, depth: usize, out: &mut Vec<PlanStep>) {
    let Some(name) = n["stage"].as_str() else {
        return;
    };
    let kind = kind_of(name, n);
    let fact = match kind {
        StepKind::ReadTable | StepKind::ReadIndex | StepKind::Filter => {
            n.get("filter").map(compact)
        }
        StepKind::Sort | StepKind::TopN => sort_keys(&n["sortPattern"]),
        StepKind::Limit => n["limitAmount"].as_u64().map(|l| l.to_string()),
        _ => None,
    };
    let table = match kind {
        StepKind::ReadTable | StepKind::ReadIndex => n["nss"].as_str(),
        StepKind::Join | StepKind::JoinHash | StepKind::JoinNestedLoop => {
            n["foreignCollection"].as_str()
        }
        _ => None,
    };
    out.push(PlanStep {
        depth,
        kind,
        server_name: name.to_string(),
        table: table.map(str::to_string),
        estimated_rows: None,
        detail: super::detail(
            n,
            &[
                "indexName",
                "keyPattern",
                "filter",
                "sortPattern",
                "limitAmount",
                "transformBy",
            ],
        ),
        fact,
    });
    let children = n["inputStage"]
        .is_object()
        .then_some(&n["inputStage"])
        .into_iter()
        .chain(n["inputStages"].as_array().into_iter().flatten())
        .chain(
            n["shards"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| winning(&s["winningPlan"])),
        );
    for c in children {
        walk(c, depth + 1, out);
    }
}

fn kind_of(name: &str, n: &Value) -> StepKind {
    match name {
        "COLLSCAN" => StepKind::ReadTable,
        "COUNT_SCAN" | "DISTINCT_SCAN" => StepKind::ReadIndex,
        _ if name.ends_with("IXSCAN") || name.contains("IDHACK") => StepKind::ReadIndex,
        "SORT" if n.get("limitAmount").is_some() => StepKind::TopN,
        "SORT" => StepKind::Sort,
        "LIMIT" => StepKind::Limit,
        "GROUP" => StepKind::Group,
        "OR" | "SORT_MERGE" | "SHARD_MERGE" | "SHARD_MERGE_SORT" => StepKind::Union,
        "FETCH" if n.get("filter").is_some() => StepKind::Filter,
        "EQ_LOOKUP" => match n["strategy"].as_str() {
            Some("HashJoin") => StepKind::JoinHash,
            Some("NestedLoopJoin") => StepKind::JoinNestedLoop,
            _ => StepKind::Join,
        },
        _ => StepKind::Other,
    }
}

/// One stage of an aggregation that runs after the query layer's part.
fn pipeline_step(name: &str, body: &Value, depth: usize) -> PlanStep {
    let (kind, table, fact) = match name {
        "$match" => (StepKind::Filter, None, Some(compact(body))),
        "$group" => (StepKind::Group, None, group_key(&body["_id"])),
        "$sort" if body.get("limit").is_some() => {
            (StepKind::TopN, None, sort_keys(&body["sortKey"]))
        }
        "$sort" => (StepKind::Sort, None, sort_keys(&body["sortKey"])),
        "$limit" => (StepKind::Limit, None, Some(compact(body))),
        "$lookup" | "$graphLookup" => (StepKind::Join, body["from"].as_str(), None),
        "$unionWith" => (StepKind::Union, body["coll"].as_str(), None),
        "$setWindowFields" => (StepKind::Window, None, None),
        "$count" | "$sortByCount" | "$bucket" | "$bucketAuto" => (StepKind::Group, None, None),
        _ => (StepKind::Other, None, None),
    };
    PlanStep {
        depth,
        kind,
        server_name: name.to_string(),
        table: table.map(str::to_string),
        estimated_rows: None,
        detail: compact(body),
        fact,
    }
}

/// What a `$group` groups by: a field path without its `$`, or the
/// expression; nothing for the whole input (`null` or a constant).
fn group_key(id: &Value) -> Option<String> {
    match id {
        Value::Null => None,
        Value::Object(o) if o.contains_key("$const") => None,
        Value::String(s) => Some(s.strip_prefix('$').unwrap_or(s).to_string()),
        other => Some(compact(other)),
    }
}

/// `{ "total": -1, "n": 1 }` as `total DESC, n`.
fn sort_keys(pattern: &Value) -> Option<String> {
    let keys: Vec<String> = pattern
        .as_object()?
        .iter()
        .map(|(k, dir)| match dir.as_i64() {
            Some(d) if d < 0 => format!("{k} DESC"),
            _ => k.clone(),
        })
        .collect();
    (!keys.is_empty()).then(|| keys.join(", "))
}

fn compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

#[cfg(test)]
#[path = "mongodb_tests.rs"]
mod tests;
