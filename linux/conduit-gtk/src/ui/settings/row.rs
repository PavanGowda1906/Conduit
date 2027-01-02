//! A row of a settings group that lets the keyboard through. `GtkListBox` leaves the whole list when the next
//! row has nothing to focus, so one line of text would hide every switch after it from Tab.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Row;

    #[glib::object_subclass]
    impl ObjectSubclass for Row {
        const NAME: &'static str = "ConduitSettingsRow";
        type Type = super::Row;
        type ParentType = gtk::ListBoxRow;
    }

    impl ObjectImpl for Row {}

    impl WidgetImpl for Row {
        fn focus(&self, to: gtk::DirectionType) -> bool {
            if self.parent_focus(to) {
                return true;
            }
            let back = matches!(to, gtk::DirectionType::TabBackward | gtk::DirectionType::Up);
            let step = |w: &gtk::Widget| if back { w.prev_sibling() } else { w.next_sibling() };
            let mut row = step(self.obj().upcast_ref());
            // Hidden ones say no without being asked.
            while let Some(r) = row.filter(|_| !matches!(to, gtk::DirectionType::Left | gtk::DirectionType::Right)) {
                if r.is_visible() && r.is_sensitive() {
                    return r.child_focus(to);
                }
                row = step(&r);
            }
            false
        }
    }

    impl ListBoxRowImpl for Row {}
}

glib::wrapper! {
    pub struct Row(ObjectSubclass<imp::Row>)
        @extends gtk::ListBoxRow, gtk::Widget,
        @implements gtk::Accessible, gtk::Actionable, gtk::Buildable, gtk::ConstraintTarget;
}

pub(super) fn new() -> gtk::ListBoxRow {
    glib::Object::new::<Row>().upcast()
}
