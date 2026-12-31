package io.conduit.mouse;

import android.os.Build;
import android.os.IBinder;
import android.system.Os;
import android.system.OsConstants;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileDescriptor;
import java.io.IOException;
import java.io.InputStream;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/**
 * "Continue here": makes the screen of a window on the computer offer what the phone's own screen does, so that an app
 * which moves there and back goes on where it was. scrcpy's screen has no touch panel, and Android builds an app's page
 * anew for that. It gets one that never touches anything, and a keyboard that never types while the phone's screen has one.
 *
 * <pre>app_process / io.conduit.mouse.Twin scid=0123abcd display=7</pre>
 *
 * It prints "ready" when both offer the same, "refused" when they don't and this phone lets nobody change that (below Android
 * 14 adb's shell may not give a screen a device of its own), and "unsure" when it did not work this time. It runs as the shell user for as long as the computer holds its
 * standard input, and then until the window's screen is gone, so that the way back is the same. It keeps nothing, logs
 * nothing, and removes its own file when it ends.
 */
public final class Twin {
    /** One finger: touching, in range, its number, and where, of 0..32767. No input ever follows. */
    private static final int[] PANEL = {
        0x05, 0x0d, 0x09, 0x04, 0xa1, 0x01, 0x85, 0x01, 0x09, 0x22, 0xa1, 0x02,
        0x09, 0x42, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02,
        0x09, 0x32, 0x81, 0x02, 0x95, 0x06, 0x81, 0x03,
        0x09, 0x51, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02,
        0x05, 0x01, 0x09, 0x30, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x01, 0x81, 0x02, 0x09, 0x31, 0x81, 0x02,
        0xc0, 0x05, 0x0d, 0x09, 0x54, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0xc0};
    /** The plain keyboard of every computer. */
    private static final int[] KEYBOARD = {
        0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01,
        0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x75, 0x08, 0x95, 0x01, 0x81, 0x01,
        0x19, 0x00, 0x29, 0x65, 0x25, 0x65, 0x95, 0x06, 0x81, 0x00, 0xc0};
    /** One key for music: Android looks at all its screens again when a device comes or goes. */
    private static final int[] NUDGE = {
        0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0x15, 0x00, 0x25, 0x01, 0x09, 0xcd, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02,
        0x95, 0x07, 0x81, 0x03, 0xc0};
    private static final int UHID_CREATE2 = 11;
    private static final short BUS_VIRTUAL = 6;

    private final int display;
    private final String port = "conduit:" + Os.getpid();
    private final Object displays;
    private final Method displayInfo;
    private final List<FileDescriptor> devices = new ArrayList<>();
    private boolean tied;

    private Twin(int display) throws Exception {
        this.display = display;
        Class<?> global = Class.forName("android.hardware.display.DisplayManagerGlobal");
        displays = global.getDeclaredMethod("getInstance").invoke(null);
        displayInfo = global.getMethod("getDisplayInfo", int.class);
    }

    private Object info() throws Exception {
        return displayInfo.invoke(displays, display);
    }

    private static String dump() throws IOException {
        Process p = new ProcessBuilder("dumpsys", "window", "displays").redirectErrorStream(true).start();
        p.getOutputStream().close();
        ByteArrayOutputStream all = new ByteArrayOutputStream();
        try (InputStream in = p.getInputStream()) {
            byte[] b = new byte[16384];
            for (int n = in.read(b); n >= 0; n = in.read(b)) {
                all.write(b, 0, n);
            }
        }
        return new String(all.toByteArray(), StandardCharsets.UTF_8);
    }

    /** False when this phone does not let us. */
    private boolean tie(boolean on) {
        try {
            Object binder = Class.forName("android.os.ServiceManager").getMethod("getService", String.class).invoke(null, "input");
            Object input = Class.forName("android.hardware.input.IInputManager$Stub").getMethod("asInterface", IBinder.class).invoke(null, binder);
            String name = (on ? "add" : "remove") + "UniqueIdAssociation" + (Build.VERSION.SDK_INT >= 35 ? "ByPort" : "");
            if (on) {
                Object info = info();
                String id = (String) info.getClass().getField("uniqueId").get(info);
                input.getClass().getMethod(name, String.class, String.class).invoke(input, port, id);
            } else {
                input.getClass().getMethod(name, String.class).invoke(input, port);
            }
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    private FileDescriptor device(int[] what) throws Exception {
        FileDescriptor fd = Os.open("/dev/uhid", OsConstants.O_RDWR, 0);
        // struct uhid_create2_req: name, port, serial number, then the rest.
        ByteBuffer b = ByteBuffer.allocate(4380).order(ByteOrder.nativeOrder());
        b.putInt(UHID_CREATE2).put("Conduit".getBytes(StandardCharsets.US_ASCII));
        b.position(4 + 128);
        b.put(port.getBytes(StandardCharsets.US_ASCII));
        b.position(4 + 256);
        b.putShort((short) what.length).putShort(BUS_VIRTUAL).putInt(0).putInt(0).putInt(0).putInt(0);
        for (int x : what) {
            b.put((byte) x);
        }
        try {
            Os.write(fd, b.array(), 0, b.capacity());
        } catch (Exception e) {
            Os.close(fd);
            throw e;
        }
        return fd;
    }

    private void add(int[] what) throws Exception {
        devices.add(device(what));
    }

    private static final String READY = "ready";
    private static final String REFUSED = "refused";
    private static final String UNSURE = "unsure";

    private String prepare() throws Exception {
        boolean panel = false;
        boolean keyboard = false;
        for (int i = 0; i < 12; i++) {
            String dump = dump();
            Abilities phone = Abilities.of(0, dump);
            Abilities window = Abilities.of(display, dump);
            if (phone == null || window == null) {
                if (Build.VERSION.SDK_INT <= 30) {
                    // Android 10 and 11 say nothing about it. Only 11 builds no page anew for it.
                    return Build.VERSION.SDK_INT == 30 ? READY : REFUSED;
                }
                Thread.sleep(150);
                continue;
            }
            if (phone.same(window)) {
                return READY;
            }
            boolean wantsPanel = phone.touch && !window.touch;
            boolean wantsKeyboard = phone.hasLetters() && !window.hasLetters();
            if (!wantsPanel && !wantsKeyboard) {
                return UNSURE;
            }
            if (!tied) {
                tied = tie(true);
                if (!tied) {
                    return REFUSED;
                }
            }
            if (wantsPanel && !panel) {
                add(PANEL);
                panel = true;
            } else if (wantsKeyboard && !keyboard) {
                add(KEYBOARD);
                keyboard = true;
            } else if (i % 3 == 2) {
                // It is there, but Android counted before it was: let it count again.
                FileDescriptor nudge = device(NUDGE);
                Thread.sleep(250);
                Os.close(nudge);
            }
            Thread.sleep(150);
        }
        return UNSURE;
    }

    private int run() throws Exception {
        try {
            String answer = prepare();
            System.out.println(answer);
            if (!answer.equals(READY)) {
                return answer.equals(REFUSED) ? 6 : 7;
            }
            while (System.in.read() >= 0) {
                // Nothing is said to it.
            }
            // The window's screen goes first: until then its app must not lose the panel.
            for (int i = 0; i < 50 && info() != null; i++) {
                Thread.sleep(100);
            }
            Thread.sleep(700);
            return 0;
        } finally {
            for (FileDescriptor fd : devices) {
                Os.close(fd);
            }
            if (tied) {
                tie(false);
            }
        }
    }

    public static void main(String[] args) {
        int code = 2;
        try {
            int display = Main.display(args);
            code = display == 0 ? 2 : new Twin(display).run();
        } catch (Throwable t) {
            code = 2;
        }
        Main.removeOwnFile();
        // Android's own threads would keep the process.
        System.exit(code);
    }
}
