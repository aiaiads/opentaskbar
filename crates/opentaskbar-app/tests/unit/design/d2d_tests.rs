use super::*;
use std::cell::RefCell;

#[test]
fn end_draw_runs_even_when_draw_fails() {
    let ended = RefCell::new(0);
    let result: Result<(), &str> = with_surface_draw(
        || Err("brush creation failed"),
        || {
            *ended.borrow_mut() += 1;
            Ok(())
        },
    );
    assert_eq!(result, Err("brush creation failed"));
    assert_eq!(*ended.borrow(), 1, "EndDraw must run on the error path");
}

#[test]
fn end_draw_error_is_reported_when_draw_succeeds() {
    let result: Result<u8, &str> = with_surface_draw(|| Ok(7), || Err("EndDraw failed"));
    assert_eq!(result, Err("EndDraw failed"));
}

#[test]
fn successful_draw_returns_its_value() {
    let result: Result<u8, &str> = with_surface_draw(|| Ok(42), || Ok(()));
    assert_eq!(result, Ok(42));
}

#[test]
fn transform_is_restored_when_a_brush_fails() {
    // Models `SetTransform(&combined)` followed by a failing
    // `CreateSolidColorBrush(...)?`: the guard must put `previous` back.
    let current = RefCell::new(99.0_f32);
    let previous = 1.0_f32;
    *current.borrow_mut() = 2.0;
    let restore_fails = || -> Result<(), &str> {
        let _guard = TransformGuard::new(&previous, |value| *current.borrow_mut() = *value);
        // Simulated brush-creation failure.
        Err("brush failed")?;
        Ok(())
    };
    assert_eq!(restore_fails(), Err("brush failed"));
    assert_eq!(
        *current.borrow(),
        previous,
        "transform must be restored on the error path"
    );
}
