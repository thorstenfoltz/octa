//! Excel-like formula evaluation against a [`DataTable`].
//!
//! Supports cell references (e.g. `A1`, `BC42`), numeric literals (`42`, `3.14`,
//! `1e6`), the four arithmetic operators (`+`, `-`, `*`, `/`), a sign in front of
//! anything, and parenthesised sub-expressions. Reading ([`Formula::parse`]) and
//! working out ([`Formula::evaluate`]) are two steps, so a formula that cannot be
//! read is told apart from one that has no value in some row.
//! It calculates with the digits each value shows ([`Exact`]), so `0.1+0.2` is
//! 0.3, and with floats where those have no end or do not fit.
//! Re-exported from [`crate::data`] so call sites keep their existing import
//! path (`use octa::data::evaluate_formula`).

use super::decimal::Exact;
use super::{CellValue, DataTable};

/// Snapshot of one referenced cell that could not be coerced to a number
/// during formula evaluation: zero-indexed `(row, col)` plus a short display
/// of the offending content. Used to surface a parse-error banner when the
/// Insert Column dialog runs a formula against a column that turns out to be
/// non-numeric in some rows.
#[derive(Debug, Clone)]
pub struct FormulaBadCell {
    pub row: usize,
    pub col: usize,
    pub content: String,
}

/// Result of evaluating a formula for one row.
///
/// `value` is `None` when a referenced cell is no number (`bad_cell` carries the
/// first one, so callers can name it without re-walking the row), when the
/// formula divides by zero there, or when it could not be read at all.
#[derive(Debug, Clone)]
pub struct FormulaOutcome {
    pub value: Option<CellValue>,
    pub bad_cell: Option<FormulaBadCell>,
}

/// Evaluate a simple Excel-like formula.
/// Supports cell references (e.g. A1, B2), numeric literals, and operators +, -, *, /.
/// Column letters: A=0, B=1, ..., Z=25, AA=26, etc. Row numbers are 1-based.
/// Returns the cell the formula gives, or None if it is invalid.
pub fn evaluate_formula(formula: &str, table: &DataTable) -> Option<CellValue> {
    evaluate_formula_with_diagnostics(formula, table).value
}

/// Like [`evaluate_formula`] but also reports the first cell reference that
/// pointed at a non-numeric value (e.g. a string column or an unparseable
/// piece of text). Returns `value: None` when any referenced cell failed.
pub fn evaluate_formula_with_diagnostics(formula: &str, table: &DataTable) -> FormulaOutcome {
    match Formula::parse(formula) {
        Some(f) => f.evaluate(table, 0),
        None => FormulaOutcome {
            value: None,
            bad_cell: None,
        },
    }
}

/// A formula that was read, ready to be worked out for any number of rows.
#[derive(Debug, Clone)]
pub struct Formula(Node);

#[derive(Debug, Clone)]
enum Node {
    Number(Num),
    /// Zero-indexed `(row, col)`.
    Cell(usize, usize),
    Negate(Box<Node>),
    Op(char, Box<Node>, Box<Node>),
}

impl Formula {
    /// Read `text`, with or without its leading `=`. `None` when any part of it
    /// is not understood: a formula read halfway gives a wrong number.
    pub fn parse(text: &str) -> Option<Formula> {
        let text = text.trim();
        let tokens = tokenize_formula(text.strip_prefix('=').unwrap_or(text))?;
        let mut reader = Reader {
            tokens: &tokens,
            pos: 0,
            depth: 0,
        };
        let node = reader.expression()?;
        (reader.pos == tokens.len()).then_some(Formula(node))
    }

    /// Its value with every cell taken `down` rows further down.
    pub fn evaluate(&self, table: &DataTable, down: usize) -> FormulaOutcome {
        let mut bad_cell = None;
        let value = self.0.value(table, down, &mut bad_cell).map(Num::cell);
        FormulaOutcome { value, bad_cell }
    }
}

impl Node {
    /// `None` when there is no number, `bad` naming the cell that has none.
    fn value(
        &self,
        table: &DataTable,
        down: usize,
        bad: &mut Option<FormulaBadCell>,
    ) -> Option<Num> {
        match self {
            Node::Number(n) => Some(*n),
            Node::Cell(row, col) => match cell_as_number(table, row.saturating_add(down), *col) {
                // Out-of-bounds reference: treat as 0 so a partly-overrun
                // formula still produces a result for the rows that do fit.
                Ok(v) => Some(v.unwrap_or(Num::ZERO)),
                Err(b) => {
                    *bad = Some(b);
                    None
                }
            },
            Node::Negate(n) => Num::ZERO.op('-', n.value(table, down, bad)?),
            Node::Op(op, left, right) => {
                let l = left.value(table, down, bad)?;
                let r = right.value(table, down, bad)?;
                l.op(*op, r)
            }
        }
    }
}

/// A number on its way through a formula.
#[derive(Debug, Clone, Copy)]
enum Num {
    Exact(Exact),
    /// What has no exact digits: 1/3, 1e200.
    Float(f64),
}

impl Num {
    const ZERO: Num = Num::Exact(Exact::ZERO);

    /// A number as it is written, exponent included. `None` for anything else,
    /// `nan` and `inf` too.
    fn read(text: &str) -> Option<Num> {
        Exact::parse_scientific(text).map(Num::Exact).or_else(|| {
            let float: f64 = text.parse().ok()?;
            float.is_finite().then_some(Num::Float(float))
        })
    }

    fn float(self) -> f64 {
        match self {
            Num::Exact(e) => e.to_f64(),
            Num::Float(f) => f,
        }
    }

    /// `None` for a division by zero.
    fn op(self, op: char, other: Num) -> Option<Num> {
        if let (Num::Exact(l), Num::Exact(r)) = (self, other) {
            let exact = match op {
                '+' => l.checked_add(r),
                '-' => l.checked_sub(r),
                '*' => l.checked_mul(r),
                _ => l.quotient(r),
            };
            if let Some(exact) = exact {
                return Some(Num::Exact(exact));
            }
        }
        let (l, r) = (self.float(), other.float());
        match op {
            '+' => Some(Num::Float(l + r)),
            '-' => Some(Num::Float(l - r)),
            '*' => Some(Num::Float(l * r)),
            _ => (r != 0.0).then(|| Num::Float(l / r)),
        }
    }

    /// An Int when it is whole and fits, else a Float.
    fn cell(self) -> CellValue {
        if let Num::Exact(e) = self
            && let CellValue::Int(n) = e.to_cell()
        {
            return CellValue::Int(n);
        }
        let float = self.float();
        if float.fract() == 0.0 && float.abs() < i64::MAX as f64 {
            CellValue::Int(float as i64)
        } else {
            CellValue::Float(float)
        }
    }
}

/// Resolve a cell reference like "A1", "BC42" to (row, col) zero-indexed.
fn parse_cell_ref(s: &str) -> Option<(usize, usize)> {
    let s = s.trim();
    let col_end = s.bytes().position(|b| b.is_ascii_digit())?;
    if col_end == 0 {
        return None;
    }
    let col_str = &s[..col_end];
    let row_str = &s[col_end..];
    if row_str.is_empty() {
        return None;
    }
    // Column: A=0, B=1, ..., Z=25, AA=26
    let mut col: usize = 0;
    for ch in col_str.chars() {
        if !ch.is_ascii_alphabetic() {
            return None;
        }
        col = col
            .checked_mul(26)?
            .checked_add(ch.to_ascii_uppercase() as usize - b'A' as usize + 1)?;
    }
    col -= 1; // zero-indexed
    let row: usize = row_str.parse::<usize>().ok()?;
    if row == 0 {
        return None;
    }
    Some((row - 1, col))
}

/// Try to read a cell as a number. Returns:
///
/// * `Ok(Some(n))` - numeric (int / float, or a Null treated as 0).
/// * `Ok(None)` - the cell is out of bounds (`table.get` returned None);
///   not a "bad value", just a missing one.
/// * `Err(FormulaBadCell)` - the cell exists but isn't a number. Includes a
///   short content snippet so the caller can build a user-facing error.
///
/// Strings are accepted only when they parse cleanly as a number; "abc" returns
/// `Err` rather than silently coercing to 0.0 (which previously corrupted
/// formula results when a referenced column was Utf8).
fn cell_as_number(
    table: &DataTable,
    row: usize,
    col: usize,
) -> Result<Option<Num>, FormulaBadCell> {
    let Some(cell) = table.get(row, col) else {
        return Ok(None);
    };
    match cell {
        CellValue::Int(n) => Ok(Some(Num::Exact(Exact::from_raw(i128::from(*n), 0)))),
        CellValue::Float(f) => Ok(Some(Exact::of_f64(*f).map_or(Num::Float(*f), Num::Exact))),
        CellValue::String(s) => match Num::read(s.trim()) {
            Some(v) => Ok(Some(v)),
            None => Err(FormulaBadCell {
                row,
                col,
                content: snippet(s),
            }),
        },
        CellValue::Null => Ok(Some(Num::ZERO)),
        other => Err(FormulaBadCell {
            row,
            col,
            content: snippet(&other.to_string()),
        }),
    }
}

/// Trim long cell content to a short display snippet for error messages.
fn snippet(s: &str) -> String {
    const MAX: usize = 40;
    if s.chars().count() <= MAX {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(MAX).collect();
        t.push_str("...");
        t
    }
}

#[derive(Debug, Clone, Copy)]
enum FormulaToken {
    Number(Num),
    CellRef(usize, usize), // (row, col)
    Op(char),              // +, -, *, /
    LParen,
    RParen,
}

/// How many characters from `i` on are a number: digits, a point, and an
/// exponent (`e6`, `E-3`) when digits follow it.
fn number_length(chars: &[char]) -> usize {
    let digits = |from: usize| {
        chars[from..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let end = chars
        .iter()
        .take_while(|c| c.is_ascii_digit() || **c == '.')
        .count();
    if !matches!(chars.get(end), Some('e' | 'E')) {
        return end;
    }
    let sign = usize::from(matches!(chars.get(end + 1), Some('+' | '-')));
    match digits((end + 1 + sign).min(chars.len())) {
        0 => end,
        n => end + 1 + sign + n,
    }
}

fn tokenize_formula(expr: &str) -> Option<Vec<FormulaToken>> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = expr.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c if c.is_whitespace() => i += 1,
            c @ ('+' | '-' | '*' | '/') => {
                tokens.push(FormulaToken::Op(c));
                i += 1;
            }
            '(' => {
                tokens.push(FormulaToken::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(FormulaToken::RParen);
                i += 1;
            }
            c if c.is_ascii_digit() || c == '.' => {
                let end = i + number_length(&chars[i..]);
                let text: String = chars[i..end].iter().collect();
                tokens.push(FormulaToken::Number(Num::read(&text)?));
                i = end;
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric()) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let (row, col) = parse_cell_ref(&word)?;
                tokens.push(FormulaToken::CellRef(row, col));
            }
            _ => return None,
        }
    }
    Some(tokens)
}

/// Brackets and signs inside each other, more than anyone types. Each one is a
/// call deeper, and the stack ends somewhere.
const MAX_DEPTH: usize = 200;

/// Recursive descent over the tokens.
struct Reader<'a> {
    tokens: &'a [FormulaToken],
    pos: usize,
    depth: usize,
}

impl Reader<'_> {
    /// The operator at the current place, when it is one of `wanted`, passed.
    fn operator(&mut self, wanted: [char; 2]) -> Option<char> {
        match self.tokens.get(self.pos) {
            Some(FormulaToken::Op(op)) if wanted.contains(op) => {
                self.pos += 1;
                Some(*op)
            }
            _ => None,
        }
    }

    /// expression = term (('+' | '-') term)*
    fn expression(&mut self) -> Option<Node> {
        let mut left = self.term()?;
        while let Some(op) = self.operator(['+', '-']) {
            left = Node::Op(op, Box::new(left), Box::new(self.term()?));
        }
        Some(left)
    }

    /// term = factor (('*' | '/') factor)*
    fn term(&mut self) -> Option<Node> {
        let mut left = self.factor()?;
        while let Some(op) = self.operator(['*', '/']) {
            left = Node::Op(op, Box::new(left), Box::new(self.factor()?));
        }
        Some(left)
    }

    /// factor = ('+' | '-') factor | Number | CellRef | '(' expression ')'
    fn factor(&mut self) -> Option<Node> {
        if self.depth >= MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let node = match self.operator(['+', '-']) {
            Some('-') => Node::Negate(Box::new(self.factor()?)),
            Some(_) => self.factor()?,
            None => {
                let token = *self.tokens.get(self.pos)?;
                self.pos += 1;
                match token {
                    FormulaToken::Number(n) => Node::Number(n),
                    FormulaToken::CellRef(row, col) => Node::Cell(row, col),
                    FormulaToken::LParen => {
                        let inner = self.expression()?;
                        let closed =
                            matches!(self.tokens.get(self.pos), Some(FormulaToken::RParen));
                        self.pos += 1;
                        closed.then_some(inner)?
                    }
                    FormulaToken::Op(_) | FormulaToken::RParen => return None,
                }
            }
        };
        self.depth -= 1;
        Some(node)
    }
}
