//! Shipped defaults plus the user's overrides (port of `ShortcutStore.swift`). No GTK.
//!
//! Only overrides are persisted, including explicit unassignments, so a default added in a later
//! version reaches existing users unless they changed that action. Entries for action ids this
//! build does not know are kept as they are and written back. The file is
//! `$XDG_CONFIG_HOME/conduit/shortcuts.json`, mode 0600, replaced atomically:
//!
//! `{"version":1,"bindings":{"action.mirror":{"accel":"<Control>m"},"mirror.back":{"unassigned":true}}}`

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::catalog::{ShortcutAction, ShortcutScope};
use super::checker::{conflicts, validate, ValidationError};
use super::model::KeyCombo;

pub const FILE_NAME: &str = "shortcuts.json";
const VERSION: u64 = 1;

/// A user's choice for one action, stored only when it differs from the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Override {
    Combo(KeyCombo),
    /// Explicitly cleared, even though the action ships with a default.
    Unassigned,
}

/// Result of [`ShortcutStore::assign`] / [`ShortcutStore::reassign`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Assignment {
    Saved,
    /// The action already had that combo.
    Unchanged,
    Invalid(ValidationError),
    /// Not saved: other actions in an overlapping scope use the combo. `reassign` takes it over.
    Conflict(Vec<ShortcutAction>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShortcutStore {
    overrides: BTreeMap<ShortcutAction, Override>,
    unknown: Map<String, Value>,
}

impl ShortcutStore {
    pub fn new() -> ShortcutStore {
        ShortcutStore::default()
    }

    // ---- Reading ----

    /// The live binding: the override, else the default. `None` is unassigned.
    pub fn combo(&self, action: ShortcutAction) -> Option<KeyCombo> {
        match self.overrides.get(&action) {
            Some(Override::Combo(c)) => Some(*c),
            Some(Override::Unassigned) => None,
            None => action.default_combo().filter(|_| self.waiting_default(action).is_none()),
        }
    }

    /// A shipped key that the user gave to other actions, and those. An untouched action has no key until
    /// that one is free. Never stored, so it is not mistaken for the user's choice.
    pub fn waiting_default(&self, action: ShortcutAction) -> Option<(KeyCombo, Vec<ShortcutAction>)> {
        if self.overrides.contains_key(&action) {
            return None;
        }
        let shipped = action.default_combo()?;
        let chosen = self.overrides.iter().filter_map(|(a, o)| match o {
            Override::Combo(c) => Some((*a, *c)),
            Override::Unassigned => None,
        });
        let holders = conflicts(action, shipped, &chosen.collect());
        (!holders.is_empty()).then_some((shipped, holders))
    }

    /// Every assigned action and its combo.
    pub fn bindings(&self) -> BTreeMap<ShortcutAction, KeyCombo> {
        ShortcutAction::ALL.into_iter().filter_map(|a| self.combo(a).map(|c| (a, c))).collect()
    }

    pub fn bindings_in(&self, scope: ShortcutScope) -> BTreeMap<ShortcutAction, KeyCombo> {
        ShortcutAction::in_scope(scope).filter_map(|a| self.combo(a).map(|c| (a, c))).collect()
    }

    pub fn is_customized(&self, action: ShortcutAction) -> bool {
        self.overrides.contains_key(&action)
    }

    pub fn has_customizations(&self) -> bool {
        !self.overrides.is_empty()
    }

    pub fn overrides(&self) -> &BTreeMap<ShortcutAction, Override> {
        &self.overrides
    }

    // ---- Changing (each returns whether anything changed; the caller persists) ----

    /// Validates `combo` for the action's scope, then saves it unless another action in an
    /// overlapping scope already uses it.
    pub fn assign(&mut self, combo: KeyCombo, action: ShortcutAction) -> Assignment {
        if let Some(e) = validate(combo, action.scope()) {
            return Assignment::Invalid(e);
        }
        if self.combo(action) == Some(combo) {
            return Assignment::Unchanged;
        }
        let others = conflicts(action, combo, &self.bindings());
        if !others.is_empty() {
            return Assignment::Conflict(others);
        }
        self.write(&[(action, Some(combo))]);
        Assignment::Saved
    }

    /// Gives `combo` to `action` and unassigns every action in an overlapping scope that had it.
    pub fn reassign(&mut self, combo: KeyCombo, action: ShortcutAction) -> Assignment {
        if let Some(e) = validate(combo, action.scope()) {
            return Assignment::Invalid(e);
        }
        let mut changes = vec![(action, Some(combo))];
        changes.extend(conflicts(action, combo, &self.bindings()).into_iter().map(|o| (o, None)));
        if changes.len() == 1 && self.combo(action) == Some(combo) {
            return Assignment::Unchanged;
        }
        if self.write(&changes) {
            Assignment::Saved
        } else {
            Assignment::Unchanged
        }
    }

    pub fn unassign(&mut self, action: ShortcutAction) -> bool {
        (self.combo(action).is_some() || self.waiting_default(action).is_some()) && self.write(&[(action, None)])
    }

    /// Back to the shipped default (which may itself be unassigned).
    pub fn reset(&mut self, action: ShortcutAction) -> bool {
        self.overrides.remove(&action).is_some()
    }

    /// Every action back to its default. Entries for unknown action ids are dropped too.
    pub fn reset_all(&mut self) -> bool {
        let changed = !self.overrides.is_empty() || !self.unknown.is_empty();
        self.overrides.clear();
        self.unknown.clear();
        changed
    }

    /// Applies `changes` (`None`: unassign), storing only what differs from the defaults.
    fn write(&mut self, changes: &[(ShortcutAction, Option<KeyCombo>)]) -> bool {
        let mut next = self.overrides.clone();
        for (action, combo) in changes {
            if *combo == action.default_combo() {
                next.remove(action);
            } else if let Some(c) = combo {
                next.insert(*action, Override::Combo(*c));
            } else {
                next.insert(*action, Override::Unassigned);
            }
        }
        if next == self.overrides {
            return false;
        }
        self.overrides = next;
        true
    }

    // ---- Persistence ----

    /// `$XDG_CONFIG_HOME/conduit/shortcuts.json`.
    pub fn default_path(config_dir: &Path) -> PathBuf {
        config_dir.join(FILE_NAME)
    }

    /// Parses the file's JSON. Unreadable data counts as no overrides; it is only replaced on the
    /// next change. Invalid entries for known actions are dropped.
    pub fn from_json(text: &str) -> ShortcutStore {
        let mut store = ShortcutStore::default();
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else { return store };
        let Some(Value::Object(bindings)) = root.get("bindings") else { return store };
        for (id, entry) in bindings {
            match ShortcutAction::from_id(id) {
                Some(action) => {
                    if let Some(o) = parse_entry(entry) {
                        // A stored value equal to the default is not an override.
                        if !matches!(o, Override::Combo(c) if Some(c) == action.default_combo()) {
                            store.overrides.insert(action, o);
                        }
                    }
                }
                None => {
                    store.unknown.insert(id.clone(), entry.clone());
                }
            }
        }
        store
    }

    /// The file's JSON, or `None` when there is nothing to store (the file should be removed).
    pub fn to_json(&self) -> Option<String> {
        let mut bindings = self.unknown.clone();
        for (action, o) in &self.overrides {
            let entry = match o {
                Override::Combo(c) => json!({ "accel": c.to_accel() }),
                Override::Unassigned => json!({ "unassigned": true }),
            };
            bindings.insert(action.id().to_owned(), entry);
        }
        if bindings.is_empty() {
            return None;
        }
        serde_json::to_string_pretty(&json!({ "version": VERSION, "bindings": Value::Object(bindings) })).ok()
    }

    /// Reads `path`; a missing or unreadable file is an empty store.
    pub fn load(path: &Path) -> ShortcutStore {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_json(&text),
            Err(_) => ShortcutStore::default(),
        }
    }

    /// Writes `path` atomically with mode 0600 (its directory 0700), or removes it when there are
    /// no overrides. Blocking: call off the main thread.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        match self.to_json() {
            None => match std::fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
            Some(text) => write_private(path, text.as_bytes()),
        }
    }
}

fn parse_entry(entry: &Value) -> Option<Override> {
    let obj = entry.as_object()?;
    if obj.get("unassigned").and_then(Value::as_bool) == Some(true) {
        return Some(Override::Unassigned);
    }
    KeyCombo::parse(obj.get("accel")?.as_str()?).ok().map(Override::Combo)
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent directory"))?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(FILE_NAME);
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShortcutAction as A;

    fn c(s: &str) -> KeyCombo {
        KeyCombo::parse(s).expect("combo")
    }

    #[test]
    fn defaults_without_overrides() {
        let s = ShortcutStore::new();
        assert_eq!(s.combo(A::ToggleMirror), Some(c("<Control>m")));
        assert_eq!(s.combo(A::PcStop), None);
        assert!(!s.has_customizations());
        assert_eq!(s.to_json(), None);
        assert_eq!(s.bindings_in(ShortcutScope::MirrorMode).len(), 5);
    }

    #[test]
    fn assign_validates_and_detects_conflicts() {
        let mut s = ShortcutStore::new();
        assert_eq!(s.assign(c("m"), A::ToggleCamera), Assignment::Invalid(ValidationError::NeedsModifier));
        assert_eq!(s.assign(c("<Control>m"), A::ToggleMirror), Assignment::Unchanged);
        assert_eq!(s.assign(c("<Control>m"), A::ToggleCamera), Assignment::Conflict(vec![A::ToggleMirror]));
        assert!(!s.has_customizations());
        assert_eq!(s.assign(c("<Control><Shift>c"), A::ToggleCamera), Assignment::Saved);
        assert!(s.is_customized(A::ToggleCamera));
        // Mirror Mode is live beside the app's shortcuts, never beside PC Mode's.
        assert_eq!(s.assign(c("<Control>m"), A::MirrorStop), Assignment::Conflict(vec![A::ToggleMirror]));
        assert_eq!(s.assign(c("<Control><Alt>j"), A::MirrorStop), Assignment::Saved);
    }

    #[test]
    fn reassign_takes_the_combo_over() {
        let mut s = ShortcutStore::new();
        assert_eq!(s.reassign(c("<Control>m"), A::ToggleCamera), Assignment::Saved);
        assert_eq!(s.combo(A::ToggleCamera), Some(c("<Control>m")));
        assert_eq!(s.combo(A::ToggleMirror), None);
        assert_eq!(s.overrides().get(&A::ToggleMirror), Some(&Override::Unassigned));
        assert_eq!(s.reassign(c("<Control>m"), A::ToggleCamera), Assignment::Unchanged);
    }

    #[test]
    fn a_new_default_does_not_take_a_key_the_user_gave_away() {
        // Chosen when Search had no key of its own.
        let mut s = ShortcutStore::from_json(r#"{"version":1,"bindings":{"action.camera":{"accel":"<Control>k"}}}"#);
        assert_eq!(s.combo(A::ToggleCamera), Some(c("<Control>k")));
        assert_eq!(s.combo(A::OpenCommands), None);
        assert_eq!(s.waiting_default(A::OpenCommands), Some((c("<Control>k"), vec![A::ToggleCamera])));
        assert!(crate::shortcuts::checker::all_conflicts(&s.bindings()).is_empty());
        assert!(!s.is_customized(A::OpenCommands) && !s.to_json().is_some_and(|j| j.contains("nav.commands")));
        // Free again.
        assert!(s.reset(A::ToggleCamera));
        assert_eq!(s.combo(A::OpenCommands), Some(c("<Control>k")));
        // Taken over from the row that waits.
        assert_eq!(s.assign(c("<Control>k"), A::ToggleCamera), Assignment::Conflict(vec![A::OpenCommands]));
        assert_eq!(s.reassign(c("<Control>k"), A::ToggleCamera), Assignment::Saved);
        assert_eq!(s.reassign(c("<Control>k"), A::OpenCommands), Assignment::Saved);
        assert_eq!((s.combo(A::OpenCommands), s.combo(A::ToggleCamera)), (Some(c("<Control>k")), None));
    }

    #[test]
    fn default_values_are_not_stored() {
        let mut s = ShortcutStore::new();
        assert_eq!(s.assign(c("<Control><Shift>m"), A::ToggleMirror), Assignment::Saved);
        assert_eq!(s.assign(c("<Control>m"), A::ToggleMirror), Assignment::Saved);
        assert!(!s.has_customizations());
        assert!(s.unassign(A::ToggleMirror));
        assert!(!s.unassign(A::ToggleMirror));
        assert!(s.reset(A::ToggleMirror));
        assert!(!s.reset(A::ToggleMirror));
        assert_eq!(s.combo(A::ToggleMirror), Some(c("<Control>m")));
    }

    #[test]
    fn json_round_trip_keeps_unknown_ids() {
        let text = r#"{"version":1,"bindings":{
            "action.mirror":{"accel":"<Control><Shift>m"},
            "mirror.back":{"unassigned":true},
            "nav.activity":{"accel":"<Control>7"},
            "future.thing":{"keyCode":3,"modifiers":256},
            "pc.stop":{"accel":"<Control>exclam"},
            "nav.home":{"accel":"<Control>1"}
        }}"#;
        let s = ShortcutStore::from_json(text);
        assert_eq!(s.combo(A::ToggleMirror), Some(c("<Control><Shift>m")));
        assert_eq!(s.combo(A::MirrorBack), None);
        assert_eq!(s.combo(A::PcStop), None);
        assert!(!s.is_customized(A::PcStop));
        assert!(!s.is_customized(A::ShowHome));
        let out = s.to_json().expect("json");
        let back = ShortcutStore::from_json(&out);
        assert_eq!(back, s);
        assert!(out.contains("nav.activity") && out.contains("future.thing"));
        let mut s = s;
        assert!(s.reset_all());
        assert_eq!(s.to_json(), None);
        assert!(!s.reset_all());
    }

    #[test]
    fn junk_files_are_empty_stores() {
        for text in ["", "null", "[]", "{\"bindings\":3}", "{not json"] {
            assert_eq!(ShortcutStore::from_json(text), ShortcutStore::new());
        }
    }

    #[test]
    fn save_and_load_private_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("conduit-shortcuts-{}", std::process::id()));
        let path = ShortcutStore::default_path(&dir.join("conduit"));
        let mut s = ShortcutStore::new();
        assert_eq!(s.assign(c("<Control><Alt>p"), A::PcStop), Assignment::Saved);
        s.save(&path).expect("save");
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(ShortcutStore::load(&path), s);
        assert!(s.reset_all());
        s.save(&path).expect("save empty");
        assert!(!path.exists());
        s.save(&path).expect("save empty twice");
        assert_eq!(ShortcutStore::load(&path), ShortcutStore::new());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
