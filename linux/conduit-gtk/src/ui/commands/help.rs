//! Help, from the search: the few questions people have, each with the place that answers it.

use super::search::SettingsPart;
use crate::design::widgets::pixel;
use crate::design::widgets::set_accessible_label;
use crate::design::{icon, mac};
use crate::ui::{home, phones, settings, Ctx, Section};
use adw::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Go {
    Phones,
    Home,
    Settings(SettingsPart),
}

const TOPICS: [(&str, &str, &str, Go); 5] = [
    (
        "wifi",
        "The phone doesn't connect",
        "Open Conduit on the phone and bring it onto the same Wi-Fi, or plug in the cable. It connects by itself.",
        Go::Phones,
    ),
    ("smartphone", "Alerts, files or the clipboard are missing", "Home shows what the phone still has to allow.", Go::Home),
    ("cast", "The phone's screen or PC Mode doesn't open", home::ADB_HINT, Go::Settings(SettingsPart::WirelessMirroring)),
    ("keyboard", "Keyboard shortcuts", "See them all, and change them.", Go::Settings(SettingsPart::Shortcuts)),
    ("info", "Version and what's new", "Conduit speaks English only for now.", Go::Settings(SettingsPart::About)),
];

pub fn present(ctx: &Ctx) {
    let dialog = adw::Dialog::builder().title("Help").content_width(520).build();
    dialog.add_css_class(if mac::enabled() { "mac-dialog" } else { "cg-phones-dialog" });
    let list = pixel::group();
    for (symbol, title, answer, go) in TOPICS {
        let line = pixel::row(symbol, title, answer);
        line.remove_css_class("px-row");
        line.append(&icon("arrow_forward", 18, false));
        let row = gtk::Button::builder().child(&line).css_classes(["px-row"]).build();
        set_accessible_label(&row, title, false);
        row.update_property(&[gtk::accessible::Property::Description(answer)]);
        let (ctx, weak) = (ctx.clone(), dialog.downgrade());
        row.connect_clicked(move |_| {
            if let Some(d) = weak.upgrade() {
                d.close();
            }
            match go {
                Go::Phones => phones::present(&ctx),
                Go::Home => ctx.navigate(Section::Home),
                Go::Settings(part) => settings::show_category(&ctx, part.id()),
            }
        });
        list.append(&row);
    }
    pixel::mark_ends(&list);
    for side in [gtk::Box::set_margin_start, gtk::Box::set_margin_end, gtk::Box::set_margin_bottom] {
        side(&list, 24);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&list)
        .build();
    let bar = adw::ToolbarView::new();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.set_content(Some(&scroll));
    dialog.set_child(Some(&bar));
    dialog.present(ctx.front_window().as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::icon::fallback_name;

    #[test]
    fn every_question_has_an_answer_and_a_picture() {
        for (symbol, title, answer, _) in TOPICS {
            assert_ne!(fallback_name(symbol), "image-missing-symbolic", "{title}");
            assert!(answer.ends_with('.') && !title.ends_with('.'), "{title}: {answer}");
        }
    }
}
