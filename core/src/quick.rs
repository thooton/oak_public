//! AWS Quick's wire format and its way of calling Oak's tools: the frames of
//! its chat socket, and the snippets of its device Python that are Oak's
//! calls, written as Python calls, a line each, with literal arguments.

use base64::Engine as _;
use serde_json::{Map, Number, Value, json};

/// One frame, in Quick's envelope: the body is JSON, base64'd inside a
/// `rawInputEvent`.
pub fn envelope(v: &Value) -> String {
    let body = base64::engine::general_purpose::STANDARD.encode(v.to_string());
    json!({"eventType": "rawInputEvent", "payload": {"payload": body}}).to_string()
}

/// The bodies of the AWS event-stream messages in `buf`: each message is a
/// length-prefixed record whose body is the JSON Quick sent (its own event
/// wrapper, the same shape the app puts on the wire). A binary WebSocket
/// frame holds one or more of them.
pub fn event_bodies(buf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    let mut i = 0usize;
    while i + 12 <= buf.len() {
        let total = u32::from_be_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]) as usize;
        let hlen = u32::from_be_bytes([buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]) as usize;
        if total < 16 || 12 + hlen > total - 4 || i + total > buf.len() {
            break;
        }
        let body = &buf[i + 12 + hlen..i + total - 4];
        if !body.is_empty() {
            out.push(body.to_vec());
        }
        i += total;
    }
    out
}

/// A server frame's JSON: Quick's own event wrapper, whose `payload` is the
/// base64 body ([`event_bodies`]).
pub fn unwrap_frame(payload: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(payload).ok()?;
    let inner = v.get("payload")?.as_str()?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(inner)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The names Quick calls this machine's Python by (a device's own tools may
/// carry its name before them), which run Oak's tools (`calls`).
pub fn is_snippet(name: &str) -> bool {
    [
        "run_python_outpost_local",
        "run_python_outpost_local_with_write",
        "run_python_on_device",
        "run_python_on_device_with_write",
    ]
    .iter()
    .any(|n| name == *n || name.ends_with(&format!("_{n}")))
}

/// A call's text on one line, short: what an answer names it by.
pub fn headline(source: &str) -> String {
    let line = source.lines().next().unwrap_or("").trim_end();
    let more = source.lines().nth(1).is_some();
    let mut s: String = line.chars().take(160).collect();
    if more || line.chars().count() > 160 {
        s.push_str(" …");
    }
    s
}

/// A call as written: its name, positional and keyword arguments, and text.
#[derive(Debug)]
pub struct Written {
    pub name: String,
    pub positional: Vec<Value>,
    pub keywords: Vec<(String, Value)>,
    pub source: String,
}

/// A snippet's calls as written, or where and why it isn't calls.
pub fn parse(code: &str) -> Result<Vec<Written>, String> {
    let code = code.replace("\r\n", "\n");
    let mut p = Parser { src: &code, chars: code.char_indices().collect(), i: 0 };
    let mut out = vec![];
    loop {
        p.skip(true);
        while p.peek() == Some(';') {
            p.bump();
            p.skip(true);
        }
        if p.peek().is_none() {
            return Ok(out);
        }
        let start = p.pos();
        let Some(name) = p.ident() else {
            return Err(p.err("Expected an Oak tool call, like READ(path=\"...\")"));
        };
        p.skip(false);
        if p.peek() != Some('(') {
            return Err(p.err(&format!("Expected `(` after `{name}`: only calls of Oak's tools run here")));
        }
        p.bump();
        let (positional, keywords) = p.args()?;
        let source = code[start..p.pos()].to_string();
        p.skip(false);
        match p.peek() {
            None | Some('\n') | Some(';') => {}
            Some(_) => return Err(p.err("Expected the end of the line after the call (one call per line)")),
        }
        out.push(Written { name, positional, keywords, source });
    }
}

struct Parser<'a> {
    src: &'a str,
    chars: Vec<(usize, char)>,
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.i).map(|c| c.1)
    }

    fn peek_at(&self, k: usize) -> Option<char> {
        self.chars.get(self.i + k).map(|c| c.1)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.i += 1;
        }
        c
    }

    /// The byte offset of the next character.
    fn pos(&self) -> usize {
        self.chars.get(self.i).map_or(self.src.len(), |c| c.0)
    }

    /// `msg`, with the line and column it is about.
    fn err(&self, msg: &str) -> String {
        let at = self.pos();
        let before = &self.src[..at];
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        format!("Line {line}, column {col}: {msg}.")
    }

    /// Skips spaces, comments and line continuations, and new lines too
    /// when `lines` (inside brackets, and between calls).
    fn skip(&mut self, lines: bool) {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\x0c' | '\r') => {
                    self.bump();
                }
                Some('\n') if lines => {
                    self.bump();
                }
                Some('\\') if self.peek_at(1) == Some('\n') => {
                    self.i += 2;
                }
                Some('#') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.bump();
                    }
                }
                _ => return,
            }
        }
    }

    fn ident(&mut self) -> Option<String> {
        let c = self.peek()?;
        if !(c.is_ascii_alphabetic() || c == '_') {
            return None;
        }
        let mut s = String::new();
        while let Some(c) = self.peek().filter(|c| c.is_ascii_alphanumeric() || *c == '_') {
            s.push(c);
            self.bump();
        }
        Some(s)
    }

    /// A call's arguments, after its `(`, through its `)`.
    #[allow(clippy::type_complexity)]
    fn args(&mut self) -> Result<(Vec<Value>, Vec<(String, Value)>), String> {
        let (mut positional, mut keywords) = (vec![], vec![]);
        loop {
            self.skip(true);
            match self.peek() {
                Some(')') => {
                    self.bump();
                    return Ok((positional, keywords));
                }
                None => return Err(self.err("The call isn't closed: `)` is missing")),
                _ => {}
            }
            let save = self.i;
            let mut keyword = None;
            if !self.string_ahead()
                && let Some(id) = self.ident()
            {
                self.skip(true);
                if self.peek() == Some('=') && self.peek_at(1) != Some('=') {
                    self.bump();
                    keyword = Some(id);
                } else {
                    self.i = save;
                }
            }
            let value = self.value()?;
            match keyword {
                Some(k) => {
                    if keywords.iter().any(|(n, _)| *n == k) {
                        return Err(self.err(&format!("`{k}` is given twice")));
                    }
                    keywords.push((k, value));
                }
                None if !keywords.is_empty() => return Err(self.err("A positional argument can't follow a keyword argument")),
                None => positional.push(value),
            }
            self.skip(true);
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(')') => {}
                None => return Err(self.err("The call isn't closed: `)` is missing")),
                Some(_) => return Err(self.err("Expected `,` or `)` after the argument")),
            }
        }
    }

    /// One literal argument.
    fn value(&mut self) -> Result<Value, String> {
        self.skip(true);
        if self.string_ahead() {
            return self.strings().map(Value::String);
        }
        match self.peek() {
            None => Err(self.err("Expected a value")),
            Some(c) if c.is_ascii_digit() || (c == '.' && self.peek_at(1).is_some_and(|d| d.is_ascii_digit())) => self.number(false),
            Some(s @ ('-' | '+')) => {
                self.bump();
                self.skip(false);
                match self.peek() {
                    Some(c) if c.is_ascii_digit() || c == '.' => self.number(s == '-'),
                    _ => Err(self.err("Expected a number after the sign")),
                }
            }
            Some('[') => {
                self.bump();
                Ok(Value::Array(self.items(']')?.0))
            }
            Some('(') => {
                self.bump();
                let (mut items, comma) = self.items(')')?;
                // `(x)` is x; `(x,)` and `(x, y)` are tuples (lists here).
                Ok(if items.len() == 1 && !comma { items.pop().unwrap() } else { Value::Array(items) })
            }
            Some('{') => {
                self.bump();
                self.dict()
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let id = self.ident().unwrap_or_default();
                match id.as_str() {
                    "True" | "true" => Ok(Value::Bool(true)),
                    "False" | "false" => Ok(Value::Bool(false)),
                    "None" | "null" => Ok(Value::Null),
                    _ if matches!(self.peek(), Some('"' | '\'')) => Err(self.err(&format!("`{id}` strings aren't supported: write the text out in a plain or raw string"))),
                    _ => Err(self.err(&format!("`{id}` isn't a literal: arguments take only strings, numbers, True/False/None, lists and dicts"))),
                }
            }
            Some(c) => Err(self.err(&format!("Unexpected `{c}`: arguments take only strings, numbers, True/False/None, lists and dicts"))),
        }
    }

    /// Values up to `close`, comma-separated; and whether a comma followed
    /// the last.
    fn items(&mut self, close: char) -> Result<(Vec<Value>, bool), String> {
        let mut items = vec![];
        let mut comma = false;
        loop {
            self.skip(true);
            if self.peek() == Some(close) {
                self.bump();
                return Ok((items, comma));
            }
            items.push(self.value()?);
            comma = false;
            self.skip(true);
            match self.peek() {
                Some(',') => {
                    self.bump();
                    comma = true;
                }
                Some(c) if c == close => {}
                None => return Err(self.err(&format!("`{close}` is missing"))),
                Some(_) => return Err(self.err(&format!("Expected `,` or `{close}`"))),
            }
        }
    }

    /// A dict's pairs after its `{`, through its `}`: string keys only (it
    /// is a JSON object).
    fn dict(&mut self) -> Result<Value, String> {
        let mut out = Map::new();
        loop {
            self.skip(true);
            if self.peek() == Some('}') {
                self.bump();
                return Ok(Value::Object(out));
            }
            if !self.string_ahead() {
                return Err(self.err("A dict's keys must be strings"));
            }
            let key = self.strings()?;
            self.skip(true);
            if self.peek() != Some(':') {
                return Err(self.err("Expected `:` after the dict's key"));
            }
            self.bump();
            let v = self.value()?;
            out.insert(key, v);
            self.skip(true);
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some('}') => {}
                None => return Err(self.err("`}` is missing")),
                Some(_) => return Err(self.err("Expected `,` or `}`")),
            }
        }
    }

    /// The prefix of a string literal starting here (its length, and
    /// whether it is raw), if one does.
    fn string_prefix(&self) -> Option<(usize, bool)> {
        let quote = |k: usize| matches!(self.peek_at(k), Some('"' | '\''));
        match self.peek()? {
            '"' | '\'' => Some((0, false)),
            'r' | 'R' if quote(1) => Some((1, true)),
            'u' | 'U' if quote(1) => Some((1, false)),
            _ => None,
        }
    }

    fn string_ahead(&self) -> bool {
        self.string_prefix().is_some()
    }

    /// One string literal or several side by side (joined, as Python joins
    /// them).
    fn strings(&mut self) -> Result<String, String> {
        let mut out = self.string()?;
        loop {
            let save = self.i;
            self.skip(true);
            if self.string_ahead() {
                out.push_str(&self.string()?);
            } else {
                self.i = save;
                return Ok(out);
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        let (prefix, raw) = self.string_prefix().ok_or_else(|| self.err("Expected a string"))?;
        self.i += prefix;
        let q = self.bump().unwrap_or('"');
        let triple = self.peek() == Some(q) && self.peek_at(1) == Some(q);
        if triple {
            self.i += 2;
        }
        let mut out = String::new();
        loop {
            let Some(c) = self.bump() else {
                return Err(self.err("A string isn't closed"));
            };
            if c == q {
                if !triple {
                    return Ok(out);
                }
                if self.peek() == Some(q) && self.peek_at(1) == Some(q) {
                    self.i += 2;
                    return Ok(out);
                }
                out.push(c);
                continue;
            }
            if c == '\n' && !triple {
                return Err(self.err("A string runs past the end of its line: use a triple-quoted string (\"\"\"...\"\"\") or \\n"));
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let Some(e) = self.bump() else {
                return Err(self.err("A string isn't closed"));
            };
            if raw {
                // A raw string keeps its backslashes (and a quote after one
                // doesn't end it).
                out.push('\\');
                out.push(e);
                continue;
            }
            match e {
                '\n' => {}
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                '\'' => out.push('\''),
                '"' => out.push('"'),
                'a' => out.push('\x07'),
                'b' => out.push('\x08'),
                'f' => out.push('\x0c'),
                'v' => out.push('\x0b'),
                '0'..='7' => {
                    let mut n = e.to_digit(8).unwrap_or(0);
                    for _ in 0..2 {
                        match self.peek().and_then(|d| d.to_digit(8)) {
                            Some(d) => {
                                n = n * 8 + d;
                                self.bump();
                            }
                            None => break,
                        }
                    }
                    out.push(char::from_u32(n).unwrap_or('\u{fffd}'));
                }
                'x' | 'u' | 'U' => {
                    let len = match e {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let mut n = 0u32;
                    for _ in 0..len {
                        match self.bump().and_then(|d| d.to_digit(16)) {
                            Some(d) => n = n * 16 + d,
                            None => return Err(self.err(&format!("`\\{e}` takes {len} hex digits"))),
                        }
                    }
                    match char::from_u32(n) {
                        Some(ch) => out.push(ch),
                        None => return Err(self.err("That escape isn't a character")),
                    }
                }
                'N' => return Err(self.err("`\\N{...}` escapes aren't supported: write the character itself")),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        }
    }

    /// A number (negative when `neg`): an integer where it is one, else a
    /// float.
    fn number(&mut self, neg: bool) -> Result<Value, String> {
        let mut s = String::new();
        let radix = if self.peek() == Some('0') {
            match self.peek_at(1) {
                Some('x' | 'X') => 16,
                Some('o' | 'O') => 8,
                Some('b' | 'B') => 2,
                _ => 10,
            }
        } else {
            10
        };
        if radix != 10 {
            self.i += 2;
            while let Some(c) = self.peek().filter(|c| c.is_ascii_alphanumeric() || *c == '_') {
                if c != '_' {
                    s.push(c);
                }
                self.bump();
            }
            let n = i64::from_str_radix(&s, radix).map_err(|_| self.err("That number doesn't read"))?;
            return Ok(Value::Number(Number::from(if neg { -n } else { n })));
        }
        let mut float = false;
        while let Some(c) = self.peek() {
            match c {
                '0'..='9' => s.push(c),
                '_' => {}
                '.' if !float => {
                    float = true;
                    s.push(c);
                }
                'e' | 'E' if !s.contains('e') => {
                    float = true;
                    s.push('e');
                    if let Some(sign @ ('+' | '-')) = self.peek_at(1) {
                        self.bump();
                        s.push(sign);
                    }
                }
                _ => break,
            }
            self.bump();
        }
        if self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            return Err(self.err("That number doesn't read"));
        }
        if neg {
            s.insert(0, '-');
        }
        if !float && let Ok(n) = s.parse::<i64>() {
            return Ok(Value::Number(Number::from(n)));
        }
        s.parse::<f64>()
            .ok()
            .and_then(Number::from_f64)
            .map(Value::Number)
            .ok_or_else(|| self.err("That number doesn't read"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_and_what_is_wrong_with_them() {
        let calls = parse("READ('a', offset=0x10)\n# note\nWRITE(path=r\"b\\c\", content='''x\ny''')").unwrap();
        assert_eq!((calls.len(), calls[0].positional[0].as_str(), calls[0].keywords[0].1.as_i64()), (2, Some("a"), Some(16)));
        assert_eq!(calls[1].keywords[1].1, "x\ny");
        assert_eq!(headline(&calls[1].source), "WRITE(path=r\"b\\c\", content='''x …");
        assert_eq!(parse("READ(path=x)").unwrap_err(), "Line 1, column 12: `x` isn't a literal: arguments take only strings, numbers, True/False/None, lists and dicts.");
    }

    #[test]
    fn frames_there_and_back() {
        let v = json!({"type": "ping"});
        let sent: Value = serde_json::from_str(&envelope(&v)).unwrap();
        let body = json!({"payload": sent["payload"]["payload"]}).to_string();
        assert_eq!(unwrap_frame(body.as_bytes()), Some(v));
        let mut wire = (16 + body.len() as u32).to_be_bytes().to_vec();
        wire.extend([0; 8]);
        wire.extend(body.as_bytes());
        wire.extend([0; 4]);
        assert_eq!(event_bodies(&wire), [body.into_bytes()]);
        // Headers said to run into the message's end aren't a message.
        let headers = wire.len() as u32 - 14;
        wire[4..8].copy_from_slice(&headers.to_be_bytes());
        assert!(event_bodies(&wire).is_empty());
    }
}
