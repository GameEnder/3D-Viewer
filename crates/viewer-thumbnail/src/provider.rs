//! In-process COM server loaded by the isolated Windows thumbnail host.
use crate::input::{LIMIT, extension, read_bounded};
use std::ffi::c_void;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::null_mut;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};
use windows::Win32::{
    Foundation::{
        CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_POINTER,
        E_UNEXPECTED, ERROR_ALREADY_INITIALIZED, S_FALSE, S_OK,
    },
    Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, HBITMAP,
    },
    System::Com::{
        CoTaskMemFree, IClassFactory, IClassFactory_Impl, IStream, STATFLAG_DEFAULT, STATSTG,
    },
    UI::Shell::{
        IThumbnailProvider, IThumbnailProvider_Impl,
        PropertiesSystem::{IInitializeWithStream, IInitializeWithStream_Impl},
        WTS_ALPHATYPE, WTSAT_ARGB, WTSAT_UNKNOWN,
    },
};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

const CLSID: GUID = GUID::from_u128(0x3f510e75_87db_45ed_98d3_a4001b9d6c43);
static OBJECTS: AtomicUsize = AtomicUsize::new(0);
static LOCKS: AtomicUsize = AtomicUsize::new(0);

struct Lifetime;
impl Lifetime {
    fn new() -> Self {
        OBJECTS.fetch_add(1, SeqCst);
        Self
    }
}
impl Drop for Lifetime {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, SeqCst);
    }
}

fn boundary(f: impl FnOnce() -> Result<()>) -> Result<()> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(SeqCst) == 0 && LOCKS.load(SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(
    cls: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    boundary(|| unsafe {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        *out = null_mut();
        if cls.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        if *cls != CLSID {
            return Err(CLASS_E_CLASSNOTAVAILABLE.into());
        }
        let factory: IClassFactory = Factory {
            _live: Lifetime::new(),
        }
        .into();
        factory.query(iid, out).ok()
    })
    .into()
}

#[implement(IClassFactory)]
struct Factory {
    _live: Lifetime,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        boundary(|| unsafe {
            if out.is_null() {
                return Err(E_POINTER.into());
            }
            *out = null_mut();
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            if outer.as_ref().is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let object: IInitializeWithStream = Provider {
                busy: AtomicBool::new(false),
                input: OnceLock::new(),
                _live: Lifetime::new(),
            }
            .into();
            object.query(iid, out).ok()
        })
    }
    fn LockServer(&self, lock: BOOL) -> Result<()> {
        LOCKS
            .try_update(SeqCst, SeqCst, |n| {
                if lock.as_bool() {
                    n.checked_add(1)
                } else {
                    n.checked_sub(1)
                }
            })
            .map(|_| ())
            .map_err(|_| E_UNEXPECTED.into())
    }
}

struct Stream<'a>(&'a IStream);
impl io::Read for Stream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut read = 0;
        let count = buf.len().min(64 * 1024) as u32;
        unsafe { self.0.Read(buf.as_mut_ptr().cast(), count, Some(&mut read)) }
            .ok()
            .map_err(io::Error::other)?;
        if read > count {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(read as usize)
    }
}

#[path = "../../thumbnail_settings.rs"]
mod settings;

fn when_enabled<T>(setting: Option<u32>, read: impl FnOnce() -> Result<T>) -> Result<T> {
    if !settings::enabled(setting) {
        return Err(E_FAIL.into());
    }
    read()
}

#[test]
fn preference_gates_stream_access() {
    for setting in [None, Some(1)] {
        assert_eq!(when_enabled(setting, || Ok(42)).unwrap(), 42);
    }
    let mut accessed = false;
    let result = when_enabled(Some(0), || {
        accessed = true;
        Ok(())
    });
    assert!(!accessed);
    assert_eq!(result.unwrap_err().code(), E_FAIL);
}

fn snapshot(stream: &IStream) -> Result<(&'static str, Vec<u8>)> {
    let mut stat = STATSTG::default();
    let mut name = None;
    unsafe {
        if stream.Stat(&mut stat, STATFLAG_DEFAULT).is_ok() {
            if !stat.pwcsName.is_null() {
                name = stat.pwcsName.to_string().ok();
                CoTaskMemFree(Some(stat.pwcsName.0.cast()));
            }
            if stat.cbSize > LIMIT {
                return Err(E_FAIL.into());
            }
        }
    }
    let bytes = read_bounded(Stream(stream)).map_err(|_| E_FAIL)?;
    let ext = extension(name.as_deref(), &bytes).ok_or(E_FAIL)?;
    Ok((ext, bytes))
}

#[implement(IInitializeWithStream, IThumbnailProvider)]
struct Provider {
    busy: AtomicBool,
    input: OnceLock<(&'static str, Vec<u8>)>,
    _live: Lifetime,
}
impl IInitializeWithStream_Impl for Provider_Impl {
    fn Initialize(&self, stream: Ref<IStream>, _mode: u32) -> Result<()> {
        boundary(|| {
            let stream = stream.as_ref().ok_or(E_POINTER)?;
            // Reject concurrent/reentrant Initialize before invoking the caller's IStream.
            if self.busy.swap(true, SeqCst) {
                return Err(ERROR_ALREADY_INITIALIZED.to_hresult().into());
            }
            match when_enabled(settings::setting(), || snapshot(stream)) {
                Ok(input) => self.input.set(input).map_err(|_| E_UNEXPECTED.into()),
                Err(e) => {
                    self.busy.store(false, SeqCst);
                    Err(e)
                }
            }
        })
    }
}

impl IThumbnailProvider_Impl for Provider_Impl {
    fn GetThumbnail(&self, cx: u32, bitmap: *mut HBITMAP, alpha: *mut WTS_ALPHATYPE) -> Result<()> {
        boundary(|| unsafe {
            if !bitmap.is_null() {
                *bitmap = HBITMAP::default();
            }
            if !alpha.is_null() {
                *alpha = WTSAT_UNKNOWN;
            }
            if bitmap.is_null() || alpha.is_null() {
                return Err(E_POINTER.into());
            }
            if cx == 0 {
                return Err(E_INVALIDARG.into());
            }
            // The user may have opted out since Initialize.
            if !settings::enabled(settings::setting()) {
                return Err(E_FAIL.into());
            }
            let (ext, bytes) = self.input.get().ok_or(E_UNEXPECTED)?;
            let scene = viewer_scene::load_preview(ext, bytes).map_err(|_| E_FAIL)?;
            let pixels = crate::render(&scene, cx).ok_or(E_FAIL)?;
            let side = cx.min(512) as i32;
            if pixels.len() != (side * side * 4) as usize {
                return Err(E_FAIL.into());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: side,
                    biHeight: -side,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let dib = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                return Err(E_FAIL.into());
            }
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
            // Success transfers the HBITMAP to the shell.
            *bitmap = dib;
            *alpha = WTSAT_ARGB;
            Ok(())
        })
    }
}
