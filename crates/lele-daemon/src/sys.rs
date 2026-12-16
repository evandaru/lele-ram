use std::ffi::CString;
use std::time::{SystemTime, UNIX_EPOCH};

extern "C" {
    fn sysconf(name: i32) -> i64;
    fn chmod(pathname: *const i8, mode: u32) -> i32;
}

const _SC_CLK_TCK: i32 = 2;

pub fn clock_ticks_per_sec() -> u64 {
    let v = unsafe { sysconf(_SC_CLK_TCK) };
    if v > 0 {
        v as u64
    } else {
        100
    }
}

pub fn set_socket_permissions(path: &str, mode: u32) {
    if let Ok(cstr) = CString::new(path) {
        unsafe {
            chmod(cstr.as_ptr(), mode);
        }
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
