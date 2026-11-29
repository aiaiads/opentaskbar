use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW,
};
use windows_sys::core::PCWSTR;
use windows_sys::w;

struct HiddenWindow(HWND);

impl HiddenWindow {
    fn new(style: u32, title: PCWSTR) -> Self {
        // SAFETY: STATIC is a system window class. No window is shown or activated.
        let hwnd = unsafe {
            CreateWindowExW(
                style,
                w!("STATIC"),
                title,
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                200,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        Self(hwnd)
    }
}

impl Drop for HiddenWindow {
    fn drop(&mut self) {
        // SAFETY: The same test thread owns the fixture window.
        unsafe { DestroyWindow(self.0) };
    }
}

#[test]
fn background_app_lookup_skips_utility_windows_and_finds_a_hidden_app_window() {
    let pid = std::process::id();
    let _utility = HiddenWindow::new(WS_EX_TOOLWINDOW, w!("Utility"));
    let _untitled = HiddenWindow::new(0, w!(""));
    let _no_activate = HiddenWindow::new(WS_EX_NOACTIVATE, w!("Notification"));
    assert_eq!(find_app_window(pid), None);

    let app = HiddenWindow::new(0, w!("Application window"));
    assert_eq!(find_app_window(pid), Some(app.0 as usize));
}

#[test]
fn running_window_carries_the_packaged_aumid() {
    let window = RunningWindow {
        hwnd: 42,
        pid: 7,
        title: "WhatsApp".into(),
        exe_path: r"C:\WhatsApp.Root.exe".into(),
        aumid: "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into(),
        is_foreground: false,
    };
    let cloned = window.clone();
    assert_eq!(cloned.aumid, "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App");
    assert_eq!(cloned.exe_path, r"C:\WhatsApp.Root.exe");
    assert_eq!(cloned.hwnd, 42);

    let classic = RunningWindow {
        aumid: String::new(),
        ..window
    };
    assert!(classic.aumid.is_empty());
}

#[test]
fn process_info_rejects_an_invalid_pid_and_aumid_rejects_a_null_handle() {
    assert!(process_info(u32::MAX).is_none());
    assert!(process_image_path(u32::MAX).is_none());
    // A null process handle is never a packaged app.
    assert!(process_aumid(std::ptr::null_mut()).is_empty());
}

#[test]
fn async_snapshot_delivers_a_vector_without_blocking() {
    let (tx, rx) = mpsc::channel();
    enumerate_windows_async(tx);
    let snapshot = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("worker must deliver a snapshot");
    // In a headless CI run there may be no eligible windows; elevated or
    // restricted windows may legitimately have an empty `exe_path`, so only
    // require valid top-level identity fields.
    assert!(
        snapshot
            .iter()
            .all(|window| window.hwnd != 0 && window.pid != 0 && !window.title.is_empty())
    );
}

#[test]
fn enumeration_apartment_balances_com_init_and_tolerates_changed_mode() {
    use windows::Win32::System::Com::COINIT_MULTITHREADED;

    std::thread::spawn(|| {
        // SAFETY: fresh thread initializes STA, then verifies RAII drop balances it.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        assert!(hr.is_ok());
        let apartment = EnumerationApartment(hr.is_ok());
        drop(apartment);

        // Switch thread to MTA, then verify STA init returns RPC_E_CHANGED_MODE
        // without owning the foreign apartment.
        let mta = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(mta.is_ok());
        let mta_guard = EnumerationApartment(mta.is_ok());
        let changed = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        assert_eq!(changed, RPC_E_CHANGED_MODE);
        let nested = EnumerationApartment(changed.is_ok());
        assert!(!nested.0);
        drop(nested);
        drop(mta_guard);
    })
    .join()
    .expect("COM apartment guard must not fault");
}
