//! Reading TOML the way drako's decoder does, so one file means the same in
//! both tools: a key written for a named field matches it exactly or ignoring
//! case, a value of the wrong type is an error, and every key that matched
//! nothing is remembered. Bytes and values only.

use std::collections::BTreeSet;

pub use toml::{Table, Value};

/// Parses a TOML document. The error reads "toml: line N: what".
pub fn parse(raw: &[u8]) -> Result<Table, String> {
    parse_lined(raw).map_err(|(line, msg)| match line {
        Some(line) => format!("toml: line {line}: {msg}"),
        None => format!("toml: {msg}"),
    })
}

/// Like parse, with the error's line (from 1) kept apart from its message.
pub fn parse_lined(raw: &[u8]) -> Result<Table, (Option<usize>, String)> {
    let src = std::str::from_utf8(raw).map_err(|e| {
        let line = raw[..e.valid_up_to()].iter().filter(|&&b| b == b'\n').count() + 1;
        (Some(line), "the file is not valid UTF-8".to_string())
    })?;
    src.parse::<Table>().map_err(|e| {
        let line = e.span().map(|span| src[..span.start.min(src.len())].matches('\n').count() + 1);
        (line, e.message().to_string())
    })
}

/// One table read field by field. Each getter marks its key as read; unread
/// says which keys no field asked for.
pub struct Fields<'a> {
    table: &'a Table,
    read: BTreeSet<&'a str>,
}

impl<'a> Fields<'a> {
    pub fn new(table: &'a Table) -> Self {
        Fields { table, read: BTreeSet::new() }
    }

    /// The value written for the field called name: under that exact key,
    /// else under one that differs only in case.
    pub fn get(&mut self, name: &str) -> Option<&'a Value> {
        let (key, value) = match self.table.get_key_value(name) {
            Some(kv) => kv,
            None => self.table.iter().find(|(k, _)| k.to_lowercase() == name.to_lowercase())?,
        };
        self.read.insert(key.as_str());
        Some(value)
    }

    pub fn string(&mut self, name: &str) -> Result<Option<String>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(v) => Err(mismatch(name, v, "string")),
        }
    }

    pub fn int(&mut self, name: &str) -> Result<Option<i64>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Integer(n)) => Ok(Some(*n)),
            Some(v) => Err(mismatch(name, v, "integer")),
        }
    }

    pub fn boolean(&mut self, name: &str) -> Result<Option<bool>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Boolean(b)) => Ok(Some(*b)),
            Some(v) => Err(mismatch(name, v, "bool")),
        }
    }

    pub fn strings(&mut self, name: &str) -> Result<Option<Vec<String>>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Array(a)) => a
                .iter()
                .map(|v| match v {
                    Value::String(s) => Ok(s.clone()),
                    other => Err(mismatch(name, other, "string")),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(v) => Err(mismatch(name, v, "slice")),
        }
    }

    pub fn table(&mut self, name: &str) -> Result<Option<&'a Table>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Table(t)) => Ok(Some(t)),
            Some(v) => Err(mismatch(name, v, "struct")),
        }
    }

    /// The keys no getter asked for, in the order the table holds them.
    pub fn unread(&self) -> Vec<&'a str> {
        self.table.keys().map(String::as_str).filter(|k| !self.read.contains(k)).collect()
    }
}

fn mismatch(key: &str, got: &Value, want: &str) -> String {
    format!(
        "toml: (last key {}): incompatible types: TOML value has type {}; destination has type {want}",
        crate::text::quote(key),
        type_name(got)
    )
}

/// The value's type, spelled as drako's messages spell it.
pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::String(_) => "string",
        Value::Integer(_) => "int64",
        Value::Float(_) => "float64",
        Value::Boolean(_) => "bool",
        Value::Datetime(_) => "time.Time",
        Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_table) => "[]map[string]interface {}",
        Value::Array(_) => "[]interface {}",
        Value::Table(_) => "map[string]interface {}",
    }
}

/// The value written plainly, a string without its quotes.
pub fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Integer(n) => n.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Boolean(b) => b.to_string(),
        Value::Datetime(d) => d.to_string(),
        Value::Array(a) => format!("[{}]", a.iter().map(plain).collect::<Vec<_>>().join(" ")),
        Value::Table(t) => {
            format!("map[{}]", t.iter().map(|(k, v)| format!("{k}:{}", plain(v))).collect::<Vec<_>>().join(" "))
        }
    }
}

/// The tables of an array, whichever way it was written: [[header]] or inline.
pub fn tables(v: Option<&Value>) -> Vec<&Table> {
    match v {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_table).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_match_ignoring_case_and_remember_the_rest() {
        let t = parse(b"X = 3\ny = 4\nssy = 1\n[keys]\nlader = \"m\"\n").unwrap();
        let mut f = Fields::new(&t);
        assert_eq!(f.int("x"), Ok(Some(3)));
        assert_eq!(f.int("y"), Ok(Some(4)));
        assert_eq!(f.int("theme"), Ok(None));
        assert_eq!(f.unread(), vec!["ssy", "keys"]);
    }

    #[test]
    fn a_wrong_type_is_an_error() {
        let t = parse(b"x = \"3\"\n").unwrap();
        let err = Fields::new(&t).int("x").unwrap_err();
        assert!(err.contains("TOML value has type string; destination has type integer"), "{err}");
    }

    #[test]
    fn parse_errors_name_the_line() {
        let err = parse(b"x = 1\ny = 1\n[[commands]]\nname = \"broken\n").unwrap_err();
        assert!(err.starts_with("toml: line 4: "), "{err}");
    }
}
