package io.conduit.call;

import java.io.DataInputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.OutputStream;

/** Both directions: one byte for the kind, two for the length (big endian), then the content. */
final class Wire {
    /** Before the first record: whatever the phone prints on its own comes before it. */
    static final String START = "conduit-call 1\n";

    // From the computer.
    /** One byte: {@link #REST}, {@link #RECORD} or {@link #TALK}. */
    static final int MODE = 'M';
    static final int REST = 0;
    static final int RECORD = 1;
    static final int TALK = 2;
    /** One byte, 1: the user muted themselves. It holds beyond {@link #TALK}: the phone's microphone then stays off. */
    static final int QUIET = 'Q';
    /** Its microphone. */
    static final int VOICE = 'V';

    // From the phone.
    /** Both sides together, for a recording. */
    static final int BOTH = 'B';
    /** The other side alone. */
    static final int OTHER = 'O';
    /** One byte, below. */
    static final int NEWS = 'N';
    static final int MICROPHONE_OFF = 1;
    static final int MICROPHONE_ON = 2;
    static final int CANNOT_TAKE = 3;
    static final int CANNOT_GIVE = 4;
    static final int CALL_IS_OVER = 5;

    /** 40 ms of 48000 samples a second, two bytes each, little endian, one channel. */
    static final int LONGEST = 3840;

    static final class Record {
        int kind;
        int length;
        final byte[] content = new byte[LONGEST];
    }

    /** False at the end. Anything that is no record throws. */
    static boolean read(DataInputStream in, Record r) throws IOException {
        int kind = in.read();
        if (kind < 0) {
            return false;
        }
        int length = in.readUnsignedShort();
        boolean isGood = kind == MODE || kind == QUIET ? length == 1 : kind == VOICE && length > 0 && length % 2 == 0 && length <= LONGEST;
        if (!isGood) {
            throw new IOException();
        }
        try {
            in.readFully(r.content, 0, length);
        } catch (EOFException e) {
            return false;
        }
        if (length == 1 && (r.content[0] < 0 || r.content[0] > (kind == MODE ? TALK : 1))) {
            throw new IOException();
        }
        r.kind = kind;
        r.length = length;
        return true;
    }

    static void write(OutputStream out, int kind, byte[] content, int length) throws IOException {
        byte[] whole = new byte[3 + length];
        whole[0] = (byte) kind;
        whole[1] = (byte) (length >> 8);
        whole[2] = (byte) length;
        System.arraycopy(content, 0, whole, 3, length);
        synchronized (out) {
            out.write(whole);
            out.flush();
        }
    }

    /** {@code count} samples of {@code channels} channels each become one channel. */
    static int mix(short[] from, int count, int channels, byte[] to) {
        int frames = count / channels;
        for (int i = 0; i < frames; i++) {
            int sum = 0;
            for (int c = 0; c < channels; c++) {
                sum += from[i * channels + c];
            }
            int v = sum / channels;
            to[2 * i] = (byte) v;
            to[2 * i + 1] = (byte) (v >> 8);
        }
        return frames * 2;
    }

    private Wire() { }
}
