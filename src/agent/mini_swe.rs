//! A local coding harness modeled on mini-SWE-agent v2's interactive CLI.

use super::*;

pub(crate) const SYSTEM: &str = "You are a helpful assistant that can interact with a computer.";
pub(crate) const TOOL: &str = "bash";
pub(crate) const POLICY_TOOL: &str = "EXECUTE";
const SUBMIT: &str = "echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT";
const SUBMITTED: &str = "_oak_mini_submitted";
const TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const MAX_FORMAT_ERRORS: u8 = 3;
pub(super) const FORMAT_ERROR: &str = "Tool call error: Every response must include a bash tool call with {\"command\": \"your command\"}. To finish, call bash with `echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT` alone.";

pub(crate) fn refuses_provider(provider: api::Provider) -> Option<String> {
    matches!(
        provider,
        api::Provider::Quick | api::Provider::Freebuff | api::Provider::Plugin
    )
    .then(|| {
        format!(
            "{} doesn't support Oak's Mini SWE harness. Pick another provider.",
            provider.name()
        )
    })
}

pub(super) fn definitions(policy: &tools::Policy) -> Vec<Value> {
    if !policy.allows(POLICY_TOOL) {
        return vec![];
    }
    vec![json!({
        "name": TOOL,
        "description": "Execute a bash command",
        "input_schema": {
            "type": "object",
            "properties": {"command": {"type": "string", "description": "The bash command to execute"}},
            "required": ["command"]
        }
    })]
}

/// Render the instance prompt for the wire, not the visible/saved user text.
/// If smart context already replaced the original issue, keep the workflow
/// alongside the summary instead of treating the summary as a fresh issue.
pub(super) fn brief(c: &Conversation, messages: &mut [Value]) {
    let Some(content) = messages
        .first_mut()
        .filter(|m| m["role"] == "user")
        .and_then(|m| m["content"].as_array_mut())
    else {
        return;
    };
    if c.rolling.base() == 0 {
        if let Some(first) = content.first_mut().filter(|b| b["type"] == "text") {
            first["text"] = json!(format!(
                "Please solve this issue: {}",
                first["text"].as_str().unwrap_or("")
            ));
        } else {
            content.insert(0, oak::text("Please solve this issue:"));
        }
    }
    let shell = if cfg!(windows) {
        "Git Bash on Windows"
    } else {
        "Bash on Linux"
    };
    content.push(oak::text(&format!(
        "You can execute bash commands and edit files to implement the necessary changes.\n\n\
         ## Recommended workflow\n\
         1. Find and read the relevant code.\n\
         2. Reproduce the issue.\n\
         3. Edit the source to resolve it.\n\
         4. Verify the fix and test edge cases.\n\
         5. Briefly summarize what changed and what you verified in the reply that submits the task.\n\n\
         ## Command execution\n\
         Include a brief note about what you are doing and at least one native `bash` tool call in every reply.\n\
         Example call: {{\"command\": \"ls -la\"}}. Use non-interactive commands.\n\
         Every command starts in a fresh shell in the selected folder ({shell}, {}). Directory and environment changes do not persist.\n\
         Bash returns JSON with an exit code and combined stdout and stderr. Commands time out after 30 seconds.\n\
         To finish, call `bash` with `{SUBMIT}`. Do not combine it with another command or tool call. After submitting, this turn ends.",
        std::env::consts::ARCH,
    )));
}

fn command(call: &Value) -> Option<&str> {
    (call["name"] == TOOL && call.get("_oak_raw").is_none())
        .then(|| call["input"]["command"].as_str())
        .flatten()
        .filter(|s| !s.trim().is_empty())
}

pub(super) fn malformed(calls: &[Value]) -> bool {
    calls
        .iter()
        .any(|c| command(c).is_none() || (calls.len() != 1 && is_submission(c)))
}

pub(super) fn is_submission(call: &Value) -> bool {
    command(call).is_some_and(|s| s.trim() == SUBMIT)
}

pub(super) fn submitted(c: &Conversation, calls: &[Value]) -> bool {
    let [call] = calls else {
        return false;
    };
    is_submission(call)
        && c.messages
            .last()
            .and_then(|m| m["content"].as_array())
            .is_some_and(|blocks| {
                blocks.iter().any(|b| {
                    b["type"] == "tool_result" && b["call_id"] == call["id"] && b[SUBMITTED] == true
                })
            })
}

fn observation(code: i32, output: &str, exception: Option<&str>) -> Value {
    let count = output.chars().count();
    let mut result = if count < 10_000 {
        json!({"returncode": code, "output": output})
    } else {
        let head = output.char_indices().nth(5_000).unwrap().0;
        let tail = output.char_indices().rev().nth(4_999).unwrap().0;
        json!({"returncode": code, "output_head": &output[..head], "output_tail": &output[tail..],
            "elided_chars": count - 10_000, "warning": "Output too long."})
    };
    if let Some(e) = exception {
        result["exception_info"] = json!(e);
    }
    result
}

pub(super) fn error_result(call: &Value, reason: &str) -> Value {
    result_block(
        call,
        json!(observation(-1, "", Some(reason)).to_string()),
        true,
    )
}

impl Worker {
    pub(super) fn mini_bash(&self, call: &Value, stop: &str) -> (Value, bool) {
        let err = |reason: &str| (error_result(call, reason), false);
        if matches!(stop, oak::stop::MAX_TOKENS | oak::stop::CONTEXT) {
            return err(
                "The reply was cut off before the call could run. Retry with smaller input.",
            );
        }
        let Some(cmd) = command(call) else {
            return err(FORMAT_ERROR);
        };
        let folder = {
            let c = self.conv.lock().unwrap();
            if let Some(why) = c.tool_policy.refusal(POLICY_TOOL) {
                return err(&why);
            }
            c.folder.clone()
        };
        let proc = crate::sleeps::check(cmd)
            .and_then(|()| crate::guard::check(cmd, &folder))
            .and_then(|()| {
                tasks::spawn_with(
                    cmd,
                    &folder,
                    tasks::Opts {
                        env: [
                            ("MANPAGER", "cat"),
                            ("LESS", "-R"),
                            ("PIP_PROGRESS_BAR", "off"),
                            ("TQDM_DISABLE", "1"),
                        ]
                        .map(|(k, v)| (k.into(), v.into()))
                        .into(),
                        ..Default::default()
                    },
                )
            });
        let proc = match proc {
            Ok(proc) => proc,
            Err(e) => return err(&e),
        };
        let _streaming = tasks::Streaming::new(call["id"].as_str().unwrap_or_default(), &proc);
        let start = Instant::now();
        let (code, exception, interrupted) = loop {
            if let Some(code) = proc.wait_exit(Duration::from_millis(30)) {
                break (code, None, false);
            }
            let interrupted = self.stopping();
            if interrupted || start.elapsed() >= TIMEOUT {
                proc.kill();
                proc.wait_exit(Duration::from_secs(1));
                let why = if interrupted {
                    "The user stopped the command."
                } else {
                    "Command timed out after 30 seconds."
                };
                break (-1, Some(why), interrupted);
            }
            self.ctx.request_repaint();
        };
        let output = proc.raw_output();
        let output = String::from_utf8_lossy(&output);
        let mut block = result_block(
            call,
            json!(observation(code, &output, exception).to_string()),
            exception.is_some(),
        );
        if code == 0
            && is_submission(call)
            && output.trim() == "COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT"
        {
            block[SUBMITTED] = json!(true);
        }
        (block, interrupted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_swe_turn_uses_only_bash_and_stops_on_submission() {
        use super::super::tests::idle_worker;

        let (w, session) = idle_worker(
            "mini-swe",
            Conversation {
                mini_swe: true,
                model: "openai/gpt-4.1".into(),
                provider: Some(api::Provider::OpenRouter),
                custom_prompt: Some(super::super::prompt::CustomPrompt {
                    id: "unused".into(),
                    name: "Unused".into(),
                    text: "Do not send this Oak prompt".into(),
                }),
                messages: vec![json!({"role": "user", "content": [oak::text("Fix the build")]})]
                    .into(),
                ..Default::default()
            },
        );
        let call = |id: &str, name: &str, cmd: &str| {
            json!({
                "type": "tool_call", "id": id, "name": name, "input": {"command": cmd}
            })
        };
        let result = |req: &oak::Request, id: &str| -> Value {
            let b = req.messages.last().unwrap()["content"]
                .as_array()
                .unwrap()
                .iter()
                .find(|b| b["call_id"] == id)
                .unwrap();
            serde_json::from_str(b["content"].as_str().unwrap()).unwrap()
        };
        let mut steps = 0;
        std::thread::scope(|scope| {
            w.turn_loop_with(scope, |batch| {
            let (req, ..) = w.request_body();
            assert_eq!(req.system, SYSTEM);
            assert_eq!(req.tools, definitions(&tools::Policy::default()));
            assert_eq!(req.messages[0]["content"][0]["text"], "Please solve this issue: Fix the build");
            assert!(req.messages[0]["content"][1]["text"].as_str().unwrap().contains(SUBMIT));
            steps += 1;
            let blocks = match steps {
                1 => return Reply::Done(vec![oak::text("I'll start by checking the folder.")], oak::stop::END.into(), Usage::default()),
                2 => {
                    assert!(req.messages.last().unwrap().to_string().contains("Tool call error"));
                    let calls = vec![call("other", "EXECUTE", "echo not run"), call("mixed", TOOL, SUBMIT),
                        call("env", TOOL, "export OAK_MINI_TEST=dirty; printf 'out'; printf 'err' >&2; exit 7")];
                    for c in &calls { batch.add(c.clone()); }
                    batch.pump(false, "");
                    assert!(!batch.any_started(), "wait for the full reply before executing");
                    calls
                }
                3 => {
                    assert_eq!(result(&req, "other")["returncode"], -1);
                    assert_eq!(result(&req, "mixed")["returncode"], -1);
                    assert_eq!(result(&req, "env"), json!({"returncode": 7, "output": "outerr"}));
                    vec![call("fresh", TOOL, "printf '%s' \"${OAK_MINI_TEST-unset}\"")]
                }
                4 => {
                    assert_eq!(result(&req, "fresh"), json!({"returncode": 0, "output": "unset"}));
                    vec![oak::text("Checked Bash execution."), call("submitted", TOOL, SUBMIT)]
                }
                _ => panic!("Submission must not make another request"),
            };
            Reply::Done(blocks, oak::stop::TOOL_CALLS.into(), Usage::default())
        }, |_, _| unreachable!())
        });
        assert_eq!(steps, 4);
        assert!(session.live.lock().unwrap().error.is_none());
        let c = session.conv.lock().unwrap();
        assert!(c.memory.is_none());
        assert_eq!(c.messages[0]["content"][0]["text"], "Fix the build");
        assert!(submitted(&c, &[call("submitted", TOOL, SUBMIT)]));
    }

    #[test]
    fn mini_swe_protocol() {
        let mut policy = tools::Policy::default();
        assert_eq!(
            definitions(&policy)[0]["input_schema"]["required"],
            json!(["command"])
        );
        policy.set(POLICY_TOOL, false);
        assert!(definitions(&policy).is_empty());
        let call = |s: &str| json!({"name": "bash", "input": {"command": s}});
        assert!(is_submission(&call(SUBMIT)));
        assert!(!is_submission(&call(format!("{SUBMIT}; pwd").as_str())));
        let out = "é".repeat(10_001);
        let seen = observation(1, &out, None);
        assert_eq!(seen["returncode"], 1);
        assert_eq!(seen["output_head"].as_str().unwrap().chars().count(), 5_000);
        assert_eq!(seen["output_tail"].as_str().unwrap().chars().count(), 5_000);
        assert_eq!(seen["elided_chars"], 1);
        assert_eq!(
            observation(0, "", None),
            json!({"returncode": 0, "output": ""})
        );
    }
}
