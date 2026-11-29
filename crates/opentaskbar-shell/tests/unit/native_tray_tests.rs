use super::*;

#[test]
fn lease_rejects_our_own_process_and_null_handles() {
    let ours = TaskbarLease {
        hwnd: 1,
        pid: std::process::id(),
    };
    assert!(!ours.is_valid());
    let null = TaskbarLease { hwnd: 0, pid: 4 };
    assert!(!null.is_valid());
}
