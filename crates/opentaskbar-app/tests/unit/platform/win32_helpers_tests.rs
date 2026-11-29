use super::*;

#[test]
fn wide_is_null_terminated_and_preserves_non_ascii() {
    assert_eq!(wide(""), vec![0]);
    assert_eq!(wide("AB"), vec![b'A' as u16, b'B' as u16, 0]);
    assert_eq!(wide("ğ"), vec![0x011F, 0]);
}
