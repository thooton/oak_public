//! Switching a conversation between providers mid-conversation, above all
//! AWS Quick and Claude, back and forth: what each request carries, what
//! state survives the switch and what gives way to it.

use super::tests::idle_worker;
use super::*;

const CLAUDE: &str = "claude-opus-5-5";
const QUICK: &str = "smart";

fn user(t: &str) -> Value {
    json!({"role": "user", "content": [oak::text(t)]})
}

/// A reply as `by`'s model wrote it.
fn reply(by: api::Provider, blocks: Vec<Value>) -> Value {
    let mut blocks = blocks;
    mark_by(&mut blocks, Some(by));
    json!({"role": "assistant", "content": blocks})
}

fn all_text(v: &[Value]) -> String {
    serde_json::to_string(v).unwrap()
}


fn switch(s: &Session, p: api::Provider, m: &str) {
    let mut c = s.conv.lock().unwrap();
    apply_command(&mut c, Command::Model(p, m.into()));
}

/// Claude -> Quick -> Claude -> Quick -> Claude: each request goes to the
/// model picked, with what that provider takes. Quick hears what Claude did
/// since its own last reply (and nothing twice), on the same thread every
/// time; Claude never gets Quick's own snippet calls or its recovery
/// prompts; the effort and Quick's thread outlive every switch.
#[test]
fn alternating_quick_and_claude_keeps_every_request_whole() {
    use crate::quick::{QUIET_KEY, recovery};
    let thread = recovery::Session { account: "switch-account".into(), thread: "switch-thread".into(), ..Default::default() };
    let (w, s) = idle_worker("switch-alternate", Conversation {
        provider: Some(api::Provider::Claude),
        model: CLAUDE.into(),
        effort: "high".into(),
        messages: vec![user("Build the parser")].into(),
        ..Default::default()
    });
    let claude_turn = |s: &Session, n: usize| {
        let mut c = s.conv.lock().unwrap();
        let id = format!("toolu_c{n}");
        c.messages.push(reply(api::Provider::Claude, vec![
            oak::text(&format!("Claude step {n}")),
            json!({"type": "tool_call", "id": id, "name": "READ", "input": {"path": "a.rs"}}),
        ]));
        c.messages.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": id, "content": format!("claude result {n}")}]}));
        c.messages.push(reply(api::Provider::Claude, vec![oak::text(&format!("Claude done {n}"))]));
    };
    let quick_turn = |s: &Session, n: usize| {
        let mut c = s.conv.lock().unwrap();
        let (snip, inner) = (format!("snip{n}"), format!("q{n}"));
        c.messages.push(reply(api::Provider::Quick, vec![
            oak::text(&format!("Quick step {n}")),
            json!({"type": "tool_call", "id": snip, "name": "run_python_on_device", QUIET_KEY: true, "input": {"code": "READ(path=\"b.rs\")"}}),
            json!({"type": "tool_call", "id": inner, "name": "READ", "input": {"path": "b.rs"}}),
        ]));
        c.messages.push(json!({"role": "user", "content": [
            {"type": "tool_result", "call_id": snip, "content": "snippet ran"},
            {"type": "tool_result", "call_id": inner, "content": format!("quick result {n}")},
        ]}));
        c.quick_session = Some(thread.clone());
    };
    let ask = |s: &Session, t: &str| s.conv.lock().unwrap().messages.push(user(t));

    claude_turn(&s, 1);
    for round in 1..=3 {
        // To Quick: it hears Claude's turn since its own last reply.
        ask(&s, &format!("quick round {round}"));
        switch(&s, api::Provider::Quick, QUICK);
        let (req, ..) = w.request_body();
        assert_eq!((req.provider, req.model.as_str()), (api::Provider::Quick, QUICK));
        assert_eq!(crate::quick::new_user_text(&req).as_deref(), Some(format!("quick round {round}").as_str()));
        let unseen = all_text(&req.unseen);
        assert!(unseen.contains(&format!("Claude done {round}")) && unseen.contains(&format!("claude result {round}")), "round {round}: {unseen}");
        if round > 1 {
            assert!(!unseen.contains(&format!("Quick step {}", round - 1)), "Quick's own reply isn't sent back to it: {unseen}");
            assert!(!unseen.contains(&format!("Claude done {}", round - 1)), "nor what it heard before: {unseen}");
            assert_eq!(req.quick_session.as_ref(), Some(&thread), "the same thread every time");
        }
        quick_turn(&s, round);

        // Back to Claude: the whole conversation, Quick's snippets out.
        ask(&s, &format!("claude round {round}"));
        switch(&s, api::Provider::Claude, CLAUDE);
        let (req, ..) = w.request_body();
        assert_eq!((req.provider, req.model.as_str()), (api::Provider::Claude, CLAUDE));
        assert!(req.quick_session.is_none() && req.unseen.is_empty());
        assert_eq!(req.effort.as_deref(), Some("high"), "the effort outlives the switches");
        let sent = all_text(&req.messages);
        assert!(!sent.contains("run_python_on_device") && !sent.contains("snippet ran"), "round {round}: {sent}");
        for n in 1..=round {
            assert!(sent.contains(&format!("quick result {n}")) && sent.contains(&format!("Quick step {n}")), "Quick's work reaches Claude: {sent}");
        }
        // Every call has its result, right after it.
        for (k, m) in req.messages.iter().enumerate().filter(|(_, m)| m["role"] == "assistant") {
            for call in m["content"].as_array().unwrap().iter().filter(|b| oak::is_call(b)) {
                let next = &req.messages[k + 1];
                assert!(next["content"].as_array().unwrap().iter().any(|b| b["call_id"] == call["id"]), "{call} unanswered");
            }
        }
        assert_eq!(req.messages.last().unwrap()["role"], "user");
        claude_turn(&s, round + 1);
    }
    assert_eq!(s.conv.lock().unwrap().quick_session, Some(thread));
}


/// A conversation past what one summary request on the new model can hold
/// (Quick has no summaries; another model's window may be bigger) is
/// summarized in parts: each cut at the latest boundary that fits, the
/// next summary taking on from it, till the kept part is what the
/// settings keep.
#[test]
fn a_conversation_past_the_new_window_is_summarized_in_parts() {
    // 40 turns of about 10k tokens each.
    let big = "x".repeat(40_000);
    let mut m = vec![];
    for i in 0..40 {
        m.push(user(&format!("turn {i} {big}")));
        m.push(json!({"role": "assistant", "content": [oak::text(&format!("reply {i}"))]}));
    }
    m.push(user("now"));
    let total = rolling::estimate(m.iter().map(rolling::chars).sum());
    let keep = 40_000;
    let whole = rolling::plan_within(&m, 0, 0, total, &[], keep, 10_000, false, u64::MAX).unwrap();
    assert!(whole.before > 300_000, "{}", whole.before);
    let cap = 150_000;
    let first = rolling::plan_within(&m, 0, 0, total, &[], keep, 10_000, false, cap).unwrap();
    assert!(first.before <= cap && first.before > cap - 20_000, "as much as fits: {}", first.before);
    assert!(first.cut < whole.cut && (m[first.cut]["role"] == "user" || m[first.cut]["role"] == "assistant"));
    // Within the cap the plan is the same as without one.
    assert_eq!(rolling::plan_within(&m, 0, 0, total, &[], keep, 10_000, false, whole.before), Some(whole));
    // Nothing that fits: no plan.
    assert_eq!(rolling::plan_within(&m, 0, 0, total, &[], keep, 10_000, false, 1_000), None);
    // The cap is the model's window's three quarters.
    api::list_for_test("claude-listed-here", 200_000);
    assert_eq!(rolling::summary_cap("claude-listed-here"), 150_000);
}


/// Claude -> Quick -> Claude: what Claude cached lives on at Anthropic, so
/// back on the same model the cache state comes back as it was (its hour's
/// entry anchored and read, not written again). Another Claude model, or
/// Quick itself, starts cold; Quick's requests leave Claude's state alone.
#[test]
fn claudes_cache_outlives_a_detour_to_quick() {
    use crate::cache_ttl::Choice;
    let mut c = Conversation {
        id: "switch-cache".into(),
        provider: Some(api::Provider::Claude),
        model: CLAUDE.into(),
        ..Default::default()
    };
    let now = api::now_ms();
    c.cache.record(now, Choice { ttl: oak::Ttl::OneHour, anchor: None }, 50_000, 10, 0);
    let claude = c.cache.clone();
    assert!(claude.hour.is_some());
    apply_command(&mut c, Command::Model(api::Provider::Quick, QUICK.into()));
    assert!(c.cache.hour.is_none() && c.cache.last.is_none(), "Quick has none of it");
    // A Quick reply is recorded in Quick's state.
    c.cache.record(now + 1_000, Choice { ttl: oak::Ttl::FiveMinutes, anchor: None }, 80_000, 12, 0);
    apply_command(&mut c, Command::Model(api::Provider::Quick, "fast".into()));
    apply_command(&mut c, Command::Model(api::Provider::Claude, CLAUDE.into()));
    assert_eq!(c.cache, claude, "back on the model that cached it");
    let choice = c.cache.choose(now + 120_000, 55_000, 0, 120_000);
    assert!(choice.ttl == oak::Ttl::OneHour || choice.anchor == Some(9), "the hour's entry is used: {choice:?}");
    // To another Claude model and back: cold there, its own state back here.
    apply_command(&mut c, Command::Model(api::Provider::Claude, "claude-sonnet-5-5".into()));
    assert!(c.cache.hour.is_none());
    apply_command(&mut c, Command::Model(api::Provider::Claude, CLAUDE.into()));
    assert_eq!(c.cache, claude);
    // An effort set while away is another cache for a model whose effort
    // can't change per message (claude-sonnet-5 here), and the same one
    // where it can.
    let old = "claude-sonnet-5";
    assert!(!crate::prefix::supports_effort(old));
    apply_command(&mut c, Command::Model(api::Provider::Claude, old.into()));
    c.cache = claude.clone();
    apply_command(&mut c, Command::Model(api::Provider::Quick, QUICK.into()));
    apply_command(&mut c, Command::Effort("low".into()));
    apply_command(&mut c, Command::Model(api::Provider::Claude, old.into()));
    assert!(c.cache.hour.is_none() && c.cache.cold, "another effort, another cache");
    apply_command(&mut c, Command::Model(api::Provider::Claude, CLAUDE.into()));
    c.cache = claude.clone();
    apply_command(&mut c, Command::Model(api::Provider::Quick, QUICK.into()));
    apply_command(&mut c, Command::Effort("max".into()));
    apply_command(&mut c, Command::Model(api::Provider::Claude, CLAUDE.into()));
    assert_eq!(c.cache, claude, "per-message effort: the same cache");
    // Quick, then another Claude model: cold; the first model's state stays for later.
    apply_command(&mut c, Command::Model(api::Provider::Quick, QUICK.into()));
    apply_command(&mut c, Command::Model(api::Provider::Claude, "claude-sonnet-5-5".into()));
    assert!(c.cache.hour.is_none() && c.cache.cold);
}
