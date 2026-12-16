//! Strict, zero-dependency Pure-Rust TOML subset parser and deterministic serializer.
//!
//! Supported subset:
//! - `[section]` headers (and dotted `[a.b]` headers)
//! - `key = "string"` (with `\"`, `\\`, `\n`, `\r`, `\t`, `\uXXXX` escapes) and `'literal'`
//! - Integers (`i64`), floats (`f64`), booleans (`true` / `false`)
//! - String arrays `["a", "b"]` (single-line or multi-line, optional trailing comma)
//! - `#` full-line and inline comments

use std::collections::BTreeMap;

/// A typed value in the TOML subset.
#[derive(Debug, Clone, PartialEq)]
pub enum TomlValue {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    StrArray(Vec<String>),
}

/// Parsed TOML document grouped by section name (`""` for root-level keys).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TomlDocument {
    sections: BTreeMap<String, BTreeMap<String, TomlValue>>,
}

impl TomlDocument {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses a TOML subset string strictly, rejecting duplicate keys/sections and malformed syntax.
    pub fn parse(input: &str) -> Result<Self, String> {
        let input = input.strip_prefix('\u{feff}').unwrap_or(input);
        let mut doc = Self::new();
        let mut current_section = String::new();
        let mut seen_sections = std::collections::HashSet::new();

        let lines: Vec<&str> = input.lines().collect();
        let mut idx = 0usize;

        while idx < lines.len() {
            let line_no = idx + 1;
            let trimmed = strip_comment_outside_strings(lines[idx]).trim();
            idx += 1;

            if trimmed.is_empty() {
                continue;
            }

            // Section header: [section]
            if let Some(rest) = trimmed.strip_prefix('[') {
                if rest.starts_with('[') {
                    return Err(format!("line {line_no}: array-of-tables syntax is not supported"));
                }
                let Some(section_raw) = rest.strip_suffix(']') else {
                    return Err(format!("line {line_no}: unclosed section header"));
                };
                let section = section_raw.trim();
                if section.is_empty() || !is_valid_section_name(section) {
                    return Err(format!("line {line_no}: invalid section name `{section}`"));
                }
                if !seen_sections.insert(section.to_string()) {
                    return Err(format!("line {line_no}: duplicate section `[{section}]`"));
                }
                current_section = section.to_string();
                doc.sections.entry(current_section.clone()).or_default();
                continue;
            }

            // Key = Value
            let Some((raw_key, raw_val)) = trimmed.split_once('=') else {
                return Err(format!("line {line_no}: expected `key = value`"));
            };
            let key = raw_key.trim();
            if !is_valid_key(key) {
                return Err(format!("line {line_no}: invalid key `{key}`"));
            }

            let mut val_text = raw_val.trim().to_string();
            // Support multi-line string arrays `[ ... \n ... ]`
            if val_text.starts_with('[') && !array_is_closed(&val_text) {
                while idx < lines.len() {
                    let cont = strip_comment_outside_strings(lines[idx]).trim();
                    idx += 1;
                    if !cont.is_empty() {
                        val_text.push(' ');
                        val_text.push_str(cont);
                    }
                    if array_is_closed(&val_text) {
                        break;
                    }
                }
                if !array_is_closed(&val_text) {
                    return Err(format!("line {line_no}: unclosed array for key `{key}`"));
                }
            }

            let value = parse_value(&val_text, line_no)?;
            let table = doc.sections.entry(current_section.clone()).or_default();
            if table.contains_key(key) {
                return Err(format!(
                    "line {line_no}: duplicate key `{key}` in section `{current_section}`"
                ));
            }
            table.insert(key.to_string(), value);
        }

        Ok(doc)
    }

    /// Deterministically serializes this document into canonical TOML text.
    pub fn to_toml_string(&self) -> String {
        let mut out = String::new();

        if let Some(root) = self.sections.get("") {
            for (k, v) in root {
                out.push_str(k);
                out.push_str(" = ");
                write_value(&mut out, v);
                out.push('\n');
            }
        }

        for (section, table) in &self.sections {
            if section.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push('[');
            out.push_str(section);
            out.push_str("]\n");
            for (k, v) in table {
                out.push_str(k);
                out.push_str(" = ");
                write_value(&mut out, v);
                out.push('\n');
            }
        }

        out
    }

    pub fn set(
        &mut self,
        section: impl Into<String>,
        key: impl Into<String>,
        value: TomlValue,
    ) {
        self.sections
            .entry(section.into())
            .or_default()
            .insert(key.into(), value);
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&TomlValue> {
        self.sections.get(section).and_then(|t| t.get(key))
    }

    /// Looks up `key` across a prioritized list of sections, returning the first match.
    pub fn get_in<'a>(&'a self, sections: &[&str], key: &str) -> Option<&'a TomlValue> {
        for section in sections {
            if let Some(val) = self.get(section, key) {
                return Some(val);
            }
        }
        None
    }

    pub fn get_str(&self, sections: &[&str], key: &str) -> Option<&str> {
        match self.get_in(sections, key)? {
            TomlValue::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn get_i64(&self, sections: &[&str], key: &str) -> Option<i64> {
        match self.get_in(sections, key)? {
            TomlValue::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn get_u32(&self, sections: &[&str], key: &str) -> Option<u32> {
        let v = self.get_i64(sections, key)?;
        u32::try_from(v).ok()
    }

    pub fn get_f32(&self, sections: &[&str], key: &str) -> Option<f32> {
        match self.get_in(sections, key)? {
            TomlValue::Float(f) => Some(*f as f32),
            TomlValue::Int(i) => Some(*i as f32),
            _ => None,
        }
    }

    pub fn get_bool(&self, sections: &[&str], key: &str) -> Option<bool> {
        match self.get_in(sections, key)? {
            TomlValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn get_str_array(&self, sections: &[&str], key: &str) -> Option<&[String]> {
        match self.get_in(sections, key)? {
            TomlValue::StrArray(arr) => Some(arr.as_slice()),
            _ => None,
        }
    }
}

fn is_valid_key(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_section_name(s: &str) -> bool {
    s.split('.').all(is_valid_key)
}

fn strip_comment_outside_strings(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_basic = false;
    let mut in_literal = false;
    let mut escaped = false;

    for (i, &b) in bytes.iter().enumerate() {
        if in_basic {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_basic = false;
            }
        } else if in_literal {
            if b == b'\'' {
                in_literal = false;
            }
        } else {
            match b {
                b'"' => in_basic = true,
                b'\'' => in_literal = true,
                b'#' => return &line[..i],
                _ => {}
            }
        }
    }
    line
}

fn array_is_closed(s: &str) -> bool {
    let mut in_basic = false;
    let mut in_literal = false;
    let mut escaped = false;
    let mut depth = 0i32;

    for b in s.bytes() {
        if in_basic {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_basic = false;
            }
        } else if in_literal {
            if b == b'\'' {
                in_literal = false;
            }
        } else {
            match b {
                b'"' => in_basic = true,
                b'\'' => in_literal = true,
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return true;
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn parse_value(raw: &str, line_no: usize) -> Result<TomlValue, String> {
    if raw.is_empty() {
        return Err(format!("line {line_no}: empty value"));
    }

    if raw.starts_with('"') {
        let (s, rest) = parse_basic_string(raw, line_no)?;
        if !rest.trim().is_empty() {
            return Err(format!("line {line_no}: unexpected trailing tokens after string"));
        }
        return Ok(TomlValue::Str(s));
    }

    if raw.starts_with('\'') {
        let (s, rest) = parse_literal_string(raw, line_no)?;
        if !rest.trim().is_empty() {
            return Err(format!(
                "line {line_no}: unexpected trailing tokens after literal string"
            ));
        }
        return Ok(TomlValue::Str(s));
    }

    if raw.starts_with('[') {
        let arr = parse_string_array(raw, line_no)?;
        return Ok(TomlValue::StrArray(arr));
    }

    if raw == "true" {
        return Ok(TomlValue::Bool(true));
    }
    if raw == "false" {
        return Ok(TomlValue::Bool(false));
    }

    // Numeric: int or float
    let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    if cleaned.contains('.') || cleaned.contains('e') || cleaned.contains('E') {
        let f = cleaned
            .parse::<f64>()
            .map_err(|_| format!("line {line_no}: invalid float `{raw}`"))?;
        if !f.is_finite() {
            return Err(format!("line {line_no}: non-finite float `{raw}`"));
        }
        return Ok(TomlValue::Float(f));
    }

    let i = cleaned
        .parse::<i64>()
        .map_err(|_| format!("line {line_no}: invalid value `{raw}`"))?;
    Ok(TomlValue::Int(i))
}

fn parse_basic_string(input: &str, line_no: usize) -> Result<(String, &str), String> {
    let mut chars = input.char_indices();
    let Some((_, '"')) = chars.next() else {
        return Err(format!("line {line_no}: expected opening `\"`"));
    };

    let mut out = String::new();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, &input[idx + 1..])),
            '\\' => {
                let Some((_, esc)) = chars.next() else {
                    return Err(format!("line {line_no}: unterminated escape sequence"));
                };
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            let Some((_, h)) = chars.next() else {
                                return Err(format!("line {line_no}: incomplete \\u escape"));
                            };
                            hex.push(h);
                        }
                        let code = u32::from_str_radix(&hex, 16)
                            .map_err(|_| format!("line {line_no}: invalid \\u escape `{hex}`"))?;
                        let c = char::from_u32(code)
                            .ok_or_else(|| format!("line {line_no}: invalid unicode scalar"))?;
                        out.push(c);
                    }
                    other => {
                        return Err(format!("line {line_no}: unsupported escape `\\{other}`"));
                    }
                }
            }
            c => out.push(c),
        }
    }
    Err(format!("line {line_no}: unclosed basic string"))
}

fn parse_literal_string(input: &str, line_no: usize) -> Result<(String, &str), String> {
    let rest = input
        .strip_prefix('\'')
        .ok_or_else(|| format!("line {line_no}: expected opening `'`"))?;
    let Some(end) = rest.find('\'') else {
        return Err(format!("line {line_no}: unclosed literal string"));
    };
    Ok((rest[..end].to_string(), &rest[end + 1..]))
}

fn parse_string_array(input: &str, line_no: usize) -> Result<Vec<String>, String> {
    let inner = input
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| format!("line {line_no}: malformed array"))?
        .trim();

    if inner.is_empty() {
        return Ok(Vec::new());
    }

    let mut items = Vec::new();
    let mut rest = inner;

    while !rest.is_empty() {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let (s, after) = if rest.starts_with('"') {
            parse_basic_string(rest, line_no)?
        } else if rest.starts_with('\'') {
            parse_literal_string(rest, line_no)?
        } else {
            return Err(format!(
                "line {line_no}: only string arrays are supported in TOML subset"
            ));
        };
        items.push(s);

        rest = after.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(next) = rest.strip_prefix(',') {
            rest = next.trim_start();
        } else {
            return Err(format!("line {line_no}: expected `,` between array items"));
        }
    }

    Ok(items)
}

fn write_value(out: &mut String, val: &TomlValue) {
    match val {
        TomlValue::Str(s) => write_escaped_string(out, s),
        TomlValue::Int(i) => out.push_str(&i.to_string()),
        TomlValue::Float(f) => {
            let formatted = format!("{f}");
            out.push_str(&formatted);
            if !formatted.contains('.') && !formatted.contains('e') && !formatted.contains('E') {
                out.push_str(".0");
            }
        }
        TomlValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        TomlValue::StrArray(arr) => {
            out.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                write_escaped_string(out, item);
            }
            out.push(']');
        }
    }
}

fn write_escaped_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_types_escapes_comments_and_multiline_arrays() {
        let src = r#"
# Top comment
title = "Sora \"Aura\"\nLine 2" # inline comment
enabled = true
count = 42
ratio = 0.75
literal = 'C:\path\verbatim'

[permissions]
list = [
    "network", # trailing comment
    "system-stats",
]
"#;

        let doc = TomlDocument::parse(src).unwrap();
        assert_eq!(doc.get_str(&[""], "title"), Some("Sora \"Aura\"\nLine 2"));
        assert_eq!(doc.get_bool(&[""], "enabled"), Some(true));
        assert_eq!(doc.get_i64(&[""], "count"), Some(42));
        assert_eq!(doc.get_f32(&[""], "ratio"), Some(0.75));
        assert_eq!(doc.get_str(&[""], "literal"), Some(r"C:\path\verbatim"));
        assert_eq!(
            doc.get_str_array(&["permissions"], "list"),
            Some(&["network".to_string(), "system-stats".to_string()][..])
        );

        // Deterministic round-trip
        let serialized = doc.to_toml_string();
        let reparsed = TomlDocument::parse(&serialized).unwrap();
        assert_eq!(doc, reparsed);
        assert_eq!(serialized, reparsed.to_toml_string());
    }

    #[test]
    fn rejects_duplicate_keys_duplicate_sections_and_bad_syntax() {
        assert!(TomlDocument::parse("a = 1\na = 2\n").is_err());
        assert!(TomlDocument::parse("[sec]\na = 1\n[sec]\nb = 2\n").is_err());
        assert!(TomlDocument::parse("a = \"unclosed").is_err());
        assert!(TomlDocument::parse("a = [\"x\", 123]").is_err());
        assert!(TomlDocument::parse("bad key = 1").is_err());
    }
}
