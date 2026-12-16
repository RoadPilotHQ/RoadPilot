//! Platform-specific helpers used by the application, kept out of the control module.

/// Raises the calling thread to `THREAD_PRIORITY_HIGHEST` within the process's normal priority
/// class. Returns whether it succeeded.
///
/// Used only for the two control threads (the loop and its timer), which sleep almost all the
/// time. Measured on Windows under full CPU load: at normal priority, 17 % of their 40 ms
/// intervals exceeded 50 ms; at this priority none exceeded 41 ms (see `docs/timing.md`). The
/// process priority class and the system timer resolution are not changed.
#[cfg(windows)]
pub fn raise_current_thread_priority() -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };
    // SAFETY: GetCurrentThread returns a pseudo handle that is always valid for the calling
    // thread; SetThreadPriority only changes that thread's scheduling priority.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) != 0 }
}

/// No portable equivalent without elevated privileges; the threads keep their priority.
#[cfg(not(windows))]
pub fn raise_current_thread_priority() -> bool {
    false
}

/// Sets the calling thread to `THREAD_PRIORITY_ABOVE_NORMAL`: above ordinary threads, but
/// below the two control threads, which therefore always preempt it. Used only by the
/// diagnostic recorder's frame observer, so that it keeps up with 60 Hz telemetry under load.
#[cfg(windows)]
pub fn raise_current_thread_priority_above_normal() -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    // SAFETY: as in `raise_current_thread_priority`.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) != 0 }
}

#[cfg(not(windows))]
pub fn raise_current_thread_priority_above_normal() -> bool {
    false
}

/// Whether a key that steers left or right is down now, as Windows reports the physical
/// keyboard: the `A` and `D` positions (whatever the layout prints on them) and the arrow keys.
/// Nothing RoadPilot sends to the game appears here; the input plugin's device exists only
/// inside the game. Only these four keys are read, and nothing is stored.
///
/// Windows reports no keys while the foreground window belongs to a process with higher
/// privileges, which is why [`game_in_foreground`] is used to prove the path first.
#[cfg(windows)]
pub fn steering_keys() -> (bool, bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MAPVK_VSC_TO_VK, MapVirtualKeyW, VK_LEFT, VK_RIGHT,
    };
    const SCAN_A: u32 = 0x1E;
    const SCAN_D: u32 = 0x20;
    // SAFETY: both functions take plain integers and only read input state.
    let down = |key: i32| unsafe { GetAsyncKeyState(key) } < 0;
    let at = |scan: u32| unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK) } as i32;
    (
        down(at(SCAN_A)) || down(i32::from(VK_LEFT)),
        down(at(SCAN_D)) || down(i32::from(VK_RIGHT)),
    )
}

/// Whether ATS or ETS2 owns the foreground window.
#[cfg(windows)]
pub fn game_in_foreground() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    let mut name = [0_u16; 1024];
    let mut length = name.len() as u32;
    // SAFETY: the process handle is checked before use and closed, the buffer outlives the
    // call and `length` holds its size.
    let found = unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if handle.is_null() {
            return false;
        }
        let ok = QueryFullProcessImageNameW(handle, 0, name.as_mut_ptr(), &mut length);
        CloseHandle(handle);
        ok != 0
    };
    let path = String::from_utf16_lossy(&name[..(length as usize).min(name.len())]).to_lowercase();
    found
        && ["\\amtrucks.exe", "\\eurotrucks2.exe"]
            .iter()
            .any(|game| path.ends_with(game))
}

/// Windows version as `major.minor build`, for the activity log.
#[cfg(windows)]
pub fn os_version() -> Option<String> {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    // Not `GetVersionExW`: without a compatibility manifest it reports Windows 8 (6.2).
    // SAFETY: the structure is plain data with its size set, as the function requires.
    unsafe {
        let mut info: OSVERSIONINFOW = std::mem::zeroed();
        info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        (RtlGetVersion(&mut info) >= 0).then(|| {
            format!(
                "{}.{} Build {}",
                info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
            )
        })
    }
}

#[cfg(not(windows))]
pub fn os_version() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn the_windows_version_is_the_real_one() {
        let version = super::os_version().unwrap();
        // Windows 10 and 11 both report 10.0; the build tells them apart.
        assert!(version.starts_with("10.0 Build "), "{version}");
    }

    #[test]
    fn raising_the_priority_of_a_fresh_thread_is_reported() {
        let raised = std::thread::spawn(super::raise_current_thread_priority)
            .join()
            .unwrap();
        assert_eq!(raised, cfg!(windows));
        let above_normal = std::thread::spawn(super::raise_current_thread_priority_above_normal)
            .join()
            .unwrap();
        assert_eq!(above_normal, cfg!(windows));
    }
}
