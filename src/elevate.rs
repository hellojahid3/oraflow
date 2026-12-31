use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/**
 * Given to the new copy, so that it never starts another one.
 */
pub const STARTED: &str = "--as-admin";

/**
 * Start a copy of this app with administrator rights and say whether it started. Windows asks the user first.
 * Nothing happens when this copy already has the rights.
 *
 * The `unsafe` parts are sound because every string ends with a zero and lives until the call returns.
 */
pub fn start_as_admin() -> bool {
    if unsafe { IsUserAnAdmin() } != 0 || std::env::args().any(|arg| arg == STARTED) {
        return false;
    }
    let Ok(program) = std::env::current_exe() else { return false };
    let wide = |text: &Path| text.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (verb, program, mark) = (wide("runas".as_ref()), wide(&program), wide(STARTED.as_ref()));
    let answer = unsafe {
        ShellExecuteW(ptr::null_mut(), verb.as_ptr(), program.as_ptr(), mark.as_ptr(), ptr::null(), SW_SHOWNORMAL)
    };
    answer as usize > 32
}
