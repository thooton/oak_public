//! oak-core as C functions: `include/oak_core.h` says how they are used.

#![allow(clippy::missing_safety_doc)] // (The header says it, for every call.)

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

/// What a call gave back.
pub struct OakBuf {
    status: i32,
    data: Vec<u8>,
}

const FAILED: i32 = -1;
const PANIC: i32 = -2;
const REJECTED: i32 = 1;

/// `f`'s answer as an OakBuf: its status and bytes.
fn reply<T: Into<Vec<u8>>>(f: impl FnOnce() -> (i32, T)) -> *mut OakBuf {
    let (status, data) = catch_unwind(AssertUnwindSafe(|| {
        let (status, data) = f();
        (status, data.into())
    }))
    .unwrap_or((PANIC, vec![]));
    Box::into_raw(Box::new(OakBuf { status, data }))
}

fn result<T: Into<Vec<u8>>>(r: Result<T, String>) -> (i32, Vec<u8>) {
    match r {
        Ok(v) => (0, v.into()),
        Err(e) => (FAILED, e.into()),
    }
}

/// A caller's bytes.
///
/// # Safety
/// `p` points to `len` readable bytes, unless `len` is 0.
unsafe fn bytes<'a>(p: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || p.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(p, len) } }
}

/// A caller's text (what isn't UTF-8 replaced).
unsafe fn text<'a>(p: *const u8, len: usize) -> std::borrow::Cow<'a, str> {
    String::from_utf8_lossy(unsafe { bytes(p, len) })
}

fn json(b: &[u8]) -> Result<serde_json::Value, String> {
    serde_json::from_slice(b).map_err(|e| e.to_string())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_status(b: *const OakBuf) -> i32 {
    unsafe { b.as_ref() }.map_or(PANIC, |b| b.status)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_len(b: *const OakBuf) -> usize {
    unsafe { b.as_ref() }.map_or(0, |b| b.data.len())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_copy(b: *const OakBuf, out: *mut u8, cap: usize) -> usize {
    let Some(b) = (unsafe { b.as_ref() }) else { return 0 };
    let n = b.data.len().min(cap);
    if n > 0 {
        unsafe { std::ptr::copy_nonoverlapping(b.data.as_ptr(), out, n) };
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_free(b: *mut OakBuf) {
    if !b.is_null() {
        drop(unsafe { Box::from_raw(b) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_sleep_check(command: *const u8, command_len: usize, advice: *const u8, advice_len: usize) -> *mut OakBuf {
    let (command, advice) = unsafe { (text(command, command_len), text(advice, advice_len)) };
    reply(|| result(oak_core::sleep::check(&command, &advice).map(|()| "")))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_sha256_hex(data: *const u8, len: usize) -> *mut OakBuf {
    let data = unsafe { bytes(data, len) };
    reply(|| (0, oak_core::id::sha256_hex(data)))
}

#[unsafe(no_mangle)]
pub extern "C" fn oakcore_random_string() -> *mut OakBuf {
    reply(|| (0, oak_core::id::random_string()))
}

#[unsafe(no_mangle)]
pub extern "C" fn oakcore_new_uuid() -> *mut OakBuf {
    reply(|| (0, oak_core::id::new_uuid()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_write_private(path: *const u8, path_len: usize, data: *const u8, data_len: usize) -> *mut OakBuf {
    let (path, data) = unsafe { (text(path, path_len), bytes(data, data_len)) };
    reply(|| result(oak_core::file::write_replacing(path.as_ref().as_ref(), data, true, true).map(|()| "").map_err(|e| e.to_string())))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_claude_profile(p: *const u8, len: usize) -> *mut OakBuf {
    let p = unsafe { bytes(p, len) };
    reply(|| result(json(p).map(|v| serde_json::to_vec(&oak_core::claude::read_profile(&v)).unwrap())))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_codex_identity(access: *const u8, access_len: usize, id_token: *const u8, id_token_len: usize) -> *mut OakBuf {
    let (access, id) = unsafe { (text(access, access_len), text(id_token, id_token_len)) };
    reply(|| (0, serde_json::to_vec(&oak_core::codex::identity(&access, &id)).unwrap()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_renew(login: *const u8, len: usize) -> *mut OakBuf {
    let login = unsafe { bytes(login, len) };
    reply(|| match json(login).and_then(|v| renew(&v)) {
        Ok(tokens) => (0, tokens),
        Err(e) if e.is_empty() => (REJECTED, e),
        Err(e) => (FAILED, e),
    })
}

/// New tokens for a login; Err("") when the login server turned it down.
fn renew(v: &serde_json::Value) -> Result<String, String> {
    use oak_core::login::{self, Failure, Quick, Service};
    let get = |k: &str| v[k].as_str().unwrap_or("");
    let service = match get("service") {
        "claude" => Service::Claude,
        "codex" => Service::Codex,
        "antigravity" => Service::Antigravity,
        "quick" => Service::Quick(Quick {
            client_id: get("client_id"),
            client_secret: get("client_secret"),
            region: get("oidc_region"),
            endpoint: get("token_endpoint"),
            resource: get("resource"),
        }),
        s => return Err(format!("no login service named {s:?}")),
    };
    let mut ask = login::ask(&service, get("refresh_token"));
    if !get("url").is_empty() {
        ask.url = get("url").into();
    }
    let t = login::renew(&ask).map_err(|e| match e {
        Failure::Rejected => String::new(),
        Failure::Other(e) => e,
    })?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    Ok(serde_json::json!({"access_token": t.access, "refresh_token": t.refresh, "id_token": t.id_token, "expires_at": t.expires_at(now)}).to_string())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oakcore_fetch(
    method: *const u8, method_len: usize, url: *const u8, url_len: usize,
    headers: *const u8, headers_len: usize, body: *const u8, body_len: usize,
    limit: usize, timeout_ms: u64,
) -> *mut OakBuf {
    let (method, url, headers, body) = unsafe { (text(method, method_len), text(url, url_len), text(headers, headers_len), bytes(body, body_len)) };
    reply(|| match oak_core::net::fetch(&method, &url, &headers, body, Duration::from_millis(timeout_ms)) {
        Ok(resp) => {
            let status = resp.status().as_u16() as i32;
            let mut data = vec![];
            // (A reply cut short is what came of it.)
            let _ = resp.take(limit as u64).read_to_end(&mut data);
            (status, data)
        }
        Err(e) => (FAILED, e.into_bytes()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(b: *mut OakBuf) -> (i32, String) {
        let mut out = vec![0; unsafe { oakcore_len(b) }];
        let n = unsafe { oakcore_copy(b, out.as_mut_ptr(), out.len()) };
        let status = unsafe { oakcore_status(b) };
        unsafe { oakcore_free(b) };
        assert_eq!(n, out.len());
        (status, String::from_utf8(out).unwrap())
    }

    /// A login server that answers every request with `reply`.
    fn server(reply: &'static str) -> String {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/token", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let _ = c.read(&mut [0; 4096]);
                let _ = c.write_all(reply.as_bytes());
            }
        });
        url
    }

    #[test]
    fn renewals() {
        let ask = |service: &str, url: &str| {
            let login = serde_json::json!({"service": service, "url": url, "refresh_token": "r"}).to_string();
            read(unsafe { oakcore_renew(login.as_ptr(), login.len()) })
        };
        let ok = server("HTTP/1.1 200 OK\r\nContent-Length: 51\r\nConnection: close\r\n\r\n{\"access_token\":\"new\",\"expires_in\":60,\"x\":\"123456\"}");
        let (status, tokens) = ask("codex", &ok);
        let v: serde_json::Value = serde_json::from_str(&tokens).unwrap();
        assert_eq!((status, v["access_token"].as_str(), v["refresh_token"].as_str()), (0, Some("new"), Some("")));
        let no = server("HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(ask("claude", &no), (REJECTED, String::new()));
        let odd = server("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(ask("antigravity", &odd), (FAILED, "the login server answered HTTP 502".into()));
        assert_eq!(ask("x", "").0, FAILED);
    }

    #[test]
    fn replies() {
        let check = |s: &str| read(unsafe { oakcore_sleep_check(s.as_ptr(), s.len(), ").".as_ptr(), 2) });
        assert_eq!(check("sleep 1"), (0, String::new()));
        assert!(matches!(check("sleep 60"), (FAILED, e) if e.starts_with("Blocked: sleep 60. ")));
        assert_eq!(read(unsafe { oakcore_claude_profile(b"x".as_ptr(), 1) }).0, FAILED);
        assert_eq!(read(reply::<String>(|| panic!("caught"))), (PANIC, String::new()));
        assert_eq!(unsafe { oakcore_status(std::ptr::null()) }, PANIC);
    }
}
