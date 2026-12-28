//! Videos read by Windows itself (Media Foundation's source reader), which
//! knows MP4, MOV, MKV, WebM, AVI and WMV, and the codecs installed.
//!
//! Its libraries are loaded when first needed and not linked: the N editions
//! of Windows come without them, and Oak has to start there too.

use super::{CHANNELS, Decoder, Frame, Got, Info, RATE, Sound, fit};
use eframe::egui::{Color32, ColorImage};
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{E_NOTIMPL, S_FALSE, S_OK};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_SET,
};
use windows::core::{GUID, HRESULT, Interface, PCWSTR, Ref, implement};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
/// Media Foundation counts time in units of 100 ns.
const TICKS: f64 = 1e7;

/// The functions used, of `mfplat.dll` and `mfreadwrite.dll`.
struct Api {
    create_attributes: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT,
    create_media_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    create_byte_stream: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    create_reader: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT,
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    fn load() -> Option<Api> {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
        // SAFETY: Windows' own libraries, from its own folder; they stay
        // loaded (`leak`), and each function is declared as its header has it.
        unsafe {
            let open = |name: &str| Library::load_with_flags(name, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().map(|l| &*Box::leak(Box::new(l)));
            let (plat, read) = (open("mfplat.dll")?, open("mfreadwrite.dll")?);
            let startup = plat.get::<unsafe extern "system" fn(u32, u32) -> HRESULT>(b"MFStartup\0").ok()?;
            startup(MF_VERSION, MFSTARTUP_LITE).ok().ok()?;
            Some(Api {
                create_attributes: *plat.get(b"MFCreateAttributes\0").ok()?,
                create_media_type: *plat.get(b"MFCreateMediaType\0").ok()?,
                create_byte_stream: *plat.get(b"MFCreateMFByteStreamOnStream\0").ok()?,
                create_reader: *read.get(b"MFCreateSourceReaderFromByteStream\0").ok()?,
            })
        }
    }
    API.get_or_init(load).as_ref().ok_or_else(|| "this Windows has no Media Foundation".to_string())
}

/// What `make` creates.
fn made<T: Interface>(make: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<T, String> {
    let mut raw = std::ptr::null_mut();
    make(&mut raw).ok().map_err(|e| e.message())?;
    // SAFETY: created just now as a `T`, whose reference is passed on here.
    if raw.is_null() { Err("nothing was made".into()) } else { Ok(unsafe { T::from_raw(raw) }) }
}

/// Two numbers kept as one, as a size or a ratio is.
fn pair(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

/// A file as Media Foundation reads it here. Opened by Rust, others can
/// write, replace and delete it meanwhile (an agent renders its video again
/// under the same name); opened by Media Foundation they can't, even with its
/// `MF_FILEFLAGS_ALLOW_WRITE_SHARING`.
#[implement(IStream)]
struct Shared(Mutex<File>);

impl Shared {
    fn file(&self) -> std::sync::MutexGuard<'_, File> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl ISequentialStream_Impl for Shared_Impl {
    fn Read(&self, to: *mut c_void, len: u32, read: *mut u32) -> HRESULT {
        // SAFETY: the caller gives room for `len` bytes, and may leave out
        // `read`.
        let buf = if len == 0 { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(to.cast::<u8>(), len as usize) } };
        let (mut file, mut n) = (self.file(), 0);
        while n < buf.len() {
            match file.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(got) => n += got,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return windows::core::Error::from(e).code(),
            }
        }
        if !read.is_null() {
            unsafe { *read = n as u32 };
        }
        if n < buf.len() { S_FALSE } else { S_OK }
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Shared_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, now: *mut u64) -> windows::core::Result<()> {
        let to = match from {
            STREAM_SEEK_SET => SeekFrom::Start(by as u64),
            STREAM_SEEK_CUR => SeekFrom::Current(by),
            _ => SeekFrom::End(by),
        };
        let at = self.file().seek(to)?;
        if !now.is_null() {
            // SAFETY: the caller's, to be told where it is now.
            unsafe { *now = at };
        }
        Ok(())
    }

    fn Stat(&self, to: *mut STATSTG, _: &STATFLAG) -> windows::core::Result<()> {
        let size = self.file().metadata()?.len();
        // SAFETY: the caller's room for it.
        unsafe { to.write(STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: size, ..Default::default() }) };
        Ok(())
    }

    fn SetSize(&self, _: u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
        Ok(())
    }

    fn Revert(&self) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Clone(&self) -> windows::core::Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

pub(super) struct Reader {
    reader: IMFSourceReader,
    info: Info,
    /// The size of the pictures it gives, and the bytes from one row of
    /// them to the next (negative: the last row comes first).
    size: (u32, u32),
    stride: i32,
    /// It has sound, which can't be read.
    pub(super) mute: bool,
}

impl Reader {
    pub(super) fn open(path: &Path, max_edge: u32) -> Result<Reader, String> {
        let api = api()?;
        // SAFETY: COM calls on objects made here, used on this thread only.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let e = |e: windows::core::Error| e.message();
            let attributes: IMFAttributes = made(|out| (api.create_attributes)(out, 1))?;
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).map_err(e)?;
            let stream: IStream = Shared(Mutex::new(File::open(path).map_err(|e| e.to_string())?)).into();
            let file: IMFByteStream = made(|out| (api.create_byte_stream)(stream.as_raw(), out))?;
            // (Its name helps tell what kind of file it is.)
            let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).chain([0]).collect();
            if let Ok(about) = file.cast::<IMFAttributes>() {
                let _ = about.SetString(&MF_BYTESTREAM_ORIGIN_NAME, PCWSTR(wide.as_ptr()));
            }
            let reader: IMFSourceReader = made(|out| (api.create_reader)(file.as_raw(), attributes.as_raw(), out))?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).map_err(e)?;
            reader.SetStreamSelection(VIDEO, true).map_err(|_| "it has no video".to_string())?;

            let native = reader.GetNativeMediaType(VIDEO, 0).map_err(e)?;
            let (w, h) = pair(native.GetUINT64(&MF_MT_FRAME_SIZE).map_err(e)?);
            // Pixels that aren't square: the picture is as wide as it shows.
            let (px, py) = native.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO).map_or((1, 1), pair);
            let wide = if px > 0 && py > 0 { (w as u64 * px as u64 / py as u64) as u32 } else { w };
            // (Held sideways: the pictures come upright, into the size asked.)
            let upright = if native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) % 180 == 0 { (wide, h) } else { (h, wide) };
            let size = fit(upright.0, upright.1, max_edge).ok_or("its size isn't known")?;
            let pictures = |size: Option<(u32, u32)>| -> Result<(), String> {
                let to: IMFMediaType = made(|out| (api.create_media_type)(out))?;
                to.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e)?;
                to.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(e)?;
                if let Some((w, h)) = size {
                    to.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64).map_err(e)?;
                    to.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1).map_err(e)?;
                }
                reader.SetCurrentMediaType(VIDEO, None, &to).map_err(e)
            };
            pictures(Some(size)).or_else(|_| pictures(None))?;

            let has_sound = reader.GetNativeMediaType(AUDIO, 0).is_ok();
            let sound = || -> Result<(), String> {
                reader.SetStreamSelection(AUDIO, true).map_err(e)?;
                let to: IMFMediaType = made(|out| (api.create_media_type)(out))?;
                to.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(e)?;
                to.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).map_err(e)?;
                let block = CHANNELS as u32 * 4;
                for (key, v) in [(MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32), (MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE), (MF_MT_AUDIO_BITS_PER_SAMPLE, 32), (MF_MT_AUDIO_BLOCK_ALIGNMENT, block), (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, block * RATE)] {
                    to.SetUINT32(&key, v).map_err(e)?;
                }
                reader.SetCurrentMediaType(AUDIO, None, &to).map_err(e)
            }()
            .is_ok();
            if !sound {
                let _ = reader.SetStreamSelection(AUDIO, false);
            }
            let length = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok().and_then(|v| u64::try_from(&v).ok()).unwrap_or(0) as f64 / TICKS;
            let mut r = Reader { reader, info: Info { size: upright, length, sound }, size, stride: 0, mute: has_sound && !sound };
            r.look()?;
            Ok(r)
        }
    }

    /// Reads what the pictures are like now.
    fn look(&mut self) -> Result<(), String> {
        // SAFETY: as in `open`.
        unsafe {
            let now = self.reader.GetCurrentMediaType(VIDEO).map_err(|e| e.message())?;
            self.size = pair(now.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| e.message())?);
            self.stride = now.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(self.size.0.saturating_mul(4) as i32, |s| s as i32);
        }
        Ok(())
    }

    /// The next of `stream`'s samples and when it is due; None at its end.
    fn sample(&mut self, stream: u32) -> Result<Option<(f64, IMFSample)>, String> {
        loop {
            let (mut flags, mut at, mut sample) = (0u32, 0i64, None);
            // SAFETY: as in `open`; the pointers are to the locals above.
            unsafe { self.reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut at), Some(&mut sample)) }.map_err(|e| e.message())?;
            let is = |f: MF_SOURCE_READER_FLAG| flags & f.0 as u32 != 0;
            if is(MF_SOURCE_READERF_ERROR) {
                return Err("it can't be read further".into());
            }
            if stream == VIDEO && is(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                self.look()?;
            }
            if let Some(s) = sample {
                return Ok(Some((at as f64 / TICKS, s)));
            }
            if is(MF_SOURCE_READERF_ENDOFSTREAM) {
                return Ok(None);
            }
        }
    }
}

/// What `read` makes of the bytes of `sample`.
fn bytes_of<T>(sample: &IMFSample, read: impl FnOnce(&[u8]) -> T) -> Result<T, String> {
    // SAFETY: the buffer is locked while its bytes are read, `len` of them.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer().map_err(|e| e.message())?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut p, None, Some(&mut len)).map_err(|e| e.message())?;
        let out = read(if p.is_null() { &[] } else { std::slice::from_raw_parts(p, len as usize) });
        let _ = buffer.Unlock();
        Ok(out)
    }
}

impl Decoder for Reader {
    fn info(&self) -> Info {
        self.info
    }

    fn seek(&mut self, to: f64) -> Result<(), String> {
        let to = PROPVARIANT::from((to * TICKS) as i64);
        // SAFETY: as in `open`.
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &to) }.map_err(|e| e.message())
    }

    fn picture(&mut self, from: f64) -> Result<Got, String> {
        let Some((at, sample)) = self.sample(VIDEO)? else { return Ok(Got::End) };
        // SAFETY: as in `open`.
        let lasts = unsafe { sample.GetSampleDuration() }.unwrap_or(0) as f64 / TICKS;
        if at + lasts.max(0.001) <= from {
            return Ok(Got::Skipped);
        }
        let ((w, h), stride) = ((self.size.0 as usize, self.size.1 as usize), self.stride);
        let row = stride.unsigned_abs() as usize;
        let pixels = bytes_of(&sample, |b| {
            if w == 0 || h == 0 || row < w * 4 || b.len() < row * (h - 1) + w * 4 {
                return None;
            }
            let mut pixels = Vec::with_capacity(w * h);
            for y in 0..h {
                let y = if stride < 0 { h - 1 - y } else { y };
                pixels.extend(b[y * row..][..w * 4].chunks_exact(4).map(|p| Color32::from_rgb(p[2], p[1], p[0])));
            }
            Some(pixels)
        })?
        .ok_or("a picture came in a size of its own")?;
        Ok(Got::Picture(Frame { at, image: ColorImage::new([w, h], pixels) }))
    }

    fn sound(&mut self) -> Result<Option<Sound>, String> {
        let Some((at, sample)) = self.sample(AUDIO)? else { return Ok(None) };
        let samples = bytes_of(&sample, |b| b.chunks_exact(4).map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]])).collect())?;
        Ok(Some(Sound { at, samples }))
    }
}
