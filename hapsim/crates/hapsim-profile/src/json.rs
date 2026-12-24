//! Minimal JSON reader for profile files, HAP metadata and device UI trees.
//!
//! Profiles are plain JSON, so P1 does not need a general-purpose JSON5/zip
//! dependency stack yet.  The parser is deliberately small and strict:
//! objects, arrays, strings, numbers, booleans and null; no comments, no
//! trailing commas, no duplicate object keys.
//!
//! P6-H adds hard parse limits so a 1 MiB HAP metadata entry (or any other
//! bounded input) cannot turn into unbounded recursion or allocation:
//!
//! * nesting depth ≤ [`MAX_DEPTH`] containers (the outermost object or array
//!   is depth 1, so a scalar root has depth 0);
//! * value count ≤ [`MAX_VALUES`] (objects, arrays, strings, numbers,
//!   booleans and null; object keys are labels, not values);
//! * one string (key or value) ≤ [`MAX_STRING_BYTES`] decoded bytes.
//!
//! Every reader of this module fails closed with a plain parse error, which
//! each caller maps to its own typed token (HAP metadata →
//! `hap-json-invalid`, profiles → `profile`).  The limits are also the reason
//! a deeply nested payload cannot exhaust the process stack.

use std::collections::BTreeMap;

/// Largest accepted nesting depth, in containers (objects + arrays).  The
/// outermost container is depth 1 (a scalar root is depth 0).  Real HAP
/// metadata and device profiles nest fewer than 10 levels, and the largest
/// observed device UI tree is far below this; 128 keeps a wide margin while
/// rejecting `[[[[...` before it can exhaust the 8 MiB main-thread stack.
pub const MAX_DEPTH: usize = 128;

/// Largest accepted number of JSON values.  A 1 MiB metadata entry can hold
/// at most ~524k one-byte scalars, so this bound is reachable and testable
/// inside that cap; legitimate metadata has dozens to a few thousand values.
pub const MAX_VALUES: usize = 262_144;

/// Largest accepted single string (key or value), in decoded bytes.  Applies
/// before the 1 MiB metadata cap could be reached by one enormous string.
pub const MAX_STRING_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&BTreeMap<String, Json>> {
        match self {
            Json::Obj(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items),
            _ => None,
        }
    }
}

pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = Parser {
        bytes: text.as_bytes(),
        pos: 0,
        depth: 0,
        values: 0,
    };
    p.skip_ws();
    let value = p.value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(p.err("trailing characters"));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    /// Current container nesting depth.  Incremented on entering an object or
    /// array and decremented on leaving it; a parse error aborts the whole
    /// document, so the value only has to be correct along the success path.
    depth: usize,
    /// Number of values produced so far, compared against [`MAX_VALUES`].
    values: usize,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &str) -> String {
        format!("{msg} at byte {}", self.pos)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, want: u8) -> Result<(), String> {
        match self.bump() {
            Some(b) if b == want => Ok(()),
            _ => Err(self.err(&format!("expected '{}'", want as char))),
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.values += 1;
        if self.values > MAX_VALUES {
            return Err(self.err("too many values"));
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => Err(self.err("unexpected character")),
            None => Err(self.err("unexpected end of input")),
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, String> {
        let end = self.pos + word.len();
        if end <= self.bytes.len() && &self.bytes[self.pos..end] == word.as_bytes() {
            self.pos = end;
            Ok(value)
        } else {
            Err(self.err("invalid literal"))
        }
    }

    /// Enter one container level, refusing before the recursive call grows
    /// the stack past [`MAX_DEPTH`].
    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        Ok(())
    }

    fn object(&mut self) -> Result<Json, String> {
        self.expect(b'{')?;
        self.enter()?;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Json::Obj(map));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            self.skip_ws();
            self.expect(b':')?;
            let value = self.value()?;
            // A duplicate key is ambiguous between readers (first-wins vs
            // last-wins) and has no legitimate use in a profile or compiled
            // HAP metadata.  Refuse instead of silently keeping one value.
            if map.contains_key(&key) {
                return Err(self.err("duplicate object key"));
            }
            map.insert(key, value);
            self.skip_ws();
            match self.bump() {
                Some(b',') => continue,
                Some(b'}') => {
                    self.depth -= 1;
                    return Ok(Json::Obj(map));
                }
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.expect(b'[')?;
        self.enter()?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_ws();
            match self.bump() {
                Some(b',') => continue,
                Some(b']') => {
                    self.depth -= 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = Vec::new();
        loop {
            match self.bump() {
                None => return Err(self.err("unterminated string")),
                Some(b'"') => break,
                Some(b'\\') => self.escape(&mut out)?,
                Some(b) if b < 0x20 => return Err(self.err("control character in string")),
                Some(b) => out.push(b),
            }
            if out.len() > MAX_STRING_BYTES {
                return Err(self.err("string too long"));
            }
        }
        String::from_utf8(out).map_err(|_| self.err("invalid UTF-8 in string"))
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        let c = self.bump().ok_or_else(|| self.err("truncated escape"))?;
        match c {
            b'"' => out.push(b'"'),
            b'\\' => out.push(b'\\'),
            b'/' => out.push(b'/'),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'u' => {
                let mut code = self.hex4()?;
                if (0xD800..=0xDBFF).contains(&code) {
                    if self.bump() != Some(b'\\') || self.bump() != Some(b'u') {
                        return Err(self.err("unpaired high surrogate"));
                    }
                    let low = self.hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(self.err("invalid low surrogate"));
                    }
                    code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                }
                let ch = char::from_u32(code).ok_or_else(|| self.err("invalid unicode escape"))?;
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            _ => return Err(self.err("invalid escape")),
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut v = 0u32;
        for _ in 0..4 {
            let b = self
                .bump()
                .ok_or_else(|| self.err("truncated \\u escape"))?;
            let d = (b as char)
                .to_digit(16)
                .ok_or_else(|| self.err("invalid hex digit"))?;
            v = (v << 4) | d;
        }
        Ok(v)
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.err("invalid number"))?;
        text.parse::<f64>()
            .map(Json::Num)
            .map_err(|_| self.err("invalid number"))
    }
}

/// Serialize with two-space indentation, matching the profile files.
pub fn to_string(value: &Json) -> String {
    let mut out = String::new();
    write_value(value, 0, &mut out);
    out
}

fn indent(level: usize, out: &mut String) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_value(value: &Json, level: usize, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                out.push_str(&format!("{}", *n as i64));
            } else {
                out.push_str(&format!("{n}"));
            }
        }
        Json::Str(s) => out.push_str(&crate::json::quote(s)),
        Json::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                indent(level + 1, out);
                write_value(item, level + 1, out);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(level, out);
            out.push(']');
        }
        Json::Obj(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let last = map.len() - 1;
            for (i, (key, item)) in map.iter().enumerate() {
                indent(level + 1, out);
                out.push_str(&quote(key));
                out.push_str(": ");
                write_value(item, level + 1, out);
                if i < last {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(level, out);
            out.push('}');
        }
    }
}

pub fn quote(s: &str) -> String {
    hapsim_dscore::json_string(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_values() {
        let j = parse(r#"{"a":[1,true,null,"x\nA"],"b":{"c":-2.5e2}}"#).unwrap();
        assert_eq!(j.get("b").unwrap().get("c").unwrap().as_f64(), Some(-250.0));
        let arr = j.get("a").unwrap().as_arr().unwrap();
        assert_eq!(arr[3].as_str(), Some("x\nA"));
    }

    #[test]
    fn rejects_trailing_garbage() {
        assert!(parse("{} x").is_err());
    }

    #[test]
    fn round_trips_through_serializer() {
        let text = r#"{"name":"phone","n":2,"f":1.5,"list":[true,null]}"#;
        let again = to_string(&parse(text).unwrap());
        assert_eq!(parse(&again).unwrap(), parse(text).unwrap());
    }

    #[test]
    fn duplicate_object_keys_are_refused() {
        for text in [r#"{"a":1,"a":2}"#, r#"{"a":1,"a":1}"#] {
            let err = parse(text).unwrap_err();
            assert!(err.contains("duplicate object key"), "{err}");
        }
        // Nested objects are checked at every level.
        let err = parse(r#"{"outer":{"a":1,"a":2}}"#).unwrap_err();
        assert!(err.contains("duplicate object key"), "{err}");
        // The same name in sibling objects is not a duplicate.
        assert!(parse(r#"{"a":{"x":1},"b":{"x":2}}"#).is_ok());
    }

    #[test]
    fn nesting_is_bounded_including_the_exact_limit() {
        let at = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(&at).is_ok(), "depth {MAX_DEPTH} must be accepted");
        let over = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        let err = parse(&over).unwrap_err();
        assert!(err.contains("nesting too deep"), "{err}");

        // Objects and arrays share the same counter.
        let at = format!("{}1{}", r#"{"a":"#.repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
        assert!(parse(&at).is_ok(), "depth {MAX_DEPTH} must be accepted");
        let over = format!(
            "{}1{}",
            r#"{"a":"#.repeat(MAX_DEPTH + 1),
            "}".repeat(MAX_DEPTH + 1)
        );
        let err = parse(&over).unwrap_err();
        assert!(err.contains("nesting too deep"), "{err}");
    }

    #[test]
    fn value_count_is_bounded_including_the_exact_limit() {
        // The outer array is one value; each `0` is another.
        let at = format!("[{}]", vec!["0"; MAX_VALUES - 1].join(","));
        assert!(
            parse(&at).is_ok(),
            "exactly {MAX_VALUES} values must be accepted"
        );
        let over = format!("[{}]", vec!["0"; MAX_VALUES].join(","));
        let err = parse(&over).unwrap_err();
        assert!(err.contains("too many values"), "{err}");
    }

    #[test]
    fn string_length_is_bounded_for_values_and_keys() {
        let at = format!("\"{}\"", "a".repeat(MAX_STRING_BYTES));
        assert!(
            parse(&at).is_ok(),
            "exactly {MAX_STRING_BYTES} bytes must be accepted"
        );
        let over = format!("\"{}\"", "a".repeat(MAX_STRING_BYTES + 1));
        let err = parse(&over).unwrap_err();
        assert!(err.contains("string too long"), "{err}");
        // Object keys use the same bounded reader.
        let over = format!("{{\"{}\":1}}", "a".repeat(MAX_STRING_BYTES + 1));
        let err = parse(&over).unwrap_err();
        assert!(err.contains("string too long"), "{err}");
        // Escapes count decoded bytes, not source bytes.
        let at = format!("\"{}\"", "\\u0041".repeat(MAX_STRING_BYTES));
        assert!(parse(&at).is_ok(), "escaped bytes count after decoding");
        let over = format!("\"{}\"", "\\u0041".repeat(MAX_STRING_BYTES + 1));
        let err = parse(&over).unwrap_err();
        assert!(err.contains("string too long"), "{err}");
    }
}
