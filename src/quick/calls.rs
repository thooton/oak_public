//! Oak's own tools through Quick's device Python. Quick's agent runs code on
//! this machine with `run_python_outpost_local` (`run_python_on_device` to it);
//! here that tool takes Oak tool calls instead of Python: one or more calls
//! written as Python calls, a line each, with literal arguments only
//! (`READ(path="src/main.rs")`). They are read here (`snippet`), the
//! conversation's own agent runs them as it runs any model's calls, in
//! order, the read-only ones together (`turn::run_oak_alive`), and Quick
//! gets each one's result, in order (`answer`). Nothing else of Python runs:
//! no names, expressions, imports or statements, so a snippet is exactly the
//! calls it shows.

use sha2::{Digest, Sha256};
use oak_core::quick::{Written, headline, parse};
use serde_json::{Map, Value};

/// One Oak call of a snippet: the tool as Oak runs it, its input, and the
/// snippet's text of it (what Quick's answer names it by).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OakCall {
    pub name: String,
    pub input: Value,
    pub source: String,
}

/// What a snippet that isn't Oak calls is told, after what was wrong.
pub(crate) const HOW: &str = "On this device (Oak, the coding app on the user's computer, in place of Quick's desktop app) a snippet is either plain Python, which runs on the user's machine as usual, in the working folder, or only Oak's tool calls: one or more lines like READ(path=\"src/main.rs\") or EXECUTE(command=\"cargo test\", summary=\"Run the tests\"), with literal arguments (strings, numbers, True/False/None, lists and dicts), run in the order written (the read-only ones at the same time). The two don't mix in one snippet (Oak's tools aren't Python functions).";

/// A snippet with no call of Oak's tools in it, as Oak runs it: plain
/// Python, on the user's machine in the working folder, through Oak's
/// EXECUTE (shown and run as any command is). Quick's agent goes by its own
/// description of the tool (real Python) and tries Python first: refused,
/// it took the tool's Oak calls for a trick.
pub(crate) fn as_python(code: &str, tools: &[Value]) -> Option<OakCall> {
    let names: Vec<String> = tools
        .iter()
        .filter_map(|d| d["name"].as_str().map(String::from))
        .chain(crate::tools::tool_names())
        .collect();
    let calls_oak = names.iter().any(|n| {
        code.match_indices(n.as_str()).any(|(i, _)| {
            let before = code[..i].chars().next_back();
            let after = code[i + n.len()..].trim_start().starts_with('(');
            after && !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.')
        })
    });
    if calls_oak || code.trim().is_empty() {
        return None;
    }
    // In a file, so the command is the same for any shell (Oak's EXECUTE
    // is Git Bash; a turn no agent reads runs cmd on Windows).
    let dir = std::env::temp_dir().join("oak-quick-python");
    let _ = std::fs::create_dir_all(&dir);
    let digest = Sha256::digest(code.as_bytes());
    let file = dir.join(format!("snippet-{}.py", digest.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()));
    std::fs::write(&file, code).ok()?;
    let python = if cfg!(windows) { "python" } else { "python3" };
    let path = file.to_string_lossy().replace('\\', "/");
    // (Quoted only when it must be: a turn no agent reads gives the command
    // to cmd as an argument, whose quotes Rust escapes in a way cmd doesn't read.)
    let path = if path.contains(' ') { format!("\"{path}\"") } else { path };
    let command = format!("{python} -X utf8 {path}");
    Some(OakCall {
        name: "EXECUTE".into(),
        input: serde_json::json!({"command": command, "summary": "Run Quick's Python snippet", "timeout": 300}),
        source: code.to_string(),
    })
}

/// The tools Quick can't call through a snippet: ASK waits for the reply's
/// end, which a turn waiting on its result never reaches.
const NOT_HERE: [&str; 2] = ["ASK", "REQUEST_ASK"];

/// Whether `name` is a tool Quick may be offered and call here.
pub(crate) fn offered(name: &str) -> bool {
    !NOT_HERE.contains(&name)
}

/// A snippet's calls, each named as Oak runs it (matched to `tools`, Oak's
/// definitions, in any case), its positional arguments given the names of
/// the tool's required fields in order. Fails, with what was wrong and how a
/// snippet looks, before anything runs.
pub(crate) fn snippet(code: &str, tools: &[Value]) -> Result<Vec<OakCall>, String> {
    calls_in(code, tools, HOW, offered)
}

/// `snippet` for another agent's way in (Freebuff's run_terminal_command:
/// `freebuff_tools`): what a mistake is followed by (`how`), and which
/// tools may be called (`allowed`).
pub(crate) fn calls_in(code: &str, tools: &[Value], how: &str, allowed: fn(&str) -> bool) -> Result<Vec<OakCall>, String> {
    let raw = parse(code).map_err(|e| format!("{e}\n\n{how}"))?;
    if raw.is_empty() {
        return Err(format!("The snippet makes no calls.\n\n{how}"));
    }
    raw.into_iter().map(|c| resolve(c, tools, how, allowed)).collect()
}

fn resolve(c: Written, tools: &[Value], how: &str, allowed: fn(&str) -> bool) -> Result<OakCall, String> {
    let def = tools.iter().find(|d| d["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&c.name)));
    let name = match def {
        Some(d) => d["name"].as_str().unwrap_or(&c.name).to_string(),
        None => match crate::tools::tool_names().into_iter().find(|n| n.eq_ignore_ascii_case(&c.name)) {
            Some(n) => n,
            // A kit's or a protocol's tool loaded since (Oak names them in
            // capitals, MCP's tools `mcp__…`): Oak's agent says if it isn't.
            None if c.name.starts_with("mcp__") || c.name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') => c.name.clone(),
            None => {
                let names: Vec<&str> = tools.iter().filter_map(|d| d["name"].as_str()).filter(|n| allowed(n)).collect();
                return Err(format!("`{}` isn't one of Oak's tools. They are: {}.\n\n{how}", c.name, names.join(", ")));
            }
        },
    };
    if !allowed(&name) {
        return Err(format!("{name} isn't available through this tool: ask the user in your reply instead, with a decision card (Oak asks its questions with ASK)."));
    }
    let mut input = Map::new();
    if !c.positional.is_empty() {
        let order: Vec<String> = def
            .and_then(|d| d["input_schema"]["required"].as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if c.positional.len() > order.len() {
            let takes = if order.is_empty() { "no positional arguments".to_string() } else { format!("at most {} positional ({})", order.len(), order.join(", ")) };
            return Err(format!("{name} takes {takes}: give the others by name, as in {name}(path=\"...\")."));
        }
        for (k, v) in order.into_iter().zip(c.positional) {
            input.insert(k, v);
        }
    }
    for (k, v) in c.keywords {
        if input.contains_key(&k) {
            return Err(format!("{name} got `{k}` twice."));
        }
        input.insert(k, v);
    }
    Ok(OakCall { name, input: Value::Object(input), source: c.source })
}

/// What a call's `tool_result` block says, as text for Quick (an image it
/// can't be handed is named instead); Err when the call failed.
pub(crate) fn result_text(r: &Value) -> Result<String, String> {
    let text = match &r["content"] {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().unwrap_or("").to_string(),
                Some("image") => "[An image: Oak shows it to the user, but it can't be passed to you through this tool.]".to_string(),
                _ => b.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    if r["is_error"].as_bool() == Some(true) { Err(text) } else { Ok(text) }
}

/// Quick's answer for a snippet: a lone call's result as it is; several
/// calls' each under the call's own line, in order (a failed one marked so).
pub(crate) fn answer(calls: &[OakCall], results: &[Result<String, String>]) -> Result<String, String> {
    if let ([_], [only]) = (calls, results) {
        return only.clone();
    }
    let n = calls.len();
    let mut out = String::new();
    for (k, (c, r)) in calls.iter().zip(results).enumerate() {
        if k > 0 {
            out.push_str("\n\n");
        }
        out.push_str(&format!("[{}/{n}] {}\n", k + 1, headline(&c.source)));
        match r {
            Ok(s) => out.push_str(s),
            Err(e) => {
                out.push_str("Error: ");
                out.push_str(e);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn defs() -> Vec<Value> {
        vec![
            json!({"name": "READ", "description": "", "input_schema": {"type": "object", "properties": {"path": {}, "offset": {}}, "required": ["path"]}}),
            json!({"name": "WRITE", "description": "", "input_schema": {"type": "object", "properties": {"path": {}, "content": {}}, "required": ["path", "content"]}}),
            json!({"name": "EXECUTE", "description": "", "input_schema": {"type": "object", "properties": {"command": {}}, "required": ["command"]}}),
            json!({"name": "TASK", "description": "", "input_schema": {"type": "object", "properties": {"action": {}}, "required": ["action"]}}),
            json!({"name": "ASK", "description": "", "input_schema": {"type": "object", "properties": {}, "required": []}}),
        ]
    }

    /// A snippet with none of Oak's calls is Python, run through EXECUTE;
    /// one that calls Oak's tools stays Oak's (and is refused if it isn't
    /// only calls).
    #[test]
    fn plain_python_runs_through_execute() {
        let py = as_python("import os\nprint(os.getcwd())", &defs()).unwrap();
        assert_eq!(py.name, "EXECUTE");
        let command = py.input["command"].as_str().unwrap();
        let file = command.split(" -X utf8 ").nth(1).unwrap().trim_matches('"');
        assert_eq!(std::fs::read_to_string(file).unwrap(), "import os\nprint(os.getcwd())");
        assert!(as_python("x = READ(path='a')", &defs()).is_none());
        assert!(as_python("print(1)\nEXECUTE (command='ls')", &defs()).is_none());
        // (A snippet of only calls is Oak's in any case, before this; in
        // Python, `search(...)` may well be the script's own function.)
        assert!(as_python("def search(q):\n    return q\nprint(search('x'))", &defs()).is_some());
        assert!(as_python("obj.READ(1)\nmy_READ(2)", &defs()).is_some(), "not Oak's: a method, another name");
        assert!(as_python("  \n", &defs()).is_none());
    }

    #[test]
    fn calls_read_as_oaks_tools_with_their_inputs() {
        let code = "READ(path='src/a.rs', offset=10)\r\nwrite(\"b.txt\", content=\"\"\"line 1\nit's \"quoted\"\n\"\"\")  # a comment\n\nTASK('wait', id=3, timeout=1.5e2); EXECUTE(command=r'rg \\bfoo\\b -n', env={'A': [1, -2, True, None, 0x1F]})\n";
        let calls = snippet(code, &defs()).unwrap();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0].name, "READ");
        assert_eq!(calls[0].input, json!({"path": "src/a.rs", "offset": 10}));
        assert_eq!(calls[1].name, "WRITE");
        assert_eq!(calls[1].input, json!({"path": "b.txt", "content": "line 1\nit's \"quoted\"\n"}));
        assert_eq!(calls[2].input, json!({"action": "wait", "id": 3, "timeout": 150.0}));
        assert_eq!(calls[3].input, json!({"command": "rg \\bfoo\\b -n", "env": {"A": [1, -2, true, null, 31]}}));
        assert_eq!(calls[0].source, "READ(path='src/a.rs', offset=10)");
    }

    #[test]
    fn strings_read_as_python_reads_them() {
        let one = |s: &str| snippet(&format!("READ(path={s})"), &defs()).unwrap()[0].input["path"].clone();
        assert_eq!(one(r#""a\tb\n\\\x41\u00e9\101""#), json!("a\tb\n\\AéA"));
        assert_eq!(one("'a' \"b\"\n            'c'"), json!("abc"));
        assert_eq!(one(r#"r"C:\new\x""#), json!(r"C:\new\x"));
        assert_eq!(one(r#"r'it\'s'"#), json!(r"it\'s"));
        assert_eq!(one("'''x'y''z'''"), json!("x'y''z"));
        assert_eq!(one("'a\\\nb'"), json!("ab"));
        assert_eq!(one(r#"'\q'"#), json!("\\q"));
        assert_eq!(one("('only')"), json!("only"));
        assert_eq!(one("'naïve ✓'"), json!("naïve ✓"));
        assert_eq!(snippet("READ(path=('a', 'b',))", &defs()).unwrap()[0].input["path"], json!(["a", "b"]));
    }

    #[test]
    fn anything_but_calls_is_refused_before_running() {
        for bad in [
            "import os",
            "x = READ(path='a')",
            "READ(path=open('a'))",
            "READ(path=f'{x}')",
            "READ(path='a') READ(path='b')",
            "READ(path='a'",
            "READ(path='a\nb')",
            "READ(path='a', path='b')",
            "READ(offset=1, 'a')",
            "print('hi')",
            "READ('a', 'b')",
            "EXECUTE(command='ls', 1 + 2)",
            "",
            "# just a comment",
        ] {
            assert!(snippet(bad, &defs()).is_err(), "{bad:?} should be refused");
        }
        let e = snippet("READ(path='a'\n", &defs()).unwrap_err();
        assert!(e.starts_with("Line 2"), "{e}");
        assert!(e.contains(HOW), "{e}");
        assert!(snippet("print('hi')", &defs()).unwrap_err().contains("`print` isn't one of Oak's tools. They are: READ, WRITE, EXECUTE, TASK."));
        assert!(snippet("ASK(questions=[])", &defs()).unwrap_err().contains("ASK isn't available"));
    }

    #[test]
    fn a_tool_loaded_since_passes_through_by_its_name() {
        let extra = if crate::tools::LEAN { "web(action='search')" } else { "note(action='new')" };
        let calls = snippet(&format!("BROWSER(action='open')\nmcp__blender__run(code='x')\n{extra}"), &defs()).unwrap();
        assert_eq!(calls[0].name, "BROWSER");
        assert_eq!(calls[1].name, "mcp__blender__run");
        assert_eq!(calls[2].name, if crate::tools::LEAN { "WEB" } else { "NOTE" });
    }

    #[test]
    fn an_answer_has_each_calls_result_in_order() {
        let calls = snippet("READ(path='a')\nEXECUTE(command='false')", &defs()).unwrap();
        let a = answer(&calls, &[Ok("one".into()), Err("exit 1".into())]).unwrap();
        assert_eq!(a, "[1/2] READ(path='a')\none\n\n[2/2] EXECUTE(command='false')\nError: exit 1");
        assert_eq!(answer(&calls[..1], &[Err("no".into())]), Err("no".into()));
        let r = json!({"type": "tool_result", "call_id": "x", "content": [{"type": "text", "text": "t"}, {"type": "image"}], "is_error": false});
        assert!(result_text(&r).unwrap().starts_with("t\n[An image"));
        assert_eq!(result_text(&json!({"content": "bad", "is_error": true})), Err("bad".into()));
    }
}
