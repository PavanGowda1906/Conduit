package io.conduit.call;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.IOException;

/** Runs on the computer, by build.sh. */
public final class CallTest {
    static void check(boolean isRight, String what) {
        if (!isRight) {
            throw new AssertionError(what);
        }
    }

    static DataInputStream in(int... bytes) {
        byte[] b = new byte[bytes.length];
        for (int i = 0; i < b.length; i++) {
            b[i] = (byte) bytes[i];
        }
        return new DataInputStream(new ByteArrayInputStream(b));
    }

    static void refused(String what, int... bytes) {
        try {
            Wire.read(in(bytes), new Wire.Record());
        } catch (IOException e) {
            return;
        }
        throw new AssertionError(what);
    }

    public static void main(String[] args) throws IOException {
        Leash l = new Leash();
        check(!l.mayBeOff(0), "nobody asked");
        l.heard(10);
        check(!l.mayBeOff(10), "sound alone does not silence the phone");
        l.want(true);
        check(!l.mayBeOff(20), "not before the computer's first sound");
        l.heard(30);
        check(l.mayBeOff(30) && l.mayBeOff(30 + Leash.LIMIT), "while it sends");
        check(!l.mayBeOff(31 + Leash.LIMIT), "it stopped sending");
        l.heard(5000);
        check(l.mayBeOff(5001), "it is back");
        l.quiet(true);
        check(l.mayBeOff(99999), "muted by the user: a pause changes nothing");
        l.quiet(false);
        check(!l.mayBeOff(99999), "no longer muted");
        l.heard(5000);
        l.want(false);
        check(!l.mayBeOff(5002), "back on the phone");
        l.want(true);
        check(!l.mayBeOff(5003), "the next time waits for sound again");

        check(Leash.room(0, 960, 5760) == 960, "room");
        check(Leash.room(5000, 960, 5760) == 760, "some room");
        check(Leash.room(5760, 960, 5760) == 0 && Leash.room(9999, 960, 5760) == 0, "none");
        check(Leash.room(-3, 960, 5760) == 960, "it ran dry");

        Wire.Record r = new Wire.Record();
        DataInputStream two = in('M', 0, 1, 2, 'V', 0, 2, 7, 8);
        check(Wire.read(two, r) && r.kind == Wire.MODE && r.length == 1 && r.content[0] == Wire.TALK, "mode");
        check(Wire.read(two, r) && r.kind == Wire.VOICE && r.length == 2 && r.content[1] == 8, "voice");
        check(!Wire.read(two, r), "the end");
        check(!Wire.read(in('V', 0, 4, 1), r), "cut off in the middle");
        refused("unknown", 'X', 0, 1, 0);
        refused("unknown mode", 'M', 0, 1, 3);
        check(Wire.read(in('Q', 0, 1, 1), r) && r.kind == Wire.QUIET, "quiet");
        refused("half quiet", 'Q', 0, 1, 2);
        refused("long mode", 'M', 0, 2, 0, 0);
        refused("half a sample", 'V', 0, 3, 1, 2, 3);
        refused("nothing", 'V', 0, 0);
        refused("too long", 'V', 0x0f, 0x02);

        byte[] to = new byte[4];
        check(Wire.mix(new short[] {100, 300, -32768, -32768}, 4, 2, to) == 4, "two channels");
        check((to[0] & 255 | to[1] << 8) == 200 && (to[2] & 255 | to[3] << 8) == -32768, "their middle");
        check(Wire.mix(new short[] {-2, 5}, 2, 1, to) == 4 && (to[0] & 255 | to[1] << 8) == -2 && to[2] == 5, "one channel");

        ByteArrayOutputStream out = new ByteArrayOutputStream();
        Wire.write(out, Wire.OTHER, new byte[300], 300);
        byte[] b = out.toByteArray();
        check(b.length == 303 && b[0] == 'O' && b[1] == 1 && b[2] == 44, "a record");
        System.out.println("CallTest: all right");
    }

    private CallTest() { }
}
