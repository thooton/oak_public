// Pictures in conversations, kept as files of their own: `images` in Oak's
// folder (`store::dir`), each named after the SHA-256 of its bytes with its
// type's extension, so a picture is stored once however many conversations
// hold it. A conversation's image block names its file (`blob`) and its
// size in pixels (`_oak_size`) in place of the base64 data (`externalize`);
// the data goes back in only for what is sent (`inline`, as a request goes
// out: `api::stream`). Transcript files and the messages Oak holds are then
// text, and a picture is read from disk when it is drawn or sent.
//
// Only data that reads back exactly as it was is moved out (standard base64
// with padding, as Oak writes it), so a request sends byte for byte what it
// sent before and the prompt cache still matches. When a conversation is
// deleted, the files it named go too, but for those another conversation (a
// side chat, a fork) still names (`forget`).

use base64::Engine;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// Where the pictures are kept. Under test, a folder of the test run's own
/// (as `store::conversations_dir`).
pub fn dir() -> PathBuf {
    let d = if oak_sys::under_test() {
        crate::temp_dir().join(format!("oak-test-images-{}", std::process::id()))
    } else {
        crate::store::dir().join("images")
    };
    static MADE: std::sync::Once = std::sync::Once::new();
    MADE.call_once(|| {
        let _ = std::fs::create_dir_all(&d);
    });
    d
}

fn extension(media_type: &str) -> Option<&'static str> {
    Some(match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => return None,
    })
}

/// The file a block's `blob` names: a hash and an extension, nothing that
/// could reach outside the folder.
pub fn path(name: &str) -> Option<PathBuf> {
    let (hash, ext) = name.split_once('.')?;
    let ok = hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()) && matches!(ext, "png" | "jpg" | "gif" | "webp");
    ok.then(|| dir().join(name))
}

/// Whether `b` is an image block that still holds its data.
fn inline_image(b: &Value) -> bool {
    b["type"] == "image" && b["data"].is_string()
}

/// Whether message `m` has an image that still holds its data (in a tool
/// result too).
pub fn has_inline(m: &Value) -> bool {
    m["content"].as_array().into_iter().flatten().any(|b| inline_image(b) || b["content"].as_array().is_some_and(|c| c.iter().any(inline_image)))
}

/// Moves the data of the images in message `m` (and in its tool results)
/// to their files. True when any moved.
pub fn externalize(m: &mut Value) -> bool {
    let mut moved = false;
    for b in m.get_mut("content").and_then(Value::as_array_mut).into_iter().flatten() {
        moved |= externalize_block(b);
        for inner in b.get_mut("content").and_then(Value::as_array_mut).into_iter().flatten() {
            moved |= externalize_block(inner);
        }
    }
    moved
}

/// Moves an image block's data to its file (`externalize`). Data that
/// doesn't read back exactly, of a type without a file extension here, or
/// that can't be written stays where it is.
fn externalize_block(b: &mut Value) -> bool {
    if !inline_image(b) {
        // (One naming its file already, going into a conversation.)
        if let Some(name) = b["blob"].as_str() {
            touch(name);
        }
        return false;
    }
    let Some(o) = b.as_object_mut() else { return false };
    let data = o.get("data").and_then(Value::as_str).unwrap_or("");
    let Some(ext) = o.get("media_type").and_then(Value::as_str).and_then(extension) else { return false };
    let Ok(bytes) = B64.decode(data) else { return false };
    if bytes.is_empty() || B64.encode(&bytes) != data {
        return false;
    }
    let name = format!("{}.{ext}", crate::api::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes)[..]));
    let file = dir().join(&name);
    // (Before looking for the file: a cleanup now leaves it, or has removed
    // it already and it is written again.)
    touch(&name);
    // (Named after what it holds: one already there is this picture.)
    if std::fs::metadata(&file).map_or(true, |m| m.len() != bytes.len() as u64) && crate::store::write_atomic_unsynced(&file, &bytes).is_err() {
        return false;
    }
    let size = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok());
    o.remove("data");
    o.insert("blob".into(), json!(name));
    if let Some((w, h)) = size {
        o.insert("_oak_size".into(), json!([w, h]));
    }
    true
}

/// The bytes of the file an image block names.
fn read(name: &str) -> Option<Vec<u8>> {
    std::fs::read(path(name)?).ok()
}

/// What stands in for a picture whose file is gone.
const GONE: &str = "[A picture that is no longer on disk]";

/// Puts the data of each image in `messages` (a request's) back from its
/// file; a picture whose file is gone goes as a line saying so.
pub fn inline(messages: &mut [Value]) {
    for m in messages {
        for b in m.get_mut("content").and_then(Value::as_array_mut).into_iter().flatten() {
            inline_block(b);
            for inner in b.get_mut("content").and_then(Value::as_array_mut).into_iter().flatten() {
                inline_block(inner);
            }
        }
    }
}

/// Whether any image in `messages` names a file instead of holding data.
pub fn any_file(messages: &[Value]) -> bool {
    let named = |b: &Value| b["type"] == "image" && b["blob"].is_string();
    messages.iter().flat_map(|m| m["content"].as_array().into_iter().flatten()).any(|b| named(b) || b["content"].as_array().is_some_and(|c| c.iter().any(named)))
}

fn inline_block(b: &mut Value) {
    if b["type"] != "image" || b["data"].is_string() {
        return;
    }
    // Neither data nor a file's name (written by something that stripped
    // it): sending it would get the whole request refused (HTTP 400), so
    // it goes as a line too.
    let Some(name) = b["blob"].as_str() else {
        *b = json!({"type": "text", "text": GONE});
        return;
    };
    match read(name) {
        Some(bytes) => {
            let o = b.as_object_mut().unwrap();
            o.remove("blob");
            o.remove("_oak_size");
            o.insert("data".into(), json!(B64.encode(bytes)));
        }
        None => *b = json!({"type": "text", "text": GONE}),
    }
}

/// Block `b` holding its picture's data instead of naming its file (as it
/// is when the file is gone, or for any other block).
pub fn with_data(mut b: Value) -> Value {
    if b["type"] == "image" && b["blob"].is_string() && data_of(&b).is_some() {
        inline_block(&mut b);
    }
    b
}

/// An image block's bytes: its data, or its file's.
pub fn bytes_of(b: &Value) -> Option<Vec<u8>> {
    match b["data"].as_str() {
        Some(d) => B64.decode(d).ok(),
        None => read(b["blob"].as_str()?),
    }
}

/// An image block's data as base64: its own, or its file's.
pub fn data_of(b: &Value) -> Option<String> {
    match b["data"].as_str() {
        Some(d) => Some(d.to_string()),
        None => read(b["blob"].as_str()?).map(|bytes| B64.encode(bytes)),
    }
}

/// The names of the pictures in `content`'s blocks (and tool results).
pub fn names_in(content: &Value, mut f: impl FnMut(&str)) {
    for b in content.as_array().into_iter().flatten() {
        for b in std::iter::once(b).chain(b["content"].as_array().into_iter().flatten()) {
            if let Some(name) = b["blob"].as_str() {
                f(name);
            }
        }
    }
}

/// The names of the pictures in a conversation file's JSON, wherever in it
/// they are, without parsing it. (Text that merely quotes such a block has
/// its quotes escaped, and doesn't count.)
pub fn names_in_json(json: &[u8], mut f: impl FnMut(&str)) {
    const KEY: &[u8] = br#""blob""#;
    for at in memchr::memmem::find_iter(json, KEY) {
        let rest = json[at + KEY.len()..].trim_ascii_start();
        let Some(rest) = rest.strip_prefix(b":").and_then(|r| r.trim_ascii_start().strip_prefix(b"\"")) else { continue };
        let Some(end) = memchr::memchr(b'"', rest) else { continue };
        if let Some(name) = std::str::from_utf8(&rest[..end]).ok().filter(|n| path(n).is_some()) {
            f(name);
        }
    }
}

/// Pictures of deleted conversations, to be removed once it is known that
/// no other conversation names them (`clean_up`).
#[derive(Default)]
struct Cleanup {
    names: HashSet<String>,
    /// Named by a message made while the cleanup runs: these stay.
    touched: HashSet<String>,
    /// Copies of messages being made that no conversation has yet (`hold`).
    holds: usize,
    /// Counts what makes a look at the conversations out of date: another
    /// deleted, or a hold let go.
    epoch: u64,
    running: bool,
}

static CLEANUP: LazyLock<Mutex<Cleanup>> = LazyLock::new(Default::default);

/// (Never held while a conversation is locked by its holder: a change to a
/// conversation's messages takes this lock, `touch`.)
fn cleanup() -> MutexGuard<'static, Cleanup> {
    CLEANUP.lock().unwrap_or_else(|e| e.into_inner())
}

fn touch(name: &str) {
    let mut c = cleanup();
    if c.running {
        c.touched.insert(name.to_string());
    }
}

/// Keeps every picture on disk while it lives: for messages copied out of a
/// conversation, until the copy is in one that is saved or running.
pub struct Hold(());

pub fn hold() -> Hold {
    cleanup().holds += 1;
    Hold(())
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut c = cleanup();
        c.holds -= 1;
        c.epoch += 1;
    }
}

/// How often a cleanup looks again when it couldn't finish, and how long it
/// waits between. What is left then goes with the next deletion.
const TRIES: usize = 120;
const WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// A deleted conversation named these pictures: removes, in the background,
/// those no other conversation names. (Not under test, where the tests of a
/// run share one folder: `a_deleted_conversations_pictures_go` cleans up its
/// own.)
pub fn forget(names: HashSet<String>) {
    if names.is_empty() || oak_sys::under_test() {
        return;
    }
    let mut c = cleanup();
    c.names.extend(names);
    c.epoch += 1;
    if !c.running {
        c.running = true;
        c.touched.clear();
        drop(c);
        std::thread::spawn(|| {
            for _ in 0..TRIES {
                if clean_up() {
                    return;
                }
                std::thread::sleep(WAIT);
            }
            cleanup().running = false;
        });
    }
}

/// Removes the pictures of `Cleanup::names` that no conversation names, in
/// memory or on disk. False when that couldn't be told for sure or a file
/// couldn't be removed: nothing in doubt is removed, and it is to be tried
/// again.
fn clean_up() -> bool {
    let (names, epoch) = {
        let c = cleanup();
        if c.holds > 0 {
            return false;
        }
        (c.names.clone(), c.epoch)
    };
    // Those running first: what they save after this look, the files have.
    let mut used = HashSet::new();
    crate::agent::pictures_held(&mut |n| {
        if names.contains(n) {
            used.insert(n.to_string());
        }
    });
    if !crate::store::pictures_on_disk(&names, &mut used) {
        return false;
    }
    let mut c = cleanup();
    if c.holds > 0 || c.epoch != epoch {
        return false;
    }
    let c = &mut *c;
    let touched = &c.touched;
    c.names.retain(|n| {
        let stays = used.contains(n) || touched.contains(n);
        !stays && path(n).is_some_and(|p| std::fs::remove_file(p).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound))
    });
    c.running = !c.names.is_empty();
    !c.running
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deleted conversation's pictures go, but for those another
    /// conversation names, on disk or in memory, or that are being copied.
    #[test]
    fn a_deleted_conversations_pictures_go() {
        let block = |n: u8| {
            let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(9, 7, image::Rgba([n, 201, 17, 255])));
            let mut out = std::io::Cursor::new(vec![]);
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            json!({"type": "image", "media_type": "image/png", "data": B64.encode(out.into_inner())})
        };
        let conv = |id: &str, blocks: Vec<Value>| {
            let mut c = crate::store::Conversation { id: format!("unit-test-gone-{id}-{}", crate::api::now_ms()), ..Default::default() };
            c.messages.push(json!({"role": "user", "content": blocks}));
            c.save();
            c
        };
        // Its own, one in a tool result, one shared, and one quoted elsewhere.
        let a = conv("a", vec![block(1), json!({"type": "tool_result", "call_id": "c", "content": [block(2)]}), block(3), block(4)]);
        let mut names = vec![];
        names_in(&a.messages[0]["content"], |n| names.push(n.to_string()));
        assert_eq!(names.len(), 4);
        let quoted = json!({"type": "text", "text": json!({"blob": names[3]}).to_string()});
        let b = conv("b", vec![block(3), quoted]);
        crate::store::flush();
        let there = || names.iter().map(|n| path(n).unwrap().exists()).collect::<Vec<_>>();

        let named = crate::store::remove_conversation(&a.id);
        assert_eq!(named, names.iter().cloned().collect());
        cleanup().names = named;
        let held = hold();
        assert!(!clean_up(), "a copy is being made");
        assert_eq!(there(), [true; 4]);
        drop(held);
        // (Another test's conversation may be mid-save, or a hold end.)
        assert!((0..100).any(|_| clean_up() || { std::thread::sleep(std::time::Duration::from_millis(20)); false }));
        assert_eq!(there(), [false, false, true, false]);

        // The last conversation naming it goes, and it goes.
        cleanup().names = crate::store::remove_conversation(&b.id);
        assert!((0..100).any(|_| clean_up() || { std::thread::sleep(std::time::Duration::from_millis(20)); false }));
        assert_eq!(there(), [false; 4]);
        // Seen again, it is written again.
        let mut m = json!({"content": [block(1)]});
        assert!(externalize(&mut m) && there()[0]);
        let _ = std::fs::remove_file(path(&names[0]).unwrap());
    }

    fn png() -> Vec<u8> {
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(5, 3, |x, y| image::Rgba([x as u8 * 40, y as u8 * 60, 7, 255])));
        let mut out = std::io::Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn images_move_to_files_and_back_exactly() {
        let data = B64.encode(png());
        let original = json!({"role": "user", "content": [
            {"type": "image", "media_type": "image/png", "data": data, "_oak_at": 5},
            {"type": "tool_result", "call_id": "c", "content": [{"type": "text", "text": "shot"}, {"type": "image", "media_type": "image/png", "data": data}]},
        ]});
        let mut m = original.clone();
        assert!(has_inline(&m));
        assert!(externalize(&mut m));
        assert!(!has_inline(&m) && !externalize(&mut m));
        let b = &m["content"][0];
        assert!(b["data"].is_null() && path(b["blob"].as_str().unwrap()).unwrap().exists());
        assert_eq!(b["_oak_size"], json!([5, 3]));
        assert_eq!(b["_oak_at"], 5);
        assert_eq!(m["content"][1]["content"][1]["blob"], b["blob"], "the same picture, one file");
        assert_eq!(bytes_of(b).unwrap(), png());
        assert_eq!(data_of(b).unwrap(), data);
        let mut sent = vec![m];
        inline(&mut sent);
        assert_eq!(sent[0], original);
    }

    #[test]
    fn what_wouldnt_read_back_stays() {
        // Not canonical base64 (a line break), and a type with no file.
        let png = B64.encode(png());
        let odd = format!("{}\n{}", &png[..8], &png[8..]);
        let mut m = json!({"role": "user", "content": [
            {"type": "image", "media_type": "image/png", "data": odd},
            {"type": "image", "media_type": "image/bmp", "data": png},
        ]});
        let before = m.clone();
        assert!(!externalize(&mut m));
        assert_eq!(m, before);
        // A file that is gone goes as a line.
        let mut gone = vec![json!({"role": "user", "content": [{"type": "image", "media_type": "image/png", "blob": format!("{}.png", "0".repeat(64))}]})];
        inline(&mut gone);
        assert_eq!(gone[0]["content"][0], json!({"type": "text", "text": GONE}));
        // Nor data nor a file (in a tool result too): a line, never a null.
        let mut bare = vec![json!({"role": "user", "content": [
            {"type": "image", "media_type": "image/png"},
            {"type": "tool_result", "call_id": "c", "content": [{"type": "text", "text": "shot"}, {"type": "image", "media_type": "image/png", "data": null}]},
        ]})];
        inline(&mut bare);
        assert_eq!(bare[0]["content"][0], json!({"type": "text", "text": GONE}));
        assert_eq!(bare[0]["content"][1]["content"][1], json!({"type": "text", "text": GONE}));
        assert!(path("../x.png").is_none() && path(&format!("{}.exe", "a".repeat(64))).is_none());
    }
}
