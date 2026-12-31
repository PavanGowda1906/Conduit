package io.conduit.mouse;

import android.os.Build;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.InputEvent;
import android.view.MotionEvent;
import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.EOFException;
import java.io.File;
import java.lang.reflect.Method;

/**
 * Conduit's mouse on the phone: gives one display true mouse events. It runs as the shell user for as long
 * as the computer holds the other end of its standard input, which is the only way to reach it: there is no
 * socket, and other apps can't open the pipes of a shell process. It can do nothing but move the mouse,
 * keeps nothing, logs nothing, and removes its own file when it ends.
 *
 * <pre>app_process / io.conduit.mouse.Main scid=0123abcd display=7</pre>
 *
 * The phone's own screen (display 0) needs "display=0 phone". It prints "ready" once it can work, then
 * reads records of exactly 24 bytes, big endian: type, button, u16 0, float x, float y (parts of the
 * display), int meta state, float notches to the right, float notches up. The first record that is
 * anything else ends it.
 */
public final class Main {
    /** The size is asked for again after this many milliseconds. */
    private static final int SIZE_AGE = 250;

    private final int display;
    private final Object input;
    private final Method inject;
    /** Null on Android 9, where every event goes to the phone's own screen. */
    private final Method setDisplayId;
    private final Method setActionButton;
    private final Object displays;
    private final Method displayInfo;
    private final MotionEvent.PointerProperties[] pointer = {new MotionEvent.PointerProperties()};
    private float width;
    private float height;
    private long measured;
    private long downTime;

    private Main(int display) throws Exception {
        this.display = display;
        Class<?> manager;
        try {
            manager = Class.forName("android.hardware.input.InputManagerGlobal"); // Android 14
        } catch (ClassNotFoundException e) {
            manager = Class.forName("android.hardware.input.InputManager");
        }
        input = manager.getDeclaredMethod("getInstance").invoke(null);
        inject = manager.getMethod("injectInputEvent", InputEvent.class, int.class);
        setDisplayId = display == 0 && Build.VERSION.SDK_INT < 29 ? null : InputEvent.class.getMethod("setDisplayId", int.class);
        setActionButton = MotionEvent.class.getMethod("setActionButton", int.class);
        Class<?> global = Class.forName("android.hardware.display.DisplayManagerGlobal");
        displays = global.getDeclaredMethod("getInstance").invoke(null);
        displayInfo = global.getMethod("getDisplayInfo", int.class);
        // A new one has the id -1, and the phone refuses every event with that.
        pointer[0].id = 0;
        pointer[0].toolType = MotionEvent.TOOL_TYPE_MOUSE;
        if (!measure()) {
            throw new IllegalStateException();
        }
    }

    /** The display's size as its apps see it. It changes when the phone turns or the window is resized. */
    private boolean measure() throws Exception {
        Object info = displayInfo.invoke(displays, display);
        if (info == null) {
            return false;
        }
        width = info.getClass().getField("logicalWidth").getInt(info);
        height = info.getClass().getField("logicalHeight").getInt(info);
        measured = SystemClock.uptimeMillis();
        return width > 0 && height > 0;
    }

    private boolean event(int action, int actionButton, int buttons, float x, float y, int meta, float h, float v) {
        try {
            long now = SystemClock.uptimeMillis();
            if (action == MotionEvent.ACTION_DOWN) {
                downTime = now;
            }
            MotionEvent.PointerCoords[] at = {new MotionEvent.PointerCoords()};
            at[0].x = Math.min(x * width, width - 1);
            at[0].y = Math.min(y * height, height - 1);
            at[0].pressure = buttons != 0 ? 1 : 0;
            at[0].setAxisValue(MotionEvent.AXIS_HSCROLL, h);
            at[0].setAxisValue(MotionEvent.AXIS_VSCROLL, v);
            boolean gesture = buttons != 0 || action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL
                    || action == MotionEvent.ACTION_BUTTON_RELEASE;
            MotionEvent e = MotionEvent.obtain(gesture ? downTime : now, now, action, 1, pointer, at, meta, buttons,
                    1f, 1f, 0, 0, InputDevice.SOURCE_MOUSE, 0);
            try {
                if (setDisplayId != null) {
                    setDisplayId.invoke(e, display);
                }
                if (actionButton != 0) {
                    setActionButton.invoke(e, actionButton);
                }
                // 0: does not wait for the app, so a busy one doesn't hold up the mouse.
                return (Boolean) inject.invoke(input, e, 0);
            } finally {
                e.recycle();
            }
        } catch (Exception e) {
            return false;
        }
    }

    /** The exit code. */
    private int run() throws Exception {
        Strokes strokes = new Strokes(this::event);
        DataInputStream in = new DataInputStream(new BufferedInputStream(System.in, 4096));
        System.out.println("ready");
        System.out.flush();
        try {
            while (true) {
                int type = in.readUnsignedByte();
                int button = in.readUnsignedByte();
                int zero = in.readUnsignedShort();
                float x = in.readFloat();
                float y = in.readFloat();
                int meta = in.readInt();
                float h = in.readFloat();
                float v = in.readFloat();
                if (!Strokes.valid(type, button, zero, x, y, meta, h, v)) {
                    return 3;
                }
                if (SystemClock.uptimeMillis() - measured > SIZE_AGE && !measure()) {
                    return 4;
                }
                if (!strokes.record(type, button, x, y, meta, h, v)) {
                    return 5;
                }
            }
        } catch (EOFException e) {
            return 0;
        } finally {
            strokes.record(Strokes.CANCEL, 0, 0, 0, 0, 0, 0);
        }
    }

    static int display(String[] args) {
        String d = args[1];
        if (!d.startsWith("display=")) {
            throw new IllegalArgumentException();
        }
        int id = Integer.parseInt(d.substring(8));
        boolean phone = args.length == 3 && args[2].equals("phone");
        if (id < 0 || (id == 0) != phone || args.length > 3) {
            throw new IllegalArgumentException();
        }
        return id;
    }

    public static void main(String[] args) {
        int code = 1;
        try {
            code = new Main(display(args)).run();
        } catch (Throwable t) {
            code = 2;
        }
        removeOwnFile();
        // Android's own threads would keep the process.
        System.exit(code);
    }

    static void removeOwnFile() {
        String self = System.getenv("CLASSPATH");
        if (self != null && self.startsWith("/data/local/tmp/conduit-mouse-")) {
            new File(self).delete();
        }
    }
}
