use super::*;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn temp_store_path() -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!(
            "opentaskbar-app-local-widgets-{}-{sequence}",
            std::process::id()
        ))
        .join("widget-data.json")
}

#[test]
fn quick_notes_and_todo_specs_show_empty_state_without_sample_records() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();

    let quick_notes = quick_notes_spec(&store, &QuickNotesView::default(), true);
    let todo = todo_spec(&store, &TodoView::default(), true);
    assert!(
        quick_notes
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::Note(text) if text == &opentaskbar_core::i18n::t("QuickNotesEmpty")))
    );
    assert!(
        todo.blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::Note(text) if text == &opentaskbar_core::i18n::t("TodoEmpty")))
    );
    assert!(
        !quick_notes
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::ActionRow { .. }))
    );
    assert!(
        !todo
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::ActionRow { .. }))
    );

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn local_widget_store_publishes_only_after_persistent_write() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();
    store
        .transact(|data| {
            data.add_note("Local note".to_owned(), "Body".to_owned(), 1)?;
            data.add_task("Local task".to_owned(), 2)?;
            Ok(())
        })
        .expect("local records should persist");

    let persisted = load_from(&path).expect("store should be readable after write");
    assert_eq!(persisted.notes()[0].title, "Local note");
    assert_eq!(persisted.tasks()[0].title, "Local task");
    let notes_spec = quick_notes_spec(&store, &QuickNotesView::default(), true);
    let todo_spec = todo_spec(&store, &TodoView::default(), true);
    assert!(notes_spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::ActionRow { title, .. } if title == "Local note"
    )));
    assert!(todo_spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::ActionRow { title, .. } if title == "Local task"
    )));

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}

#[test]
fn local_widget_store_recovers_an_unfinished_note_draft() {
    let path = temp_store_path();
    let mut store = LocalWidgetStore::at(path.clone());
    store.ensure_loaded();
    let draft = QuickNotesView {
        creating: true,
        title: "Working draft".to_owned(),
        body: "Keep this after closing.".to_owned(),
        dirty: true,
        ..QuickNotesView::default()
    };
    persist_note_draft(&mut store, &draft).expect("draft should persist");
    let persisted = load_from(&path).expect("draft should be readable");
    let persisted_draft = persisted.quick_note_draft().expect("draft should exist");
    assert_eq!(persisted_draft.note_id, None);
    assert_eq!(persisted_draft.title, draft.title);
    assert_eq!(persisted_draft.body, draft.body);

    let mut recovered = QuickNotesView::default();
    restore_note_draft(&store, &mut recovered);
    assert!(recovered.creating);
    assert!(recovered.dirty);
    assert_eq!(recovered.title, "Working draft");
    assert_eq!(recovered.body, "Keep this after closing.");
    assert_eq!(recovered.message_key, Some("QuickNotesDraftRestored"));

    drop(fs::remove_dir_all(
        path.parent().expect("temporary directory"),
    ));
}
