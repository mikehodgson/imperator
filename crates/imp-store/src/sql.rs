//! Small helpers for mapping Rust values to and from SQLite.

use jiff::civil::DateTime;
use rusqlite::types::{Type, Value};
use rusqlite::{Connection, Row, ToSql};

/// Timestamps are stored as ISO 8601 civil (local) date-times, e.g. `2024-06-19T15:22:45`,
/// matching Maximus's local-time stamps. The text sorts chronologically.
pub(crate) fn dt(value: Option<DateTime>) -> Value {
    value.map_or(Value::Null, |d| Value::Text(d.to_string()))
}

/// Reads an optional timestamp column.
pub(crate) fn get_dt(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<DateTime>> {
    let idx = row.as_ref().column_index(col)?;
    let text: Option<String> = row.get(idx)?;
    text.map(|t| {
        t.parse::<DateTime>()
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e)))
    })
    .transpose()
}

/// Reads a `NOT NULL` timestamp column.
pub(crate) fn get_dt_req(row: &Row<'_>, col: &str) -> rusqlite::Result<DateTime> {
    get_dt(row, col)?.ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(
            row.as_ref().column_index(col).unwrap_or_default(),
            col.to_owned(),
            Type::Null,
        )
    })
}

/// Joins lines for a multi-line text column.
pub(crate) fn join_lines(lines: &[String]) -> String {
    lines.join("\n")
}

/// Splits a multi-line text column. An empty column is no lines.
pub(crate) fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').map(str::to_owned).collect()
    }
}

/// Executes `sql` with owned named parameters.
pub(crate) fn execute_named(
    conn: &Connection,
    sql: &str,
    params: &[(&str, Value)],
) -> rusqlite::Result<usize> {
    let refs: Vec<(&str, &dyn ToSql)> = params
        .iter()
        .map(|(name, value)| (*name, value as &dyn ToSql))
        .collect();
    conn.prepare_cached(sql)?.execute(refs.as_slice())
}

/// Builds the `name = :name, ...` list for an `UPDATE` from named parameters.
pub(crate) fn set_list(params: &[(&str, Value)]) -> String {
    params
        .iter()
        .map(|(name, _)| format!("{} = {name}", name.trim_start_matches(':')))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Builds the column and placeholder lists for an `INSERT` from named parameters.
pub(crate) fn insert_lists(params: &[(&str, Value)]) -> (String, String) {
    let cols = params
        .iter()
        .map(|(name, _)| name.trim_start_matches(':'))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = params
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    (cols, placeholders)
}
