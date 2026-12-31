//! What the phone's own screen shows while the full view runs (port of the scripts of
//! Helpers/PhoneFront.swift, word for word; `scripts/tests/test_phone_front.py` compares them).
//!
//! No `awk`: Android 9's crashes on scripts like these.

use super::ShellCommand;

/// `front`: what [`crate::front::PhoneFront`] calls the state. An app's window is named after it. The lock
/// screen's is not, and it may be missing for a moment. The phone has several home screens when the
/// user added one; all count. A window that is only just being replaced leaves no focus: then nothing has
/// changed. Android 9 lists the focused window elsewhere. Only the phone's own display counts: PC Mode and
/// app windows have others. From Android 12 on, scrcpy gets a black picture of a page that hides itself.
macro_rules! functions {
    () => {
        concat!(
            "H=' '; for c in $(cmd package query-activities --brief ",
            "-c android.intent.category.HOME -a android.intent.action.MAIN </dev/null 2>/dev/null); do ",
            "case $c in (*/.*) H=\"$H${c%%/*}/${c%%/*}${c#*/} \";; (*/*) H=\"$H$c \";; esac; done; ",
            "V=$(getprop ro.build.version.sdk); W=displays; [ \"$V\" -ge 29 ] || W=windows; ",
            "front() { case \"$(dumpsys power </dev/null 2>/dev/null | grep mWakefulness=)\" in (*=Awake*) ;; (*) echo ASLEEP; return;; esac; ",
            "F=$(dumpsys window $W </dev/null 2>/dev/null | grep -E '^ *Display: mDisplayId=|mCurrentFocus=' | ",
            "{ d=1; while read -r a b c r; do case \"$a $b\" in ('Display: mDisplayId=0') d=1;; ('Display: '*) d=;; ",
            "(mCurrentFocus=*) [ \"$d\" ] && [ \"$c\" ] && echo \"${a##*\\{} ${c%\\}}\";; esac; done; }); ",
            "I=${F%% *}; F=${F#* }; ",
            "case \"$H\" in (*\" ${F:-none} \"*) echo HOME; return;; esac; ",
            "case \"$F\" in (*/*) [ \"$V\" -ge 31 ] && case \"$(dumpsys window \"$I\" </dev/null 2>/dev/null | grep '^ *fl=') \" in ",
            "(*[\\ =]SECURE[\\ }]*) echo HIDDEN; return;; esac;; (*) dumpsys trust </dev/null 2>/dev/null | grep '(current)' | grep 'deviceLocked=1' >/dev/null ",
            "&& { echo LOCKED; return; };; esac; ",
            "[ \"$F\" ] && echo AWAY || echo \"${P:-AWAY}\"; }; "
        )
    };
}

/// Prints `HOME`, `AWAY`, `HIDDEN`, `LOCKED`, `ASLEEP` or `SLEPT` now and whenever it changes, until its input closes. Android's
/// event log says when to look again; a phone that keeps none is asked every three seconds. Which app is in
/// front never leaves the phone.
///
/// `SLEPT`: asleep right after home, and the launcher did it, by itself, as accessibility service or as
/// device admin. One change writes several events, which are read together.
pub fn watch_front() -> ShellCommand {
    ShellCommand::raw(concat!(
        functions!(),
        "exec 3<&0; ",
        "{ logcat -b events -T 1 -v raw -s input_focus wm_on_resume_called am_on_resume_called screen_toggled ",
        "power_screen_state & G=$!; while sleep 3 >/dev/null 2>&1; do echo; done & T=$!; ",
        "(read x <&3; kill -9 $G $T) >/dev/null 2>&1 & wait $G $T; } 2>/dev/null | ",
        "{ P=; N=$(front); while :; do ",
        "if [ \"$N$P\" = ASLEEPHOME ]; then case \"$(dumpsys power </dev/null 2>/dev/null | grep mLastSleepReason=)\" in ",
        "(*=application*|*=accessibility*|*=device_admin*) N=SLEPT;; esac; fi; ",
        "[ \"$N\" = \"$P\" ] || [ \"$N$P\" = ASLEEPSLEPT ] || { P=$N; echo $N; }; ",
        "read l || break; n=0; while [ $((n+=1)) -lt 20 ] && read -t 0.05 l; do :; done; N=$(front); done; }; exit 0"
    ))
}

/// Prints `HOME` if a double-click in the mirror just now was one on the home screen: it is in front, still a
/// moment later, so the click opened nothing. With vivo's setting on, its launcher is putting the phone to
/// sleep: the panel is left alone.
pub fn home_in_front() -> ShellCommand {
    ShellCommand::raw(concat!(
        functions!(),
        "[ \"$(settings get system vivo_dblclick_to_off_screen)\" != 1 ] && [ \"$(front)\" = HOME ] && sleep 0.3 ",
        "&& [ \"$(front)\" = HOME ] && echo HOME; exit 0"
    ))
}

/// After the home screen app put the phone to sleep: wakes it and opens it again, and prints `OPEN`. One that
/// asks for its PIN now is left as it is.
pub fn undo_home_lock() -> ShellCommand {
    ShellCommand::raw(concat!(
        "locked() { dumpsys trust | grep '(current)' | grep 'deviceLocked=1' >/dev/null; }; ",
        "sleep 0.4; locked && exit 0; input keyevent 224; wm dismiss-keyguard; sleep 0.4; locked || echo OPEN; exit 0"
    ))
}

/// Every open app with its display, how it is shown and what kind it is, topmost first ([`crate::continue_here`]). The
/// lines of each root's configuration would be hundreds of KiB: only two of its words are kept.
macro_rules! open_apps {
    () => {
        "cmd activity stack list | grep -oE '^(RootTask|Stack) id=.*|^ +taskId=[0-9]+: [^ ]+|m(WindowingMode|ActivityType)=[a-z-]+'"
    };
}

pub fn open_apps() -> ShellCommand {
    ShellCommand::raw(open_apps!())
}

/// What the phone shows (`functions!`), whether its lock is closed, and [`open_apps`].
pub fn app_in_front() -> ShellCommand {
    ShellCommand::raw(concat!(
        functions!(),
        "front; echo @@CONDUIT-LOCK@@; dumpsys trust </dev/null 2>/dev/null | grep '(current)' | ",
        "grep -oE 'deviceLocked=[01]'; echo @@CONDUIT-APPS@@; ",
        open_apps!()
    ))
}

/// Swipes the lock screen away, or shows where the PIN goes.
pub fn dismiss_lock_screen() -> ShellCommand {
    ShellCommand::words(["wm", "dismiss-keyguard"])
}

/// Whether the phone was opened since it started.
pub fn user_state() -> ShellCommand {
    ShellCommand::words(["am", "get-started-user-state", "0"])
}
