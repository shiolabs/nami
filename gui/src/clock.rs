//! Local time in the computer's current time zone. tzset is called each time because
//! localtime_r keeps the zone it first read; re-reading /etc/localtime is just a stat.

pub fn local(at: i64) -> libc::tm {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        tzset();
        libc::localtime_r(&at, &mut tm);
    }
    tm
}

pub fn local_now() -> libc::tm {
    local(unsafe { libc::time(std::ptr::null_mut()) })
}

unsafe extern "C" {
    fn tzset();
}
