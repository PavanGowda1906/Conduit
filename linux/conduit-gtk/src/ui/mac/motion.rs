//! "Reduce motion": while it is on, GTK's own switch for animations is off for this app. Every
//! animation here already follows that switch.

use crate::state::Changes;
use crate::ui::Ctx;
use serde_json::{Map, Value};
use std::cell::Cell;
use std::rc::Rc;

const KEY: &str = "reduce_motion";

pub fn reduced(extra: &Map<String, Value>) -> bool {
    extra.get(KEY).and_then(Value::as_bool).unwrap_or(false)
}

pub fn set_reduced(ctx: &Ctx, on: bool) {
    ctx.update_settings(|s| {
        s.extra.insert(KEY.to_owned(), on.into());
    });
}

/// Follows the setting from the start of the app on.
pub fn install(ctx: &Ctx) {
    let applied = Rc::new(Cell::new(false));
    let c = ctx.clone();
    let apply = move || {
        let on = reduced(&c.settings.borrow().extra);
        let Some(s) = gtk::Settings::default().filter(|_| applied.replace(on) != on) else { return };
        if on {
            s.set_gtk_enable_animations(false);
        } else {
            // Back to what the desktop says.
            s.reset_property("gtk-enable-animations");
        }
    };
    apply();
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SETTINGS) {
            apply();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_until_chosen() {
        let mut extra = Map::new();
        assert!(!reduced(&extra));
        extra.insert(KEY.into(), "yes".into());
        assert!(!reduced(&extra));
        extra.insert(KEY.into(), true.into());
        assert!(reduced(&extra));
    }
}
