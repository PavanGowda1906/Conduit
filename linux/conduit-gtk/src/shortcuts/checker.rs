//! Validation and conflict rules (port of `ShortcutConflictChecker`). No GTK, no I/O.

use std::collections::BTreeMap;
use std::fmt;

use super::catalog::{ShortcutAction, ShortcutScope};
use super::model::{Key, KeyCombo, Modifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationError {
    /// A typing or navigation key without Ctrl, Alt or Super (F-keys and media keys are fine alone).
    NeedsModifier,
    /// The desktop, the kernel's VT switcher or Conduit's own fixed shortcuts own the combination.
    Reserved(&'static str),
}

impl ValidationError {
    pub fn message(&self) -> String {
        match self {
            ValidationError::NeedsModifier => "Add Ctrl, Alt or Super to this key (F-keys work on their own)".to_owned(),
            ValidationError::Reserved(owner) => format!("Reserved for {owner}"),
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

fn is(combo: KeyCombo, key: &str, mods: Modifiers) -> bool {
    combo.mods == mods && Key::from_name(key) == Some(combo.key)
}

/// Owned by the desktop or the kernel in every app on common Linux desktops (GNOME, KDE, Hyprland
/// defaults, the VT switcher). Compositors usually swallow these before any app sees them.
pub fn system_owner(combo: KeyCombo) -> Option<&'static str> {
    let alt = Modifiers::ALT;
    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    if is(combo, "Tab", alt) || is(combo, "Tab", alt | Modifiers::SHIFT) {
        return Some("the window switcher");
    }
    if is(combo, "F4", alt) {
        return Some("closing windows");
    }
    if is(combo, "Delete", ctrl_alt) {
        return Some("the session menu");
    }
    if is(combo, "BackSpace", ctrl_alt) {
        return Some("the X server");
    }
    if combo.mods == ctrl_alt && combo.key.is_function() {
        return Some("virtual terminal switching");
    }
    if is(combo, "l", Modifiers::SUPER) || is(combo, "l", ctrl_alt) {
        return Some("Lock Screen");
    }
    if is(combo, "t", ctrl_alt) {
        return Some("the terminal launcher");
    }
    None
}

/// Conduit's fixed in-window shortcuts (Quit, Close Window, text editing).
pub fn app_owner(combo: KeyCombo) -> Option<&'static str> {
    let ctrl = Modifiers::CTRL;
    let table: [(&str, Modifiers, &'static str); 8] = [
        ("q", ctrl, "Quit Conduit"),
        ("w", ctrl, "Close Window"),
        ("z", ctrl, "Undo"),
        ("z", ctrl | Modifiers::SHIFT, "Redo"),
        ("x", ctrl, "Cut"),
        ("c", ctrl, "Copy"),
        ("v", ctrl, "Paste"),
        ("a", ctrl, "Select All"),
    ];
    table.iter().find(|(k, m, _)| is(combo, k, *m)).map(|(_, _, owner)| *owner)
}

/// `None` when `combo` may be bound in `scope`.
pub fn validate(combo: KeyCombo, scope: ShortcutScope) -> Option<ValidationError> {
    if !combo.key.works_alone() && !combo.mods.has_chord_modifier() {
        return Some(ValidationError::NeedsModifier);
    }
    if let Some(owner) = system_owner(combo) {
        return Some(ValidationError::Reserved(owner));
    }
    // Every scope that can be live while a Conduit window is focused.
    if scope.overlaps(ShortcutScope::AppActions) {
        if let Some(owner) = app_owner(combo) {
            return Some(ValidationError::Reserved(owner));
        }
    }
    None
}

/// Actions other than `action` bound to `combo` in a scope that overlaps `action`'s, in
/// [`ShortcutAction::ALL`] order.
pub fn conflicts(
    action: ShortcutAction,
    combo: KeyCombo,
    bindings: &BTreeMap<ShortcutAction, KeyCombo>,
) -> Vec<ShortcutAction> {
    ShortcutAction::ALL
        .into_iter()
        .filter(|other| {
            *other != action && bindings.get(other) == Some(&combo) && other.scope().overlaps(action.scope())
        })
        .collect()
}

/// Every bound action that shares its combo with another in an overlapping scope, mapped to the
/// actions it collides with.
pub fn all_conflicts(
    bindings: &BTreeMap<ShortcutAction, KeyCombo>,
) -> BTreeMap<ShortcutAction, Vec<ShortcutAction>> {
    let mut by_combo: BTreeMap<KeyCombo, Vec<ShortcutAction>> = BTreeMap::new();
    for (action, combo) in bindings {
        by_combo.entry(*combo).or_default().push(*action);
    }
    let mut out = BTreeMap::new();
    for actions in by_combo.values().filter(|a| a.len() > 1) {
        for action in actions {
            let others: Vec<ShortcutAction> =
                actions.iter().copied().filter(|o| o != action && o.scope().overlaps(action.scope())).collect();
            if !others.is_empty() {
                out.insert(*action, others);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShortcutAction as A;

    fn c(s: &str) -> KeyCombo {
        KeyCombo::parse(s).expect("combo")
    }

    #[test]
    fn needs_a_chord_modifier_unless_function_or_media() {
        assert_eq!(validate(c("m"), ShortcutScope::AppActions), Some(ValidationError::NeedsModifier));
        assert_eq!(validate(c("<Shift>m"), ShortcutScope::MirrorMode), Some(ValidationError::NeedsModifier));
        assert_eq!(validate(c("F5"), ShortcutScope::AppActions), None);
        assert_eq!(validate(c("XF86AudioMute"), ShortcutScope::MirrorMode), None);
        assert_eq!(validate(c("<Super>m"), ShortcutScope::PcMode), None);
    }

    #[test]
    fn system_combos_are_reserved_everywhere() {
        for scope in ShortcutScope::ALL {
            assert!(matches!(validate(c("<Alt>Tab"), scope), Some(ValidationError::Reserved(_))));
            assert!(matches!(validate(c("<Control><Alt>F3"), scope), Some(ValidationError::Reserved(_))));
            assert!(matches!(validate(c("<Control><Alt>Delete"), scope), Some(ValidationError::Reserved(_))));
            assert!(matches!(validate(c("<Super>l"), scope), Some(ValidationError::Reserved(_))));
        }
        assert_eq!(validate(c("<Control><Alt><Shift>F3"), ShortcutScope::PcMode), None);
    }

    #[test]
    fn app_combos_are_reserved_only_where_conduit_is_focused() {
        assert_eq!(validate(c("<Control>q"), ShortcutScope::AppNavigation), Some(ValidationError::Reserved("Quit Conduit")));
        assert_eq!(validate(c("<Control>c"), ShortcutScope::PcMode), Some(ValidationError::Reserved("Copy")));
        // The phone's screen can be in a Conduit window.
        assert_eq!(validate(c("<Control>q"), ShortcutScope::MirrorMode), Some(ValidationError::Reserved("Quit Conduit")));
        assert!(ValidationError::Reserved("Copy").message().contains("Copy"));
    }

    #[test]
    fn conflicts_respect_scope_overlap() {
        let mut b = BTreeMap::new();
        b.insert(A::ShowHome, c("<Control>1"));
        b.insert(A::MirrorBack, c("<Control><Alt>b"));
        b.insert(A::PcSnapLeft, c("<Control><Alt>Left"));
        // Same scope family.
        assert_eq!(conflicts(A::ToggleMirror, c("<Control>1"), &b), vec![A::ShowHome]);
        // PC Mode overlaps the app scopes.
        assert_eq!(conflicts(A::PcStop, c("<Control>1"), &b), vec![A::ShowHome]);
        // So does Mirror Mode; only Mirror and PC Mode are never live together.
        assert_eq!(conflicts(A::MirrorStop, c("<Control>1"), &b), vec![A::ShowHome]);
        assert!(conflicts(A::PcBack, c("<Control><Alt>b"), &b).is_empty());
        assert_eq!(conflicts(A::MirrorHome, c("<Control><Alt>b"), &b), vec![A::MirrorBack]);
        // An action never conflicts with itself.
        assert!(conflicts(A::ShowHome, c("<Control>1"), &b).is_empty());
    }

    #[test]
    fn all_conflicts_lists_both_sides() {
        let mut b = BTreeMap::new();
        b.insert(A::ShowHome, c("<Control>1"));
        b.insert(A::ToggleCamera, c("<Control>1"));
        b.insert(A::MirrorBack, c("<Control><Alt>1"));
        b.insert(A::PcBack, c("<Control><Alt>1"));
        let all = all_conflicts(&b);
        assert_eq!(all.get(&A::ShowHome), Some(&vec![A::ToggleCamera]));
        assert_eq!(all.get(&A::ToggleCamera), Some(&vec![A::ShowHome]));
        assert_eq!(all.get(&A::MirrorBack), None);
    }
}
