// MoodWave — GPL-3.0-only.
// Windows: the Canvas decoded by Windows itself (Media Foundation), a picture at a time.
//
// Adapted from Rustify (https://github.com/Davidonchik/rustify, crates/rustify/src/native.rs, MIT,
// see THIRD-PARTY.md). Unlike there, the pictures are not all kept in memory, and Media Foundation
// is looked for while running: the « N » editions of Windows come without it, and MoodWave must
// start there all the same (canvas.rs then uses OpenH264).

use eframe::egui;
use std::ffi::c_void;
use std::time::Duration;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{GUID, HRESULT, Interface, PCSTR, s, w};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type NewType = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type NewStream = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
type NewReader = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;

/// The picture as decoded (whole blocks of 16 pixels) and the part of it to show: 1088 x 1920
/// decoded for 1080 x 1920.
#[derive(Clone, Copy)]
struct Size {
    decoded: (usize, usize),
    shown: (usize, usize),
}

/// COM on this thread, until dropped.
struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

/// Media Foundation started, until dropped.
struct Started(Shutdown);
impl Drop for Started {
    fn drop(&mut self) {
        let _ = unsafe { (self.0)() };
    }
}

/// An MP4 being decoded. Used and dropped on the thread that opened it.
pub struct Video {
    // Dropped in this order: the reader before Media Foundation, before COM.
    reader: IMFSourceReader,
    size: Size,
    _started: Started,
    _com: Com,
}

fn text(e: windows::core::Error) -> String {
    e.to_string()
}

/// Calls `f`, which writes a new COM object.
unsafe fn made<T: Interface>(f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<T, String> {
    let mut p = std::ptr::null_mut();
    f(&mut p).ok().map_err(text)?;
    if p.is_null() { Err("objet vide".into()) } else { Ok(unsafe { T::from_raw(p) }) }
}

impl Video {
    /// `file` is copied by Windows: it can go afterwards.
    pub fn open(file: &[u8]) -> Result<Video, String> {
        unsafe {
            let plat = LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(text)?;
            let rw = LoadLibraryExW(w!("mfreadwrite.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(text)?;
            let find = |lib, name: PCSTR| GetProcAddress(lib, name).ok_or("fonction absente de Media Foundation");
            let startup: Startup = std::mem::transmute(find(plat, s!("MFStartup"))?);
            let shutdown: Shutdown = std::mem::transmute(find(plat, s!("MFShutdown"))?);
            let new_type: NewType = std::mem::transmute(find(plat, s!("MFCreateMediaType"))?);
            let new_stream: NewStream = std::mem::transmute(find(plat, s!("MFCreateMFByteStreamOnStream"))?);
            let new_reader: NewReader = std::mem::transmute(find(rw, s!("MFCreateSourceReaderFromByteStream"))?);

            CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(text)?;
            let com = Com;
            startup(MF_VERSION, MFSTARTUP_LITE).ok().map_err(text)?;
            let started = Started(shutdown);

            let memory = SHCreateMemStream(Some(file)).ok_or("mémoire insuffisante")?;
            let stream: IMFByteStream = made(|p| new_stream(memory.as_raw(), p))?;
            let reader: IMFSourceReader = made(|p| new_reader(stream.as_raw(), std::ptr::null_mut(), p))?;
            // The picture only: a Canvas has no sound, and none would be wanted.
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).map_err(text)?;
            reader.SetStreamSelection(VIDEO, true).map_err(text)?;
            let nv12: IMFMediaType = made(|p| new_type(p))?;
            nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(text)?;
            nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(text)?;
            reader.SetCurrentMediaType(VIDEO, None, &nv12).map_err(text)?;
            let size = frame_size(&reader)?;
            Ok(Video { reader, size, _started: started, _com: com })
        }
    }

    /// The next picture and how long it stays; None at the end.
    pub fn next(&mut self) -> Result<Option<(egui::ColorImage, Duration)>, String> {
        // Some answers carry no picture (a change of format, a gap).
        for _ in 0..200 {
            let (mut flags, mut sample) = (0, None);
            unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample)) }.map_err(text)?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.size = frame_size(&self.reader)?;
            }
            let Some(sample) = sample else { continue };
            let hold = unsafe { sample.GetSampleDuration() }.unwrap_or(333_333).max(0) as u64;
            let hold = Duration::from_nanos(hold * 100).clamp(Duration::from_millis(10), Duration::from_millis(200));
            return Ok(Some((picture(&sample, self.size)?, hold)));
        }
        Err("aucune image".into())
    }

    /// Back to the first picture.
    pub fn rewind(&mut self) -> Result<(), String> {
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64)) }.map_err(text)
    }
}

fn frame_size(reader: &IMFSourceReader) -> Result<Size, String> {
    unsafe {
        let kind = reader.GetCurrentMediaType(VIDEO).map_err(text)?;
        let size = kind.GetUINT64(&MF_MT_FRAME_SIZE).map_err(text)?;
        let (w, h) = ((size >> 32) as usize, size as u32 as usize);
        if !((2..=4096).contains(&w) && (2..=4096).contains(&h) && w % 2 == 0 && h % 2 == 0) {
            return Err(format!("taille {w}x{h}"));
        }
        // A picture that does not start in the corner is shown whole rather than shifted.
        let mut area = [0u8; std::mem::size_of::<MFVideoArea>()];
        let shown = match kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) {
            Ok(()) => {
                let area: MFVideoArea = std::ptr::read_unaligned(area.as_ptr().cast());
                let (sw, sh) = (area.Area.cx as usize, area.Area.cy as usize);
                let corner = area.OffsetX.value == 0 && area.OffsetY.value == 0;
                if corner && (2..=w).contains(&sw) && (2..=h).contains(&sh) { (sw, sh) } else { (w, h) }
            }
            Err(_) => (w, h),
        };
        Ok(Size { decoded: (w, h), shown })
    }
}

fn picture(sample: &IMFSample, Size { decoded: (w, h), shown }: Size) -> Result<egui::ColorImage, String> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer().map_err(text)?;
        let (mut data, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut len)).map_err(text)?;
        let image = match layout(w, h, len as usize) {
            Some((pitch, rows)) if !data.is_null() => {
                let nv12 = std::slice::from_raw_parts(data, len as usize);
                let (y, uv) = nv12.split_at(pitch * rows);
                Ok(super::canvas::to_rgba(shown, (y, pitch), (uv, &uv[1..], pitch, 2)))
            }
            _ => Err(format!("image de {len} octets pour {w}x{h}")),
        };
        let _ = buffer.Unlock();
        image
    }
}

/// The bytes a row and the rows of a picture of `len` bytes: Windows may add some around it (1088
/// for 1080).
fn layout(w: usize, h: usize, len: usize) -> Option<(usize, usize)> {
    [1, 2, 4, 8, 16, 32, 64, 128, 256]
        .into_iter()
        .flat_map(|a| [1, 16, 32, 64].map(|b| (w.next_multiple_of(a), h.next_multiple_of(b))))
        .find(|(pitch, rows)| pitch * rows * 3 / 2 == len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_pictures() {
        assert_eq!(layout(1080, 1920, 3_133_440), Some((1088, 1920)));
        assert_eq!(layout(1080, 1920, 42), None);
    }
}
