package io.conduit.mouse;

/**
 * Turns what the computer's mouse did into the events Android sends for a real one. The order is that of
 * Android's own CursorInputMapper: the first button gives DOWN then BUTTON_PRESS, the last one
 * BUTTON_RELEASE then UP, and with no button held the pointer hovers. No Android classes, so that it can
 * be tested on a computer.
 */
final class Strokes {
    // Records from the computer.
    static final int PRESS = 1;
    static final int RELEASE = 2;
    static final int MOVE = 3;
    static final int SCROLL = 4;
    static final int LEAVE = 5;
    static final int CANCEL = 6;

    // android.view.MotionEvent
    static final int ACTION_DOWN = 0;
    static final int ACTION_UP = 1;
    static final int ACTION_MOVE = 2;
    static final int ACTION_CANCEL = 3;
    static final int ACTION_HOVER_MOVE = 7;
    static final int ACTION_SCROLL = 8;
    static final int ACTION_HOVER_EXIT = 10;
    static final int ACTION_BUTTON_PRESS = 11;
    static final int ACTION_BUTTON_RELEASE = 12;

    /** Primary, secondary, tertiary, back, forward. */
    private static final int BUTTONS = 0x1f;
    /** android.view.KeyEvent: Shift, Alt, Ctrl, Meta with their sides, and Caps Lock. */
    private static final int META = 0x1 | 0x2 | 0x10 | 0x20 | 0x40 | 0x80 | 0x1000 | 0x2000 | 0x4000 | 0x10000
            | 0x20000 | 0x40000 | 0x100000;
    private static final float MOST_NOTCHES = 64;

    interface Out {
        /** False: the phone refused it. */
        boolean event(int action, int actionButton, int buttons, float x, float y, int meta, float h, float v);
    }

    private final Out out;
    private int buttons;
    private boolean hovering;
    private float x;
    private float y;

    Strokes(Out out) {
        this.out = out;
    }

    /** Whether a record is one of ours, to the last bit. Anything else ends the program. */
    static boolean valid(int type, int button, int zero, float x, float y, int meta, float h, float v) {
        boolean one = button != 0 && (button & ~BUTTONS) == 0 && (button & (button - 1)) == 0;
        boolean pressed = type == PRESS || type == RELEASE;
        // Also false for NaN.
        boolean inside = x >= 0 && x <= 1 && y >= 0 && y <= 1;
        boolean notches = Math.abs(h) <= MOST_NOTCHES && Math.abs(v) <= MOST_NOTCHES;
        return type >= PRESS && type <= CANCEL && (pressed ? one : button == 0) && zero == 0 && inside
                && (meta & ~META) == 0 && (type == SCROLL ? notches : h == 0 && v == 0);
    }

    /** False when the phone refused an event. */
    boolean record(int type, int button, float x, float y, int meta, float h, float v) {
        if (type != LEAVE && type != CANCEL) {
            this.x = x;
            this.y = y;
        }
        switch (type) {
            case PRESS: {
                if ((buttons & button) != 0) {
                    return true;
                }
                boolean first = buttons == 0;
                buttons |= button;
                // The dispatcher ends the hover by itself.
                hovering = false;
                return (!first || send(ACTION_DOWN, 0, meta)) && send(ACTION_BUTTON_PRESS, button, meta);
            }
            case RELEASE: {
                if ((buttons & button) == 0) {
                    return true;
                }
                buttons &= ~button;
                boolean ok = send(ACTION_BUTTON_RELEASE, button, meta);
                if (buttons == 0) {
                    ok = send(ACTION_UP, 0, meta) && ok;
                    // The pointer is still there: what lies below it lights up again.
                    ok = hover(meta) && ok;
                }
                return ok;
            }
            case MOVE:
                return buttons != 0 ? send(ACTION_MOVE, 0, meta) : hover(meta);
            case SCROLL:
                return out.event(ACTION_SCROLL, 0, buttons, this.x, this.y, meta, h, v);
            case LEAVE:
                if (buttons != 0 || !hovering) {
                    return true;
                }
                hovering = false;
                return send(ACTION_HOVER_EXIT, 0, meta);
            default: {
                if (buttons == 0) {
                    return record(LEAVE, 0, 0, 0, meta, 0, 0);
                }
                buttons = 0;
                return send(ACTION_CANCEL, 0, meta);
            }
        }
    }

    private boolean hover(int meta) {
        hovering = true;
        return send(ACTION_HOVER_MOVE, 0, meta);
    }

    private boolean send(int action, int actionButton, int meta) {
        return out.event(action, actionButton, buttons, x, y, meta, 0, 0);
    }
}
