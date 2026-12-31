package io.conduit.mouse;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * What a screen of the phone offers its apps: a touch panel, a keyboard. Android builds an app's page anew when the
 * screen it moves to offers something else. Read from {@code dumpsys window displays}. No Android classes, so that it can be
 * tested on a computer.
 */
final class Abilities {
    private static final String SCREEN = "Display: mDisplayId=";
    /** As {@code android.content.res.Configuration} prints it: "finger qwerty/v/v dpad/v", "-touch -keyb/v/h -nav/h". */
    private static final Pattern WORDS = Pattern.compile(" (finger|stylus|-touch) ([^ /]+)/");

    final boolean touch;
    /** "qwerty", "12key" or "-keyb". */
    final String keyboard;

    private Abilities(boolean touch, String keyboard) {
        this.touch = touch;
        this.keyboard = keyboard;
    }

    /** Null when the phone does not say, or not in words we know. */
    static Abilities of(int screen, String dump) {
        Abilities before = null;
        // Up to Android 13 the words stand before the screen's number, from 14 on behind it.
        boolean wordsFirst = false;
        boolean seen = false;
        boolean here = false;
        for (String raw : dump.split("\n")) {
            String line = raw.trim();
            if (line.startsWith(SCREEN)) {
                seen = true;
                boolean it = number(line) == screen;
                if (wordsFirst && it) {
                    return before;
                }
                here = it;
                before = null;
                continue;
            }
            if (!line.startsWith("overrideConfig=")) {
                continue;
            }
            Matcher m = WORDS.matcher(line);
            if (!m.find()) {
                continue;
            }
            wordsFirst |= !seen;
            Abilities found = new Abilities(m.group(1).equals("finger"), m.group(2));
            if (!wordsFirst && here) {
                return found;
            }
            before = found;
        }
        return null;
    }

    private static int number(String line) {
        int end = SCREEN.length();
        while (end < line.length() && Character.isDigit(line.charAt(end))) {
            end++;
        }
        try {
            return Integer.parseInt(line.substring(SCREEN.length(), end));
        } catch (NumberFormatException e) {
            return -1;
        }
    }

    boolean hasLetters() {
        return keyboard.equals("qwerty");
    }

    boolean same(Abilities other) {
        return touch == other.touch && keyboard.equals(other.keyboard);
    }
}
