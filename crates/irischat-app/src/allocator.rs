/// Configure glibc malloc arenas and thresholds on Linux GNU so short-lived
/// image decode buffers are returned to the OS instead of staying pinned in
/// dozens of per-thread arenas (matching `main`'s 79 MB RSS profile).
pub fn configure_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        unsafe extern "C" {
            fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        const M_TRIM_THRESHOLD: std::ffi::c_int = -1;
        const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
        const M_ARENA_MAX: std::ffi::c_int = -8;
        let _ = mallopt(M_ARENA_MAX, 2);
        let _ = mallopt(M_MMAP_THRESHOLD, 128 * 1024);
        let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
    }
}

/// Hint glibc on Linux GNU to release freed heap pages back to the OS.
pub fn trim_allocator_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        let _ = malloc_trim(0);
    }
}
