use super::*;

// The tracker is process-global; serialize the tests so they cannot
// observe each other's key state when cargo runs them in parallel.
static TEST_LOCK: Mutex<()> = Mutex::new(());

const VK_LWIN: u16 = 0x5B;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;

#[test]
fn notes_down_and_up_and_deduplicates() {
    let _guard = TEST_LOCK.lock().unwrap();
    release_all();

    note_down(VK_LWIN);
    note_down(VK_LWIN); // duplicate must not be recorded twice
    note_down(VK_CONTROL);
    assert_eq!(held_count(), 2);

    note_up(VK_LWIN);
    assert_eq!(held_count(), 1);
    note_up(VK_LWIN); // unknown/up-again is a no-op
    assert_eq!(held_count(), 1);
    note_up(VK_CONTROL);
    assert_eq!(held_count(), 0);
    release_all();
}

#[test]
fn release_all_drains_in_press_order_and_is_idempotent() {
    let _guard = TEST_LOCK.lock().unwrap();
    release_all();

    note_down(VK_CONTROL);
    note_down(VK_LWIN);
    note_down(VK_MENU);
    note_up(VK_LWIN); // released normally; must not appear in the drain

    assert_eq!(release_all(), vec![VK_CONTROL, VK_MENU]);
    assert_eq!(release_all(), Vec::<u16>::new());
    assert_eq!(held_count(), 0);

    note_down(VK_LWIN);
    assert_eq!(release_all(), vec![VK_LWIN]);
}
