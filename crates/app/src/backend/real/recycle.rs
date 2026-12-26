//! The Shell expects ordinary absolute paths. Keep interfaces and their final
//! releases on a fresh STA because a pooled thread can already belong to an MTA.
//! A recycle request alone cannot veto a permanent fallback. Reject any delete
//! without the recycle flag before the Shell acts, and require a recycled item
//! in the completion callback. No fallback deletion or retry is permitted.

use super::{BResult, BackendError, EnvSource, shell_path};
use std::fs;
use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
use std::sync::{Arc, OnceLock};
use windows::Win32::Foundation::{E_ABORT, E_FAIL, E_INVALIDARG};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    FOF_NO_CONNECTED_ELEMENTS, FOF_NOERRORUI, FOF_SILENT, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IFileOperationProgressSink,
    IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{ComObject, Error, HRESULT, PCWSTR, Ref, Result, implement};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

fn failure(stage: &'static str, code: HRESULT) -> BackendError {
    BackendError::Recycle { stage, hresult: code.0 }
}

fn call<T>(stage: &'static str, result: Result<T>) -> BResult<T> {
    result.map_err(|error| failure(stage, error.code()))
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(super) fn trash(source: Arc<EnvSource>) -> BResult<Option<String>> {
    std::thread::Builder::new()
        .spawn(move || recycle(&source))
        .map_err(|e| failure("STA spawn", e.raw_os_error().map_or(E_FAIL, |code| HRESULT::from_win32(code as u32))))?
        .join()
        .map_err(|_| failure("STA panic", E_FAIL))?
}

fn recycle(source: &EnvSource) -> BResult<Option<String>> {
    let path = shell_path(&source.path)
        .and_then(std::path::absolute)
        .map_err(|_| failure("Shell path", E_INVALIDARG))?;
    let identity = |m: &fs::Metadata| (m.file_attributes(), m.creation_time(), m.last_write_time(), m.file_size());
    let Some((before, after)) = source.metadata.as_ref().zip(fs::symlink_metadata(&path).ok()) else {
        return Ok(None);
    };
    if !after.is_file() || after.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || identity(before) != identity(&after) {
        return Ok(None);
    }
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        call("CoInitializeEx", CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok())?;
        let _apartment = Apartment;
        let item: IShellItem = call("SHCreateItemFromParsingName", SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None))?;
        let operation: IFileOperation = call("CoCreateInstance", CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER))?;
        let flags = FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE | FOF_NOERRORUI | FOF_SILENT | FOF_NO_CONNECTED_ELEMENTS;
        call("SetOperationFlags", operation.SetOperationFlags(flags))?;
        let sink = ComObject::new(RecycleOnly { outcome: OnceLock::new() });
        call("DeleteItem", operation.DeleteItem(&item, &sink.to_interface::<IFileOperationProgressSink>()))?;
        let performed = operation.PerformOperations();
        let aborted = operation.GetAnyOperationsAborted();
        if let Some(Err((stage, hr))) = sink.get().outcome.get() {
            return Err(failure(stage, *hr));
        }
        call("PerformOperations", performed)?;
        if call("GetAnyOperationsAborted", aborted)?.as_bool() {
            return Err(failure("aborted", E_ABORT));
        }
        if sink.get().outcome.get().is_none() {
            return Err(failure("PostDeleteItem missing", E_FAIL));
        }
    }
    Ok(Some(source.path.clone()))
}

#[implement(IFileOperationProgressSink)]
struct RecycleOnly {
    outcome: OnceLock<std::result::Result<(), (&'static str, HRESULT)>>,
}

impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            let _ = self.outcome.set(Err(("PreDeleteItem refused permanent delete", E_ABORT)));
            return Err(Error::from_hresult(E_ABORT));
        }
        Ok(())
    }

    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, hr: HRESULT, recycled: Ref<IShellItem>) -> Result<()> {
        let result = if hr.is_err() {
            Err(("PostDeleteItem", hr))
        } else if recycled.is_null() {
            Err(("PostDeleteItem missing recycled item", hr))
        } else {
            Ok(())
        };
        let _ = self.outcome.set(result);
        Ok(())
    }

    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}
