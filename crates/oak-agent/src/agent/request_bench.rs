//! Opt-in request-building benchmarks.

use super::*;

/// What building a request's messages costs (with the conversation
/// locked) for a 300- and a 3000-turn conversation, before and after a
/// cold moment cleared its old tool output. Run on its own:
/// `cargo test --release bench_request_messages -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_request_messages() {
    for turns in [300usize, 3000] {
        let mut c: Conversation = serde_json::from_value(crate::frame_bench::long_conversation("1", turns)).unwrap();
        for cold in [false, true] {
            if cold {
                let Conversation { rolling, messages, .. } = &mut c;
                assert!(rolling.clear_cold(messages));
            }
            let mut v: Vec<f64> = (0..9)
                .map(|_| {
                    let t = std::time::Instant::now();
                    std::hint::black_box(request_messages(&c, &c.messages));
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            v.sort_by(f64::total_cmp);
            println!("{turns} turns{}: {:.2} ms (median of 9)", if cold { ", cold-cleared" } else { "" }, v[4]);
        }
    }
}

/// Where the time of `request_messages` goes, and what the Claude body adds,
/// on a 3000-turn conversation. Run on its own:
/// `cargo test --release bench_request_parts -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_request_parts() {
    let mut c: Conversation = serde_json::from_value(crate::frame_bench::long_conversation("1", 3000)).unwrap();
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let time = |name: &str, runs: usize, f: &mut dyn FnMut()| {
        let v: Vec<f64> = (0..runs)
            .map(|_| {
                let t = std::time::Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        println!("{name:<36} {:.2} ms (median of {runs})", median(v));
    };
    time("for_provider_since", 7, &mut || {
        std::hint::black_box(for_provider_since(&c.messages, c.provider(), quick_opened(&c)));
    });
    time("messages.clone", 7, &mut || {
        std::hint::black_box(c.messages.to_vec());
    });
    time("clone + oak::clean", 7, &mut || {
        std::hint::black_box(crate::oak::clean(c.messages.to_vec()));
    });
    time("rolling.view", 7, &mut || {
        std::hint::black_box(c.rolling.view(&c.messages));
    });
    time("request_messages", 7, &mut || {
        std::hint::black_box(request_messages(&c, &c.messages));
    });
    let msgs = request_messages(&c, &c.messages);
    let req = crate::oak::Request {
        model: "claude-sonnet-5".into(),
        max_tokens: 1000,
        system: "sys".into(),
        messages: msgs,
        thinking: true,
        ..Default::default()
    };
    time("oak::fit_call_ids", 7, &mut || {
        std::hint::black_box(crate::oak::fit_call_ids(&req.messages, 64));
    });
    time("wire_anthropic::messages", 7, &mut || {
        std::hint::black_box(crate::wire_anthropic::messages(&req.messages, "claude", true));
    });
    time("messages + pair_calls", 7, &mut || {
        let mut w = crate::wire_anthropic::messages(&req.messages, "claude", true);
        crate::wire_anthropic::pair_calls(&mut w);
        std::hint::black_box(w);
    });
    time("wire_anthropic::body", 7, &mut || {
        std::hint::black_box(crate::wire_anthropic::body(&req, "claude", true));
    });
    let Conversation { rolling, messages, .. } = &mut c;
    assert!(rolling.clear_cold(messages));
    time("cold cleared_calls", 7, &mut || {
        std::hint::black_box(c.rolling.cleared_calls(&c.messages));
    });
    time("cold rolling.view", 7, &mut || {
        std::hint::black_box(c.rolling.view(&c.messages));
    });
    time("cold request_messages", 7, &mut || {
        std::hint::black_box(request_messages(&c, &c.messages));
    });
}

/// Smart context's token counting (`chars`, `estimate`) on a 3000-turn
/// conversation and on conversations with big tool-call inputs. Run on its
/// own: `cargo test --release bench_request_tokens -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_request_tokens() {
    let c: Conversation = serde_json::from_value(crate::frame_bench::long_conversation("1", 3000)).unwrap();
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let time = |name: &str, f: &mut dyn FnMut()| {
        let v: Vec<f64> = (0..7)
            .map(|_| {
                let t = std::time::Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        println!("{name:<36} {:.2} ms (median of 7)", median(v));
    };
    time("chars, 3000 turns", &mut || {
        std::hint::black_box(c.messages.iter().map(rolling::chars).sum::<usize>());
    });
    let big: Vec<Value> = (0..400)
        .map(|i| {
            json!({"role": "assistant", "content": [{"type": "tool_call", "id": format!("w{i}"), "name": "WRITE",
                "input": {"path": "src/big.rs", "content": "fn f() { let x = \"a\\n\"; }\n".repeat(2500)}}]})
        })
        .collect();
    time("chars, 400 big WRITE calls", &mut || {
        std::hint::black_box(big.iter().map(rolling::chars).sum::<usize>());
    });
}
