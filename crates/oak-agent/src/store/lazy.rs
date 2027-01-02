//! What is generic in `store`: a field read when first looked at, and such.
//!
//! In a file of their own for rebuild times: other crates compile copies of
//! these, whose panics tell a line, so here it stays the same when `store.rs`
//! is edited (`docs/development/build-and-test.md`, "Types and rebuild times").

use super::*;

/// Where a field not read yet is in the conversation's file.
struct Deferred {
    disk: Option<std::sync::Arc<std::sync::Mutex<Disk>>>,
    /// Its byte range in the file; None when the field is not in the file.
    range: Option<(u64, u64)>,
    /// Its top-level key, to find it again if the range is stale.
    field: &'static str,
}

/// A conversation field read from its file only when first looked at: the
/// large parts of a conversation's metadata (`marks`, `earlier`, `prefix`)
/// that the conversation list never shows and most sessions never open. The
/// file is the source of truth, as it is for messages: the value is parsed
/// on first access and kept from then on. `Default` is the empty value.
pub struct Lazy<T> {
    value: std::sync::OnceLock<Box<T>>,
    deferred: std::sync::Mutex<Option<Deferred>>,
    failed: std::sync::atomic::AtomicBool,
}

impl<T> Default for Lazy<T> {
    fn default() -> Self {
        Lazy {
            value: Default::default(),
            deferred: Default::default(),
            failed: Default::default(),
        }
    }
}

impl<T> Lazy<T> {
    /// A value already in memory.
    pub fn loaded(v: T) -> Lazy<T> {
        let l = Lazy::default();
        let _ = l.value.set(Box::new(v));
        l
    }

    fn with_deferred(range: (u64, u64)) -> Lazy<T> {
        Lazy {
            value: Default::default(),
            deferred: std::sync::Mutex::new(Some(Deferred { disk: None, range: Some(range), field: "" })),
            failed: Default::default(),
        }
    }

    pub(super) fn deferred_range(&self) -> Option<(u64, u64)> {
        self.deferred.lock().unwrap().as_ref().and_then(|d| d.range)
    }

    /// Gives the field its file (and range, when not known yet).
    pub(super) fn bind(&self, disk: &std::sync::Arc<std::sync::Mutex<Disk>>, range: Option<(u64, u64)>, field: &'static str) {
        if self.value.get().is_some() {
            return;
        }
        let mut d = self.deferred.lock().unwrap();
        match d.as_mut() {
            Some(d) => {
                if d.disk.is_none() {
                    d.disk = Some(disk.clone());
                }
                if d.field.is_empty() {
                    d.field = field;
                }
                if d.range.is_none() {
                    d.range = range;
                }
            }
            // (Not in the index's metadata: read it from the file by name.)
            None => {
                if let Some(range) = range {
                    *d = Some(Deferred { disk: Some(disk.clone()), range: Some(range), field });
                }
            }
        }
    }

    /// Whether the value is held in memory.
    #[allow(dead_code)]
    pub fn is_loaded(&self) -> bool {
        self.value.get().is_some()
    }
}

impl<T: serde::de::DeserializeOwned + Default> Lazy<T> {
    /// The value from the file. Err only when it should be there and can't
    /// be read or parsed (kept so that saving doesn't write an empty field).
    fn load(&self) -> Result<T, String> {
        let (disk, range, field) = {
            let d = self.deferred.lock().unwrap();
            match &*d {
                None => return Ok(T::default()),
                Some(d) => (d.disk.clone(), d.range, d.field),
            }
        };
        let Some(disk) = disk else { return Ok(T::default()) };
        let (path, lost) = {
            let d = lock_disk(&disk);
            (d.path.clone(), d.lost)
        };
        let Some(path) = path else { return Ok(T::default()) };
        let range = if lost { None } else { range };
        if let Some((a, b)) = range
            && let Some(v) = read_field::<T>(&path, a, b)
        {
            return Ok(v);
        }
        if !field.is_empty()
            && let Some(v) = find_field_range(&path, field).and_then(|(a, b)| read_field::<T>(&path, a, b))
        {
            return Ok(v);
        }
        match range {
            None if field.is_empty() => Ok(T::default()),
            _ => Err(format!("couldn't read {field:?} from {}", path.display())),
        }
    }

    fn ensure(&self) -> &T {
        if let Some(v) = self.value.get() {
            return v;
        }
        let v = match self.load() {
            Ok(v) => v,
            Err(e) => {
                self.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                eprintln!("oak: {e}");
                T::default()
            }
        };
        let _ = self.value.set(Box::new(v));
        self.value.get().unwrap()
    }
}

/// Parses the JSON of `field` at `a..b` in `path`.
fn read_field<T: serde::de::DeserializeOwned>(path: &std::path::Path, a: u64, b: u64) -> Option<T> {
    use std::io::{Read, Seek};
    if b <= a || b - a > (1 << 31) {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(std::io::SeekFrom::Start(a)).ok()?;
    let mut buf = vec![0; (b - a) as usize];
    f.read_exact(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

impl<T> std::ops::Deref for Lazy<T>
where
    T: serde::de::DeserializeOwned + Default,
{
    type Target = T;
    fn deref(&self) -> &T {
        self.ensure()
    }
}

impl<T> std::ops::DerefMut for Lazy<T>
where
    T: serde::de::DeserializeOwned + Default,
{
    fn deref_mut(&mut self) -> &mut T {
        let _ = self.ensure();
        self.value.get_mut().unwrap()
    }
}

impl<T: serde::ser::Serialize + serde::de::DeserializeOwned + Default> Serialize for Lazy<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let v = &**self;
        if self.failed.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(serde::ser::Error::custom("a field of the conversation couldn't be read from its file"));
        }
        v.serialize(s)
    }
}

impl<'de, T: serde::de::DeserializeOwned + Default> Deserialize<'de> for Lazy<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if LAZY_READ.with(|f| f.get()) {
            // Taken from the file's bytes by position, without parsing the value.
            let raw: &'de serde_json::value::RawValue = serde::Deserialize::deserialize(d)?;
            let bytes = raw.get().as_bytes();
            let (base, len) = READING
                .with(|r| r.get())
                .ok_or_else(|| serde::de::Error::custom("a conversation field read without its file"))?;
            let start = (bytes.as_ptr() as usize)
                .checked_sub(base)
                .filter(|&s| s + bytes.len() <= len)
                .ok_or_else(|| serde::de::Error::custom("a conversation field outside its file"))?;
            Ok(Lazy::with_deferred((start as u64, (start + bytes.len()) as u64)))
        } else {
            T::deserialize(d).map(Lazy::loaded)
        }
    }
}

impl<T: Clone + serde::de::DeserializeOwned + Default> Clone for Lazy<T> {
    fn clone(&self) -> Self {
        Lazy::loaded((**self).clone())
    }
}

impl<T: PartialEq + serde::de::DeserializeOwned + Default> PartialEq for Lazy<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: std::fmt::Debug + serde::de::DeserializeOwned + Default> std::fmt::Debug for Lazy<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl<T> From<T> for Lazy<T> {
    fn from(v: T) -> Lazy<T> {
        Lazy::loaded(v)
    }
}

impl<I: std::slice::SliceIndex<[Value]>> std::ops::Index<I> for Messages {
    type Output = I::Output;
    fn index(&self, i: I) -> &I::Output {
        &self.win().list[i]
    }
}

pub(super) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}
