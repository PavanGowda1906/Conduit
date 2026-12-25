//! The desktop's picture ([`super::phone_desktop`]) as a widget, painted off the main thread and kept
//! for the process: behind the start and stop screens, and the samples to choose from.

use super::model::Wallpaper;
use super::phone_desktop;
use crate::design::backdrop::Pixels;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{cairo, gdk, gio, glib, graphene, gsk};
use std::cell::{Cell, RefCell};

/// What is painted: the picture (`None`: the app on the phone can draw only its first) and the size in pixels.
type Wanted = (Option<Wallpaper>, i32, i32);

pub(super) fn paint(w: Option<Wallpaper>, width: i32, height: i32) -> Option<Pixels> {
    let mut s = cairo::ImageSurface::create(cairo::Format::Rgb24, width, height).ok()?;
    let cr = cairo::Context::new(&s).ok()?;
    match w.and_then(Wallpaper::colors) {
        Some(colors) => phone_desktop::draw(&cr, f64::from(width), f64::from(height), colors),
        None => phone_desktop::draw_first(&cr, f64::from(width), f64::from(height)),
    }
    .ok()?;
    drop(cr);
    let stride = usize::try_from(s.stride()).ok().filter(|s| *s > 0)?;
    let data = s.data().ok()?;
    let mut p = Pixels::new(usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    let line = p.w * 4;
    for (row, from) in p.rgba.chunks_exact_mut(line).zip(data.chunks_exact(stride)) {
        for (to, from) in row.as_chunks_mut::<4>().0.iter_mut().zip(from[..line].as_chunks::<4>().0) {
            let c = u32::from_ne_bytes(*from);
            *to = [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255];
        }
    }
    Some(p)
}

/// The last pictures; the window has one size, or two while it changes.
const KEEP: usize = 3;

thread_local! {
    static PAINTED: RefCell<Vec<(Wanted, gdk::Texture)>> = const { RefCell::new(Vec::new()) };
}

fn painted(w: Wanted) -> Option<gdk::Texture> {
    PAINTED.with(|c| c.borrow().iter().find(|(k, _)| *k == w).map(|(_, t)| t.clone()))
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct WallpaperView {
        pub colors: Cell<Option<Wallpaper>>,
        pub wanted: Cell<Wanted>,
        pub texture: RefCell<Option<gdk::Texture>>,
        pub shade: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WallpaperView {
        const NAME: &'static str = "ConduitPcWallpaper";
        type Type = super::WallpaperView;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for WallpaperView {}

    impl WidgetImpl for WallpaperView {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            self.obj().ask();
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let o = self.obj();
            let (w, h) = (o.width() as f32, o.height() as f32);
            let all = graphene::Rect::new(0.0, 0.0, w, h);
            if let Some(t) = &*self.texture.borrow() {
                s.append_scaled_texture(t, gsk::ScalingFilter::Linear, &all);
            } else {
                s.append_color(&gdk::RGBA::new(0.03, 0.04, 0.06, 1.0), &all);
            }
            if self.shade.get() > 0.0 {
                s.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, self.shade.get()), &all);
            }
        }
    }
}

glib::wrapper! {
    /// A wallpaper that fills its place.
    pub struct WallpaperView(ObjectSubclass<imp::WallpaperView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl WallpaperView {
    /// `shade` darkens it (`0.0..=1.0`) so white text reads on any wallpaper.
    pub fn new(shade: f32) -> WallpaperView {
        let v: WallpaperView = glib::Object::new();
        v.imp().shade.set(shade);
        v.set_accessible_role(gtk::AccessibleRole::Presentation);
        v
    }

    pub fn show(&self, colors: Option<Wallpaper>) {
        self.imp().colors.set(colors);
        self.ask();
    }

    /// Paints the picture for the size it has now, unless that is there.
    fn ask(&self) {
        let imp = self.imp();
        let scale = self.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale());
        let px = |v: i32| (f64::from(v) * scale).round() as i32;
        let want = (imp.colors.get(), px(self.width()), px(self.height()));
        if want.1 <= 0 || want.2 <= 0 || imp.wanted.replace(want) == want {
            return;
        }
        if let Some(t) = painted(want) {
            *imp.texture.borrow_mut() = Some(t);
            self.queue_draw();
            return;
        }
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let p = gio::spawn_blocking(move || paint(want.0, want.1, want.2)).await.ok().flatten();
            let Some(p) = p else { return };
            let t = painted(want).unwrap_or_else(|| {
                let t = p.texture();
                PAINTED.with(|c| {
                    let mut c = c.borrow_mut();
                    c.insert(0, (want, t.clone()));
                    c.truncate(KEEP);
                });
                t
            });
            if let Some(v) = weak.upgrade().filter(|v| v.imp().wanted.get() == want) {
                *v.imp().texture.borrow_mut() = Some(t);
                v.queue_draw();
            }
        });
    }
}

/// A small sample of a wallpaper.
pub fn swatch(w: Wallpaper) -> gtk::Widget {
    let v = WallpaperView::new(0.0);
    v.show(Some(w));
    v.set_size_request(34, 22);
    v.set_overflow(gtk::Overflow::Hidden);
    v.add_css_class("pc-shot");
    v.set_can_target(false);
    v.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpapers_differ_and_stay_dark_enough_for_white_text() {
        let mut seen: Vec<Pixels> = Vec::new();
        for w in Wallpaper::ALL {
            let p = paint(Some(w), 64, 40).expect("painted");
            assert!(!seen.contains(&p), "{}", w.key());
            let mean = p.rgba.as_chunks::<4>().0.iter().map(|c| u32::from(c[0].max(c[1]).max(c[2]))).sum::<u32>() / (64 * 40);
            assert!((8..150).contains(&mean), "{} {mean}", w.key());
            seen.push(p);
        }
    }
}
