package io.conduit.mouse;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Runs on the computer, by build.sh. Checks every event against the rules of Android 16's own verifier. */
public final class StrokesTest {
    static final List<String> seen = new ArrayList<>();
    static int state;
    static int pending;
    static boolean down;

    static boolean event(int action, int actionButton, int buttons, float x, float y, int meta, float h, float v) {
        seen.add(action + "/" + actionButton + "/" + buttons + "/" + meta);
        // libs/input/rust/input_verifier.rs: one button at a time, and DOWN names the ones that follow.
        if (action == Strokes.ACTION_BUTTON_PRESS) {
            check(Integer.bitCount(actionButton) == 1 && (state & actionButton) == 0, "press");
            state |= actionButton;
            pending &= ~actionButton;
        } else if (action == Strokes.ACTION_BUTTON_RELEASE) {
            check(Integer.bitCount(actionButton) == 1 && (state & actionButton) != 0, "release");
            state &= ~actionButton;
        } else {
            check(pending == 0 && actionButton == 0, "a press must follow DOWN");
        }
        if (action == Strokes.ACTION_DOWN) {
            check(!down, "two DOWNs");
            down = true;
            pending = buttons & ~state;
        } else if (action == Strokes.ACTION_CANCEL) {
            state = 0;
            down = false;
        } else if (action == Strokes.ACTION_UP) {
            down = false;
        } else if (action == Strokes.ACTION_MOVE) {
            check(down, "a move without DOWN");
        } else if (action == Strokes.ACTION_HOVER_MOVE) {
            check(!down, "a hover while pressed");
        }
        check(buttons == (state | pending), "state " + seen);
        return true;
    }

    static void check(boolean ok, String what) {
        if (!ok) {
            throw new AssertionError(what);
        }
    }

    static void expect(String... all) {
        check(seen.equals(Arrays.asList(all)), seen.toString());
        seen.clear();
    }

    public static void main(String[] args) {
        Strokes s = new Strokes(StrokesTest::event);
        s.record(Strokes.MOVE, 0, 0.1f, 0.1f, 0, 0, 0);
        s.record(Strokes.PRESS, 1, 0.1f, 0.1f, 1, 0, 0);
        s.record(Strokes.MOVE, 0, 0.2f, 0.1f, 1, 0, 0);
        s.record(Strokes.RELEASE, 1, 0.2f, 0.1f, 1, 0, 0);
        expect("7/0/0/0", "0/0/1/1", "11/1/1/1", "2/0/1/1", "12/1/0/1", "1/0/0/1", "7/0/0/1");
        // Two buttons that overlap: one gesture.
        s.record(Strokes.PRESS, 1, 0, 0, 0, 0, 0);
        s.record(Strokes.PRESS, 2, 0, 0, 0, 0, 0);
        s.record(Strokes.PRESS, 2, 0, 0, 0, 0, 0);
        s.record(Strokes.RELEASE, 1, 0, 0, 0, 0, 0);
        s.record(Strokes.LEAVE, 0, 0, 0, 0, 0, 0);
        s.record(Strokes.RELEASE, 2, 0, 0, 0, 0, 0);
        s.record(Strokes.RELEASE, 2, 0, 0, 0, 0, 0);
        expect("0/0/1/0", "11/1/1/0", "11/2/3/0", "12/1/2/0", "12/2/0/0", "1/0/0/0", "7/0/0/0");
        s.record(Strokes.SCROLL, 0, 0, 0, 4096, 0, 1);
        s.record(Strokes.LEAVE, 0, 0, 0, 0, 0, 0);
        s.record(Strokes.LEAVE, 0, 0, 0, 0, 0, 0);
        expect("8/0/0/4096", "10/0/0/0");
        // The cable is pulled during a drag.
        s.record(Strokes.PRESS, 1, 0, 0, 0, 0, 0);
        s.record(Strokes.CANCEL, 0, 0, 0, 0, 0, 0);
        s.record(Strokes.CANCEL, 0, 0, 0, 0, 0, 0);
        expect("0/0/1/0", "11/1/1/0", "3/0/0/0");

        check(Strokes.valid(1, 16, 0, 0, 1, 0x3001, 0, 0), "a press");
        check(Strokes.valid(4, 0, 0, 0.5f, 0.5f, 0, 0.25f, -3), "a scroll");
        float nan = Float.NaN;
        check(!Strokes.valid(0, 0, 0, 0, 0, 0, 0, 0) && !Strokes.valid(7, 0, 0, 0, 0, 0, 0, 0), "type");
        check(!Strokes.valid(1, 0, 0, 0, 0, 0, 0, 0) && !Strokes.valid(1, 3, 0, 0, 0, 0, 0, 0), "button");
        check(!Strokes.valid(1, 32, 0, 0, 0, 0, 0, 0) && !Strokes.valid(3, 1, 0, 0, 0, 0, 0, 0), "button");
        check(!Strokes.valid(3, 0, 1, 0, 0, 0, 0, 0) && !Strokes.valid(3, 0, 0, 0, 0, 8, 0, 0), "bits");
        check(!Strokes.valid(3, 0, 0, nan, 0, 0, 0, 0) && !Strokes.valid(3, 0, 0, 0, 1.1f, 0, 0, 0), "place");
        check(!Strokes.valid(4, 0, 0, 0, 0, 0, nan, 0) && !Strokes.valid(3, 0, 0, 0, 0, 0, 0, 1), "notches");
        System.out.println("StrokesTest passed");
    }
}
