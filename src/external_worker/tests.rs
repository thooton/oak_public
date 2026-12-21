use super::*;
use serde_json::json;

fn server() -> (TcpListener, Endpoint) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let ep = Endpoint {
        port: listener.local_addr().unwrap().port(),
        secret: rand::random(),
    };
    (listener, ep)
}

#[test]
fn authentication_rejects_a_stale_endpoint_before_sending_a_task() {
    let (listener, mut ep) = server();
    let key = key(&ep);
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        sock.set_read_timeout(Some(HANDSHAKE)).unwrap();
        assert!(authenticate_server(&mut sock, &key).is_err());
    });
    ep.secret[0] ^= 1;
    assert_eq!(
        connect_to(&ep).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    server.join().unwrap();
}

#[test]
fn dropping_the_client_cancels_a_run_awaiting_the_app() {
    let (listener, ep) = server();
    let key = key(&ep);
    let (tx, rx) = mpsc::sync_channel(1);
    let server = std::thread::spawn(move || {
        let (sock, _) = listener.accept().unwrap();
        serve(sock, &key, &tx, &egui::Context::default()).unwrap();
    });
    let mut sock = connect_to(&ep).unwrap();
    let cwd = std::env::current_dir().unwrap();
    write_frame(
        &mut sock,
        &Request::Run(Start {
            name: "[AGY] test".into(),
            prompt: "🐿️\nMore text".into(),
            cwd,
            session: None,
            timeout: None,
            model: None,
        }),
    )
    .unwrap();
    let incoming = rx.recv_timeout(HANDSHAKE).unwrap();
    let run = incoming.run.unwrap();
    assert!(!run.cancelled());
    assert!(matches!(incoming.request, Request::Run(s) if s.prompt == "🐿️\nMore text"));
    drop(sock);
    server.join().unwrap();
    assert!(run.cancelled());
    let mut meta = External::default();
    run.finish(&mut meta, String::new(), None);
    assert_eq!(meta.last, Status::Cancelled);
}

#[test]
fn timeout_wins_once_set_and_tool_only_replies_preserve_the_report() {
    let run = Run::new(Some(0));
    run.tool("READ");
    run.reply(&[json!({"type":"text", "text":"Final"})]);
    run.reply(&[json!({"type":"tool_call", "name":"EXECUTE"})]);
    assert!(run.cancelled());
    run.cancel(Status::Cancelled);
    let mut meta = External::default();
    run.finish(&mut meta, run.latest_text(), None);
    assert_eq!(meta.last, Status::Timeout);
    assert_eq!(meta.last_tool, "READ");
    let mut state = run.state.lock().unwrap();
    let finished = state.outcome.take().unwrap();
    assert_eq!(finished.text, "Final");
    assert_eq!(finished.status, Status::Timeout);
}
