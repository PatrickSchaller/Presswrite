//! Writes native crashes to the log. A fault inside a window procedure or the
//! keyboard hook otherwise ends the process with no trace of where it was.

use super::util::log_path;
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

const ACCESS_VIOLATION: u32 = 0xC000_0005;
const STACK_OVERFLOW: u32 = 0xC000_00FD;

pub fn install() {
    unsafe { AddVectoredExceptionHandler(1, Some(on_exception)) };
}

unsafe extern "system" fn on_exception(info: *mut EXCEPTION_POINTERS) -> i32 {
    // System code sometimes catches its own faults, so one of these isn't
    // always fatal. A few reports are enough to find the one that was.
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    let record = unsafe { &*(*info).ExceptionRecord };
    let code = record.ExceptionCode as u32;
    // Only faults. C++ exceptions and debugger notices happen in normal use.
    let fault = matches!(
        code,
        ACCESS_VIOLATION
            | STACK_OVERFLOW
            | 0xC000_001D // illegal instruction
            | 0xC000_0094 // integer divide by zero
            | 0xC000_0096 // privileged instruction
            | 0xC000_0374 // heap corruption
            | 0xC000_041D // a fault inside a window procedure or hook
    );
    if !fault || REPORTS.fetch_add(1, Ordering::AcqRel) >= 3 {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let mut text = format!(
        "Native exception {code:#010x} at {} on thread {}",
        module_offset(record.ExceptionAddress),
        unsafe { GetCurrentThreadId() }
    );
    if code == ACCESS_VIOLATION && record.NumberParameters >= 2 {
        let access = match record.ExceptionInformation[0] {
            0 => "reading",
            1 => "writing",
            _ => "running",
        };
        text += &format!(" while {access} {:#x}", record.ExceptionInformation[1]);
    }
    if code != STACK_OVERFLOW {
        text += &format!("\n{}", std::backtrace::Backtrace::force_capture());
    }
    // Straight to the file: the crashed thread may hold the log's lock.
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(file, "{text}");
    }
    EXCEPTION_CONTINUE_SEARCH
}

/// "module.dll+0x1234" for an address in a loaded module.
fn module_offset(address: *mut c_void) -> String {
    unsafe {
        let mut module = std::ptr::null_mut();
        let flags =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, address as *const u16, &mut module) == 0 {
            return format!("{address:?}");
        }
        let mut name = [0u16; 512];
        let length = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
        let path = String::from_utf16_lossy(&name[..length]);
        let file = path.rsplit('\\').next().unwrap_or_default();
        format!("{file}+{:#x}", address as usize - module as usize)
    }
}
