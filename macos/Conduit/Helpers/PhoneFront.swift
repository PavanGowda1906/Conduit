import Foundation

// Many home screens lock the phone when they are double-tapped: ArrowOS' and MIUI's do, and most have a
// switch for it that only they can read. They act as soon as the second tap lands, so Conduit has to know
// before it that the home screen is in front. While the Mirror runs a script on the phone says so, the same
// one on every brand. vivo's own setting is `DoubleTapTakeover`'s.

/// What the phone's own screen shows.
public enum PhoneFront: Equatable, Sendable {
    /// The home screen, with nothing over it.
    case home
    /// An app or the shade.
    case other
    /// An app that keeps its page off every other screen, as banks do. Android up to 11 shows it to the Mirror anyway.
    case hidden
    /// The lock screen, and it wants the PIN, password or pattern.
    case asksForPin
    case asleep
    /// Its home screen app put it to sleep, which Android tells from version 10 on.
    case lockedByHome

    /// A line from `PhoneShellCommand.watchFront`; nil for every other line.
    public static func parse(line: String) -> PhoneFront? {
        switch line {
        case "HOME": return .home
        case "AWAY": return .other
        case "HIDDEN": return .hidden
        case "LOCKED": return .asksForPin
        case "ASLEEP": return .asleep
        case "SLEPT": return .lockedByHome
        default: return nil
        }
    }

    /// What the scrcpy client looks for in the file named by `variable` (`scripts/scrcpy-home-click.patch`).
    public var mark: UInt8 {
        switch self {
        case .home: return UInt8(ascii: "H")
        case .other, .hidden, .asksForPin: return UInt8(ascii: "-")
        case .asleep, .lockedByHome: return UInt8(ascii: "S")
        }
    }

    /// Also found in the client binary, to tell a client that keeps clicks from the home screen.
    public static let variable = "CONDUIT_PHONE_FRONT"

    /// The answer of `PhoneShellCommand.undoHomeLock`: awake and open again.
    public static func isOpenAgain(answer: String) -> Bool {
        answer.trimmingCharacters(in: .whitespacesAndNewlines) == "OPEN"
    }

    public static let asleepTitle = "Your phone is asleep"
    public static let asleepDetail = "Click its picture to wake it."
    public static let pinTitle = "The phone wants its PIN or password"
    public static let pinDetail =
        "Type it on this Mac and press Return. The picture may stay black meanwhile: newer phones hide that page."
    public static let hiddenTitle = "This app hides its page"
    public static let hiddenDetail =
        "Its picture stays black here, as the app wants it. Clicks and typing still arrive. To read the page, look at the phone."
    public static let lockedTitle = "The phone's home screen locked it"
    public static let lockedDetail =
        "Click the picture to wake it. To darken only the screen, switch off double-tap to lock in the home screen's settings."
}

extension PhoneShellCommand {
    /// Prints `HOME`, `AWAY`, `HIDDEN`, `LOCKED`, `ASLEEP` or `SLEPT` (see `PhoneFront`) now and whenever it changes, until
    /// its input closes. Android's event log says when to look again; a phone that keeps none is asked every
    /// three seconds. Which app is in front never leaves the phone.
    ///
    /// No `awk`: Android 9's crashes on scripts like these.
    public static let watchFront: [String] = [frontFunctions + "exec 3<&0; "
        + "{ logcat -b events -T 1 -v raw -s input_focus wm_on_resume_called am_on_resume_called screen_toggled "
        + "power_screen_state & G=$!; while sleep 3 >/dev/null 2>&1; do echo; done & T=$!; "
        + "(read x <&3; kill -9 $G $T) >/dev/null 2>&1 & wait $G $T; } 2>/dev/null | "
        + "{ P=; N=$(front); while :; do "
        // Asleep right after home: did the launcher do it, by itself, as accessibility service or device admin?
        + "if [ \"$N$P\" = ASLEEPHOME ]; then case \"$(dumpsys power </dev/null 2>/dev/null | grep mLastSleepReason=)\" in "
        + "(*=application*|*=accessibility*|*=device_admin*) N=SLEPT;; esac; fi; "
        + "[ \"$N\" = \"$P\" ] || [ \"$N$P\" = ASLEEPSLEPT ] || { P=$N; echo $N; }; "
        // One change writes several events: they are read together.
        + "read l || break; n=0; while [ $((n+=1)) -lt 20 ] && read -t 0.05 l; do :; done; N=$(front); done; }; exit 0"]

    /// Prints `HOME` if a double-click in the mirror just now was one on the home screen: it is in front, still
    /// a moment later, so the click opened nothing. With vivo's setting on, its launcher is putting the phone
    /// to sleep: the panel is left alone.
    public static let homeInFront: [String] = [frontFunctions
        + "[ \"$(settings get system \(doubleTapSetting))\" != 1 ] && [ \"$(front)\" = HOME ] && sleep 0.3 "
        + "&& [ \"$(front)\" = HOME ] && echo HOME; exit 0"]

    /// After the home screen app put the phone to sleep: wakes it and opens it again, and prints `OPEN`.
    /// One that asks for its PIN now is left as it is.
    public static let undoHomeLock: [String] = ["locked() { dumpsys trust | grep '(current)' | grep 'deviceLocked=1' >/dev/null; }; "
        + "sleep 0.4; locked && exit 0; input keyevent 224; wm dismiss-keyguard; sleep 0.4; locked || echo OPEN; exit 0"]

    /// Swipes the lock screen away, or shows where the PIN goes.
    public static let dismissLockScreen: [String] = ["wm", "dismiss-keyguard"]

    /// `front`: what `PhoneFront` calls the state. The phone has several home screens when the user added one;
    /// all count. A window that is only just being replaced leaves no focus: then nothing has changed.
    private static let frontFunctions = "H=' '; for c in $(cmd package query-activities --brief "
        + "-c android.intent.category.HOME -a android.intent.action.MAIN </dev/null 2>/dev/null); do "
        + "case $c in (*/.*) H=\"$H${c%%/*}/${c%%/*}${c#*/} \";; (*/*) H=\"$H$c \";; esac; done; "
        // Android 9 lists the focused window elsewhere.
        + "V=$(getprop ro.build.version.sdk); W=displays; [ \"$V\" -ge 29 ] || W=windows; "
        + "front() { case \"$(dumpsys power </dev/null 2>/dev/null | grep mWakefulness=)\" in (*=Awake*) ;; (*) echo ASLEEP; return;; esac; "
        // Only the phone's own display counts: PC Mode and app windows have others.
        + "F=$(dumpsys window $W </dev/null 2>/dev/null | grep -E '^ *Display: mDisplayId=|mCurrentFocus=' | "
        + "{ d=1; while read -r a b c r; do case \"$a $b\" in ('Display: mDisplayId=0') d=1;; ('Display: '*) d=;; "
        + "(mCurrentFocus=*) [ \"$d\" ] && [ \"$c\" ] && echo \"${a##*\\{} ${c%\\}}\";; esac; done; }); "
        // The window's number, and its name.
        + "I=${F%% *}; F=${F#* }; "
        + "case \"$H\" in (*\" ${F:-none} \"*) echo HOME; return;; esac; "
        // An app's window is named after it. The lock screen's is not, and it may be missing for a moment.
        // From Android 12 on, scrcpy gets a black picture of a page that hides itself.
        + "case \"$F\" in (*/*) [ \"$V\" -ge 31 ] && case \"$(dumpsys window \"$I\" </dev/null 2>/dev/null | grep '^ *fl=') \" in "
        + "(*[\\ =]SECURE[\\ }]*) echo HIDDEN; return;; esac;; (*) dumpsys trust </dev/null 2>/dev/null | grep '(current)' | grep 'deviceLocked=1' >/dev/null "
        + "&& { echo LOCKED; return; };; esac; "
        + "[ \"$F\" ] && echo AWAY || echo \"${P:-AWAY}\"; }; "
}

/// Runs `PhoneShellCommand.watchFront` for as long as a phone is followed.
@MainActor
public final class PhoneFrontWatch {
    private let open: DoubleTapTakeover.Open
    private let pause: @MainActor (Duration) async -> Void
    private var wanted: String?
    private var watcher: DoubleTapWatcher?
    private var failures = 0
    /// Changes with every `follow` and every start: what an older watcher says no longer counts.
    private var generation = 0

    /// nil: not known. Then the phone gets every click.
    public private(set) var front: PhoneFront?
    public var onChange: ((PhoneFront?) -> Void)?

    public init(open: @escaping DoubleTapTakeover.Open,
                pause: @escaping @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) }) {
        self.open = open
        self.pause = pause
    }

    /// The adb serial of the phone to follow; nil ends it.
    public func follow(_ serial: String?) {
        guard serial != wanted else { return }
        wanted = serial
        failures = 0
        start()
    }

    private func start() {
        generation += 1
        let mine = generation
        watcher?.close()
        watcher = nil
        set(nil)
        guard let serial = wanted else { return }
        Task { [weak self, open] in
            let opened = await open(serial, PhoneShellCommand.watchFront, { [weak self] line in
                guard let self, self.generation == mine, let front = PhoneFront.parse(line: line) else { return }
                self.failures = 0
                self.set(front)
            }, { [weak self] in
                guard let self, self.generation == mine else { return }
                self.restart(after: mine)
            })
            guard let self, self.generation == mine else {
                opened?.close()
                return
            }
            if let opened { self.watcher = opened } else { self.restart(after: mine) }
        }
    }

    private func restart(after ended: Int) {
        watcher = nil
        set(nil)
        let delay = DoubleTapTakeover.restartDelays[min(failures, DoubleTapTakeover.restartDelays.count - 1)]
        failures += 1
        Task { [weak self, pause] in
            await pause(delay)
            guard let self, self.generation == ended else { return }
            self.start()
        }
    }

    private func set(_ new: PhoneFront?) {
        guard new != front else { return }
        front = new
        onChange?(new)
    }
}
