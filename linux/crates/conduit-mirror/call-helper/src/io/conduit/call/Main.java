package io.conduit.call;

import android.content.ComponentName;
import android.content.Context;
import android.content.pm.PackageManager;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.Process;
import android.os.SystemClock;
import android.system.ErrnoException;
import android.system.Os;
import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.util.Arrays;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * The sound of a running phone call, for the computer that started this over adb: to record it there, and to talk
 * through it. It runs as the shell user for as long as the computer holds the other end of its standard input, which is
 * the only way to reach it; without a call it ends by itself. Sound only passes through: nothing of it is kept or logged.
 *
 * <pre>
 * app_process / io.conduit.call.Main can              what this phone allows, as one line; also turns the microphone
 *                                                     back on if one of these was killed while it was off
 * app_process / io.conduit.call.Main run id=0123abcd  see {@link Wire}
 * </pre>
 */
public final class Main {
    private static final int RATE = 48000;
    /** 10 ms. */
    private static final int BLOCK = RATE / 100;
    /** What may wait to be said into the call. */
    private static final int WAITING = 12 * BLOCK;
    /** There while the microphone is off because of us. */
    private static final File NOTE = new File("/data/local/tmp/conduit-call-microphone-off");

    private final Shell shell;
    private final AudioManager audio;
    private final OutputStream out = new FileOutputStream(java.io.FileDescriptor.out);
    private final Leash leash = new Leash();
    /** Sent by a thread of its own: a connection that takes nothing any more must not hold up the microphone. */
    private final BlockingQueue<Integer> news = new LinkedBlockingQueue<>();
    private volatile int mode = Wire.REST;
    private volatile boolean isOver;
    private boolean isMicrophoneOff;
    private AudioTrack track;
    private int written;

    private Main(Shell shell) {
        this.shell = shell;
        audio = (AudioManager) shell.getSystemService(Context.AUDIO_SERVICE);
    }

    private boolean may(String permission) {
        return shell.checkPermission("android.permission." + permission, Process.myPid(), Process.myUid()) == PackageManager.PERMISSION_GRANTED;
    }

    /** Android 11 is the first that lets the shell record. */
    private boolean canTake() {
        return Build.VERSION.SDK_INT >= 30 && may("CAPTURE_AUDIO_OUTPUT") && may("RECORD_AUDIO");
    }

    /** Android 13 is the first that has a way in, where the phone's own sound system has one. */
    private boolean canTalk() {
        try {
            return Build.VERSION.SDK_INT >= 33 && may("CALL_AUDIO_INTERCEPTION")
                    && (Boolean) AudioManager.class.getMethod("isPstnCallAudioInterceptable").invoke(audio);
        } catch (Throwable t) {
            return false;
        }
    }

    /** What one that was killed left behind. */
    private void giveBack() {
        if (NOTE.exists()) {
            audio.setMicrophoneMute(false);
            NOTE.delete();
        }
        File[] files = NOTE.getParentFile().listFiles();
        for (File f : files == null ? new File[0] : files) {
            try {
                // One that was just brought is about to start.
                if (isOurs(f.getPath()) && System.currentTimeMillis() / 1000 - Os.stat(f.getPath()).st_ctime > 60) {
                    f.delete();
                }
            } catch (ErrnoException ignored) { }
        }
    }

    private static boolean isOurs(String path) {
        return path != null && path.startsWith("/data/local/tmp/conduit-call-") && path.endsWith(".jar");
    }

    // The microphone

    /** First the note, then the deed. */
    private synchronized void holdMicrophone() {
        boolean off = !isOver && leash.mayBeOff(SystemClock.elapsedRealtime());
        // Moving the call to another earpiece can turn it on again.
        if (off == isMicrophoneOff && (!off || audio.isMicrophoneMute())) {
            return;
        }
        if (off) {
            try {
                NOTE.createNewFile();
            } catch (IOException e) {
                return;
            }
        }
        // Muted here and taken back to the phone: muted there too. The app on the phone knows, and ends it with the call.
        if (off || isOver || !leash.isQuiet()) {
            audio.setMicrophoneMute(off);
        }
        if (!off) {
            NOTE.delete();
        }
        if (off != isMicrophoneOff) {
            isMicrophoneOff = off;
            tell(off ? Wire.MICROPHONE_OFF : Wire.MICROPHONE_ON);
        }
    }

    private void watch() {
        long quietSince = 0;
        while (!isOver) {
            holdMicrophone();
            int now = audio.getMode();
            if (now != AudioManager.MODE_NORMAL) {
                quietSince = 0;
            } else if (quietSince == 0) {
                quietSince = SystemClock.elapsedRealtime();
            } else if (SystemClock.elapsedRealtime() - quietSince > 3000) {
                tell(Wire.CALL_IS_OVER);
                SystemClock.sleep(200);
                end(0);
            }
            SystemClock.sleep(100);
        }
    }

    // From the call

    private void take() {
        int is = Wire.REST;
        AudioRecord record = null;
        short[] sound = new short[2 * BLOCK];
        byte[] bytes = new byte[2 * BLOCK];
        while (!isOver) {
            int want = mode;
            if (want != is) {
                if (record != null) {
                    record.release();
                }
                record = want == Wire.REST ? null : open(want);
                is = want;
                if (record == null && want != Wire.REST) {
                    tell(Wire.CANNOT_TAKE);
                }
            }
            if (record == null) {
                SystemClock.sleep(20);
                continue;
            }
            int channels = record.getChannelCount();
            int n = record.read(sound, 0, BLOCK * channels);
            if (n < 0) {
                record.release();
                record = null;
                lost(Wire.CANNOT_TAKE);
            } else if (n > 0) {
                send(is == Wire.TALK ? Wire.OTHER : Wire.BOTH, bytes, Wire.mix(sound, n, channels, bytes));
            }
        }
        Arrays.fill(sound, (short) 0);
        Arrays.fill(bytes, (byte) 0);
        if (record != null) {
            record.release();
        }
    }

    private AudioRecord open(int want) {
        if (want == Wire.TALK) {
            try {
                AudioRecord r = (AudioRecord) AudioManager.class.getMethod("getCallDownlinkExtractionAudioRecord", AudioFormat.class)
                        .invoke(audio, format(AudioFormat.CHANNEL_IN_MONO));
                if (isRunning(r)) {
                    return r;
                }
            } catch (Throwable ignored) { }
        }
        int source = want == Wire.TALK ? MediaRecorder.AudioSource.VOICE_DOWNLINK : MediaRecorder.AudioSource.VOICE_CALL;
        // Android 11 lets only the app in front record: the shell's own, for a moment.
        boolean front = Build.VERSION.SDK_INT == 30;
        try {
            for (int i = 0; i < (front ? 5 : 1); i++) {
                if (front) {
                    if (i == 0) {
                        run("am", "start", "-n", new ComponentName(Shell.PACKAGE, Shell.PACKAGE + ".HeapDumpActivity").flattenToString());
                    }
                    SystemClock.sleep(100);
                }
                try {
                    AudioRecord r = shell.record(source, RATE);
                    if (isRunning(r)) {
                        return r;
                    }
                } catch (Throwable ignored) { }
            }
            return null;
        } finally {
            if (front) {
                run("am", "force-stop", Shell.PACKAGE);
            }
        }
    }

    private static boolean isRunning(AudioRecord r) {
        if (r == null) {
            return false;
        }
        try {
            r.startRecording();
            if (r.getRecordingState() == AudioRecord.RECORDSTATE_RECORDING) {
                return true;
            }
        } catch (IllegalStateException ignored) { }
        r.release();
        return false;
    }

    private static void run(String... command) {
        try {
            new ProcessBuilder(command).redirectOutput(new File("/dev/null")).redirectErrorStream(true).start().waitFor();
        } catch (Exception ignored) { }
    }

    // Into the call

    private void choose(int next) {
        if (next == mode) {
            return;
        }
        if (track != null) {
            leash.want(false);
            holdMicrophone();
            track.release();
            track = null;
        }
        if (next == Wire.TALK) {
            try {
                track = (AudioTrack) AudioManager.class.getMethod("getCallUplinkInjectionAudioTrack", AudioFormat.class)
                        .invoke(audio, format(AudioFormat.CHANNEL_OUT_MONO));
                track.play();
                written = 0;
                leash.want(true);
            } catch (Throwable t) {
                track = null;
                tell(Wire.CANNOT_GIVE);
                next = Wire.REST;
            }
        }
        mode = next;
    }

    private void say(Wire.Record r) {
        if (track == null) {
            return;
        }
        int did;
        try {
            int count = Leash.room(written - track.getPlaybackHeadPosition(), r.length / 2, WAITING);
            did = count == 0 ? 0 : track.write(r.content, 0, 2 * count, AudioTrack.WRITE_NON_BLOCKING);
        } catch (IllegalStateException e) {
            did = -1;
        }
        if (did < 0) {
            choose(Wire.REST);
            lost(Wire.CANNOT_GIVE);
            return;
        }
        written += did / 2;
        leash.heard(SystemClock.elapsedRealtime());
    }

    private static AudioFormat format(int mask) {
        return new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE).setChannelMask(mask).build();
    }

    // To and from the computer

    /** Android takes both ways to the call away when it ends; {@link #watch} says so then. */
    private void lost(int what) {
        if (audio.getMode() != AudioManager.MODE_NORMAL) {
            tell(what);
        }
    }

    private void tell(int what) {
        news.add(what);
    }

    private void post() {
        try {
            while (true) {
                send(Wire.NEWS, new byte[] {news.take().byteValue()}, 1);
            }
        } catch (InterruptedException e) {
            end(2);
        }
    }

    private void send(int kind, byte[] content, int length) {
        try {
            Wire.write(out, kind, content, length);
        } catch (IOException e) {
            end(0);
        }
    }

    /** From any thread, once. Android's own threads would keep the process. */
    private void end(int code) {
        synchronized (this) {
            if (!isOver) {
                isOver = true;
                holdMicrophone();
            }
        }
        String self = System.getenv("CLASSPATH");
        if (isOurs(self)) {
            new File(self).delete();
        }
        System.exit(code);
    }

    private void run() throws Exception {
        out.write(Wire.START.getBytes("US-ASCII"));
        out.flush();
        Thread.setDefaultUncaughtExceptionHandler((thread, error) -> end(2));
        new Thread(this::post).start();
        new Thread(this::watch).start();
        new Thread(this::take).start();
        DataInputStream in = new DataInputStream(new BufferedInputStream(System.in, 8192));
        Wire.Record r = new Wire.Record();
        while (Wire.read(in, r)) {
            if (r.kind == Wire.MODE) {
                choose(r.content[0]);
            } else if (r.kind == Wire.QUIET) {
                leash.quiet(r.content[0] == 1);
            } else {
                say(r);
            }
        }
        Arrays.fill(r.content, (byte) 0);
        end(0);
    }

    public static void main(String[] args) {
        int code = 0;
        Main main = null;
        try {
            main = new Main(Shell.start());
            main.giveBack();
            if (args.length == 1 && args[0].equals("can")) {
                System.out.println("conduit-call sdk=" + Build.VERSION.SDK_INT + " take=" + (main.canTake() ? 1 : 0) + " talk=" + (main.canTalk() ? 1 : 0));
            } else if (args.length == 2 && args[0].equals("run") && args[1].startsWith("id=")) {
                main.run();
            } else {
                code = 3;
            }
        } catch (Throwable t) {
            code = 2;
        }
        System.out.flush();
        if (main != null) {
            main.end(code);
        }
        System.exit(code);
    }
}
