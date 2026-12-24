//! The window cycle behind PC Mode's Focus Next / Previous Window (Ctrl+Alt+J / K by default),
//! port of `Helpers/HotkeyBindings.swift`. No I/O.
//!
//! The cycle follows creation order (task id), not the z-order: focusing a window raises it, so
//! stepping through the z-order would bounce between the two top windows and J and K would not
//! undo each other. With no focused window, `next` starts at the first and `previous` at the last.

/// The task id after `focused` in `task_ids`, wrapping around.
pub fn next(task_ids: &[u32], focused: Option<u32>) -> Option<u32> {
    step(task_ids, focused, true)
}

/// The task id before `focused` in `task_ids`, wrapping around.
pub fn previous(task_ids: &[u32], focused: Option<u32>) -> Option<u32> {
    step(task_ids, focused, false)
}

fn step(task_ids: &[u32], focused: Option<u32>, forward: bool) -> Option<u32> {
    let mut ordered = task_ids.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    let n = ordered.len();
    if n == 0 {
        return None;
    }
    let Some(i) = focused.and_then(|f| ordered.iter().position(|t| *t == f)) else {
        return if forward { ordered.first().copied() } else { ordered.last().copied() };
    };
    let j = if forward { (i + 1) % n } else { (i + n - 1) % n };
    ordered.get(j).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_by_task_id_and_wraps() {
        let ids = [30, 10, 20];
        assert_eq!(next(&ids, Some(10)), Some(20));
        assert_eq!(next(&ids, Some(30)), Some(10));
        assert_eq!(previous(&ids, Some(10)), Some(30));
        assert_eq!(previous(&ids, Some(20)), Some(10));
        for f in ids {
            assert_eq!(previous(&ids, next(&ids, Some(f))), Some(f));
        }
    }

    #[test]
    fn no_focus_or_unknown_focus_starts_at_an_end() {
        let ids = [5, 3, 9];
        assert_eq!(next(&ids, None), Some(3));
        assert_eq!(previous(&ids, None), Some(9));
        assert_eq!(next(&ids, Some(42)), Some(3));
        assert_eq!(next(&[], None), None);
        assert_eq!(next(&[7], Some(7)), Some(7));
    }
}
