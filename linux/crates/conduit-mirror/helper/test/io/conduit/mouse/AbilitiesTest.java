package io.conduit.mouse;

/** Runs on the computer, by build.sh, with the lines real and simulated phones print. */
public final class AbilitiesTest {
    static void check(boolean ok, String what) {
        if (!ok) {
            throw new AssertionError(what);
        }
    }

    static String words(String w) {
        return "  overrideConfig={1.0 310mcc260mnc [en_US] ldltr sw411dp w411dp h891dp 420dpi nrml long port " + w
                + " winConfig={ mBounds=Rect(0, 0 - 1080, 2340) } s.1}\n";
    }

    static String screen(int id) {
        return "  Display: mDisplayId=" + id + " (organized)\n    init=1080x2340 420dpi cur=1080x2340\n";
    }

    public static void main(String[] args) {
        // Android 14 and later: the number, then the words. Lines of its windows below don't count.
        String now = "WINDOW MANAGER DISPLAY CONTENTS (dumpsys window displays)\n" + screen(0) + words("finger -keyb/v/h -nav/h")
                + "    overrideConfig={0.0 -touch qwerty/v/v dpad/v}\n" + screen(12) + words("-touch qwerty/v/v -nav/h");
        Abilities phone = Abilities.of(0, now);
        Abilities window = Abilities.of(12, now);
        check(phone.touch && !phone.hasLetters() && phone.keyboard.equals("-keyb"), "the phone's own screen");
        check(!window.touch && window.hasLetters() && !phone.same(window), "the window's");
        check(Abilities.of(1, now) == null, "12 is not 1");
        // Android 12 and 13: the words, then the number, the newest screen first.
        String older = "WINDOW MANAGER DISPLAY CONTENTS\n" + words("-touch -keyb/v/h -nav/h") + screen(2)
                + words("finger -keyb/v/h -nav/h") + screen(0);
        check(Abilities.of(0, older).touch && !Abilities.of(2, older).touch, "the order of 12 and 13");
        check(Abilities.of(0, now).same(Abilities.of(0, older)), "the same");
        // Android 10 and 11 say nothing about it.
        check(Abilities.of(0, "  Display: mDisplayId=1\n  Display: mDisplayId=0\n") == null && Abilities.of(0, "") == null, "silence");
        System.out.println("AbilitiesTest passed");
    }
}
