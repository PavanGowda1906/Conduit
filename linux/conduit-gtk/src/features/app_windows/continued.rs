//! "Continue here" (the Mac app's `ContinueHereController.swift`): the app that is open on the phone moves, still
//! running, into a window here. Closing the window sends it back. What is open there is only read at the click, and
//! never logged. The rules are [`conduit_scrcpy::continue_here`]'s.

use super::{AppWindows, Orientation};
use crate::ui::apps::catalog;
use conduit_adb::{Adb, Serial};
use conduit_scrcpy::continue_here::{self as rules, Arrival, Obstacle, RunningApp};
use conduit_mirror::twin::{self, No, Twin};
use conduit_scrcpy::needs::can_move_running_apps;
use conduit_scrcpy::phone::{self, RefusalCheck};
use conduit_scrcpy::tasks::parse_launcher_component;
use conduit_scrcpy::{shell, PhoneError, SessionKey};
use std::rc::Rc;
use std::time::Duration;

/// Deadline for asking what is open: several questions in one.
const ASK_TIMEOUT: Duration = Duration::from_secs(8);
/// The phone is asked where the app is after each of these.
const LOOKS: [u64; 3] = [200, 500, 1000];

/// An app that ran on the phone and has, or gets, a window here.
pub(super) struct Continued {
    app: RunningApp,
    /// Its window's display on the phone, once that is there.
    window: Option<(u32, Serial)>,
    has_arrived: bool,
    /// Lets it move there and back without starting over.
    _twin: Option<Twin>,
}

/// How the way here went.
enum Way {
    /// With what went wrong while it started again.
    Moved(Arrival, Option<String>, Option<Twin>),
    /// The app would start over in its window: nothing was moved.
    WouldStartOver(No),
}

impl From<RunningApp> for Continued {
    fn from(app: RunningApp) -> Self {
        Continued { app, window: None, has_arrived: false, _twin: None }
    }
}

/// `com.android.settings` → `Settings`, while the phone's list of apps has not come yet.
fn stand_in_name(package: &str) -> String {
    let last = package.rsplit('.').next().unwrap_or(package);
    let mut letters = last.chars();
    letters.next().map_or_else(|| package.to_owned(), |first| first.to_uppercase().chain(letters).collect())
}

impl AppWindows {
    /// False: this phone's whole screen is shown instead. Also true while its Android version is not known.
    pub fn moves_apps(&self) -> bool {
        let scrcpy = crate::scrcpy_ui::get(&self.ctx);
        can_move_running_apps(scrcpy.phone_sdk())
            && !scrcpy.stream_target().is_some_and(|s| self.starts_over.borrow().contains(s.as_str()))
    }

    fn show_whole_screen(self: &Rc<Self>, why: &str) {
        crate::ui::window::show_mirror_page(&self.ctx, "mirror");
        if !self.scrcpy().mirror_running() {
            crate::scrcpy_ui::toggle_mirror(&self.ctx);
        }
        self.ctx.toasts.tell(&format!("{}. {}", rules::WHOLE_SCREEN_TITLE, why));
    }

    /// From the click until the app is here, or can't be.
    pub fn is_bringing(&self) -> bool {
        // One whose window is gone can't arrive any more, and must not keep the button busy.
        let on_its_way = |(package, c): (&String, &Continued)| !c.has_arrived && (self.is_open(package) || self.is_launching(package));
        self.asking.get() || self.continued.borrow().iter().any(on_its_way)
    }

    /// Closing its window hands the app back to the phone.
    pub fn goes_back_to_phone(&self, package: &str) -> bool {
        self.continued.borrow().contains_key(package)
    }

    /// The click: finds out what is open on the phone, and opens its window.
    pub fn continue_here(self: &Rc<Self>) {
        let say = |text: &str| self.ctx.toasts.tell(text);
        if self.is_bringing() {
            return;
        }
        if crate::design::demo::enabled() {
            return say("Sample phone: nothing was moved");
        }
        let (Some(adb), Some(serial)) = (self.ctx.adb(), self.scrcpy().stream_target()) else { return say(rules::NO_WAY) };
        if !self.moves_apps() {
            return self.show_whole_screen(rules::WHOLE_SCREEN_DETAIL);
        }
        self.asking.set(true);
        self.changed.notify();
        let (weak, same_phone) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
        self.ctx.hub.spawn(
            async move { phone::run(&adb, &serial, &shell::app_in_front(), ASK_TIMEOUT, RefusalCheck::Off).await.ok() },
            move |said: Option<String>| {
                let Some(this) = weak.upgrade() else { return };
                this.asking.set(false);
                this.changed.notify();
                if !same_phone.is_current() {
                    return;
                }
                match said.as_deref().map_or(Err(Obstacle::Unreadable), rules::app_in_front) {
                    Err(why) => this.ctx.toasts.tell(&format!("{}. {}", why.title(), why.detail())),
                    Ok(app) => this.open_running(app),
                }
            },
        );
    }

    fn open_running(self: &Rc<Self>, app: RunningApp) {
        let package = app.package.clone();
        let name = catalog::shared(&self.ctx)
            .app(&package)
            .map(|a| catalog::display_name(&a).to_owned())
            .filter(|n| *n != package)
            .unwrap_or_else(|| stand_in_name(&package));
        if self.fetch_again(&app) {
            return;
        }
        if self.is_open(&package) || self.is_launching(&package) {
            return self.ctx.toasts.tell(&rules::is_here_already(&name));
        }
        self.open(&package, &name, Orientation::Portrait, Some(app));
    }

    /// It was opened on the phone again while its window is here: an app with one page only leaves the window empty then.
    fn fetch_again(self: &Rc<Self>, app: &RunningApp) -> bool {
        // Not into a window from the Apps page: the app would end with it.
        let window = self.continued.borrow().get(&app.package).and_then(|c| c.window.clone());
        let Some((display, serial)) = window.filter(|_| self.is_open(&app.package)) else { return false };
        if let Some(c) = self.continued.borrow_mut().get_mut(&app.package) {
            (c.app, c.has_arrived) = (app.clone(), false);
        }
        self.changed.notify();
        self.bring(&app.package, display, serial, true);
        true
    }

    /// Moves the running app into its window, which is there and shows apps full screen by now. `again`: that window has
    /// had it before and may still show another page of it.
    pub(super) fn bring(self: &Rc<Self>, package: &str, display: u32, serial: Serial, again: bool) {
        let Some(adb) = self.ctx.adb() else { return };
        let Some(app) = self.continued.borrow_mut().get_mut(package).map(|c| {
            c.window = Some((display, serial.clone()));
            c.app.clone()
        }) else {
            return;
        };
        let (weak, package) = (Rc::downgrade(self), package.to_owned());
        let phone = serial.clone();
        let way = async move {
            // The window that is there already has its panel.
            let twin = match again {
                true => None,
                false => match twin::start(&adb, &serial, display).await {
                    Ok(twin) => Some(twin),
                    Err(no) => return Way::WouldStartOver(no),
                },
            };
            let (arrival, problem) = move_there(&adb, &serial, &app, display).await;
            Way::Moved(arrival, problem, twin)
        };
        self.ctx.hub.spawn(way, move |way| {
            let Some(this) = weak.upgrade() else { return };
            // Closed meanwhile: then the app went back with it.
            let key = SessionKey::App(package.clone());
            if crate::scrcpy_ui::existing().and_then(|s| s.display_of(&key)) != Some(display) {
                return;
            }
            let (arrival, problem, twin) = match way {
                Way::Moved(arrival, problem, twin) => (arrival, problem, twin),
                Way::WouldStartOver(no) => {
                    this.close_window(&package);
                    if no == No::Failed {
                        return this.show_whole_screen(rules::WHOLE_SCREEN_ONCE);
                    }
                    this.starts_over.borrow_mut().insert(phone.as_str().to_owned());
                    return this.show_whole_screen(rules::WHOLE_SCREEN_DETAIL);
                }
            };
            let name = this.label(&package);
            if arrival == Arrival::Stayed && !again {
                this.close_window(&package);
            } else if let Some(c) = this.continued.borrow_mut().get_mut(&package) {
                c.has_arrived = true;
                if twin.is_some() {
                    c._twin = twin;
                }
            }
            this.ctx.toasts.tell(&match problem {
                Some(why) => format!("{name} could not start again: {why}"),
                None => format!("{}. {}", arrival.title(&name), arrival.detail()),
            });
            this.changed.notify();
        });
    }

    /// The window is gone. `Some`: the app was still on its way, with what to say.
    pub(super) fn left(&self, package: &str) -> Option<String> {
        let gone = self.continued.borrow_mut().remove(package)?;
        (!gone.has_arrived).then(|| Arrival::Stayed.title(&self.label(package)))
    }
}

/// Android does not say whether it moved anything, so the phone is asked where the app is. One that ended on the way
/// starts again in the window; the text says why that failed.
async fn move_there(adb: &Adb, serial: &Serial, app: &RunningApp, display: u32) -> (Arrival, Option<String>) {
    if let Ok(go) = shell::move_root_task(app.root_task_id, display) {
        let _ = phone::exec(adb, serial, &go).await;
    }
    let mut last = None;
    for pause in LOOKS {
        tokio::time::sleep(Duration::from_millis(pause)).await;
        if let Ok(apps) = phone::run(adb, serial, &shell::open_apps(), phone::DEFAULT_TIMEOUT, RefusalCheck::Off).await {
            last = rules::arrival(app.task_id, display, &apps).or(last);
        }
        if last == Some(Arrival::Here) {
            break;
        }
    }
    let arrival = last.unwrap_or(Arrival::Stayed);
    let problem = match arrival {
        Arrival::Ended => start_again(adb, serial, &app.package, display).await.err(),
        _ => None,
    };
    (arrival, problem.map(|e| crate::scrcpy_ui::tasks::error_text(&e)))
}

async fn start_again(adb: &Adb, serial: &Serial, package: &str, display: u32) -> Result<(), PhoneError> {
    let found = phone::exec(adb, serial, &shell::resolve_launcher(package)?).await?;
    if let Some(component) = parse_launcher_component(&found, package) {
        phone::exec(adb, serial, &shell::focus_launcher(&component, display)?).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_has_a_name_before_the_list_comes() {
        assert_eq!(stand_in_name("com.android.settings"), "Settings");
        assert_eq!(stand_in_name("single"), "Single");
    }
}
