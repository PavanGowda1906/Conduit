/*
 * After Workarounds.java, FakeContext.java and AudioDirectCapture.java of scrcpy 5.0.1, shortened and changed:
 *
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 *
 * Licensed under the Apache License, Version 2.0 (the "License"); you may not use this file except in compliance with
 * the License. You may obtain a copy of the License at http://www.apache.org/licenses/LICENSE-2.0. Unless required by
 * applicable law or agreed to in writing, software distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the License for the specific language
 * governing permissions and limitations under the License.
 */
package io.conduit.call;

import android.app.Application;
import android.app.Instrumentation;
import android.content.AttributionSource;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.pm.ApplicationInfo;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.os.Build;
import android.os.Looper;
import android.os.Parcel;
import android.os.Process;
import java.lang.ref.WeakReference;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;

/** The shell user, seen by Android's own classes as the app it belongs to. */
final class Shell extends ContextWrapper {
    static final String PACKAGE = "com.android.shell";

    static Shell start() throws Exception {
        if (Looper.getMainLooper() == null) {
            Looper.prepareMainLooper();
        }
        Class<?> type = Class.forName("android.app.ActivityThread");
        Constructor<?> make = type.getDeclaredConstructor();
        make.setAccessible(true);
        Object thread = make.newInstance();
        set(type, null, "sCurrentActivityThread", thread);
        set(type, thread, "mSystemThread", true);
        // The rest helps on some phones only, and is no reason to stop.
        if (Build.VERSION.SDK_INT >= 31) {
            try {
                Constructor<?> c = Class.forName("android.app.ConfigurationController")
                        .getDeclaredConstructor(Class.forName("android.app.ActivityThreadInternal"));
                c.setAccessible(true);
                set(type, thread, "mConfigurationController", c.newInstance(thread));
            } catch (Throwable ignored) { }
        }
        try {
            Class<?> data = Class.forName("android.app.ActivityThread$AppBindData");
            Constructor<?> c = data.getDeclaredConstructor();
            c.setAccessible(true);
            Object bound = c.newInstance();
            ApplicationInfo info = new ApplicationInfo();
            info.packageName = PACKAGE;
            set(data, bound, "appInfo", info);
            set(type, thread, "mBoundApplication", bound);
        } catch (Throwable ignored) { }
        Shell shell = new Shell((Context) type.getDeclaredMethod("getSystemContext").invoke(thread));
        try {
            set(type, thread, "mInitialApplication", Instrumentation.newApplication(Application.class, shell));
        } catch (Throwable ignored) { }
        return shell;
    }

    private Shell(Context system) {
        super(system);
    }

    @Override
    public String getPackageName() {
        return PACKAGE;
    }

    @Override
    public String getOpPackageName() {
        return PACKAGE;
    }

    /** Android 12 and newer. */
    @Override
    public AttributionSource getAttributionSource() {
        return new AttributionSource.Builder(Process.SHELL_UID).setPackageName(PACKAGE).build();
    }

    @SuppressWarnings("unused") // Android 14 and newer
    public int getDeviceId() {
        return 0;
    }

    @Override
    public Context getApplicationContext() {
        return this;
    }

    AudioRecord record(int source, int rate) throws Exception {
        int mask = AudioFormat.CHANNEL_IN_STEREO;
        int encoding = AudioFormat.ENCODING_PCM_16BIT;
        try {
            AudioRecord.Builder b = new AudioRecord.Builder();
            if (Build.VERSION.SDK_INT >= 31) {
                b.setContext(this);
            }
            return b.setAudioSource(source)
                    .setAudioFormat(new AudioFormat.Builder().setEncoding(encoding).setSampleRate(rate).setChannelMask(mask).build())
                    .setBufferSizeInBytes(8 * Math.max(3840, AudioRecord.getMinBufferSize(rate, mask, encoding)))
                    .build();
        } catch (NullPointerException e) {
            // vivo's own constructor wants the context of a real app.
            return byHand(source, rate, mask, encoding);
        }
    }

    /** What the constructor of AudioRecord does. */
    private AudioRecord byHand(int source, int rate, int mask, int encoding) throws Exception {
        Constructor<AudioRecord> make = AudioRecord.class.getDeclaredConstructor(long.class);
        make.setAccessible(true);
        AudioRecord r = make.newInstance(0L);
        set(r, "mRecordingState", AudioRecord.RECORDSTATE_STOPPED);
        set(r, "mInitializationLooper", Looper.myLooper() != null ? Looper.myLooper() : Looper.getMainLooper());
        AudioAttributes.Builder b = new AudioAttributes.Builder();
        AudioAttributes.Builder.class.getMethod("setInternalCapturePreset", int.class).invoke(b, source);
        AudioAttributes attributes = b.build();
        set(r, "mAudioAttributes", attributes);
        call(r, "audioParamCheck", new Class<?>[] {int.class, int.class, int.class}, source, rate, encoding);
        set(r, "mChannelCount", 2);
        set(r, "mChannelMask", mask);
        int size = 8 * AudioRecord.getMinBufferSize(rate, mask, encoding);
        call(r, "audioBuffSizeCheck", new Class<?>[] {int.class}, size);
        int[] rates = {rate};
        int[] session = {AudioManager.AUDIO_SESSION_ID_GENERATE};
        WeakReference<AudioRecord> self = new WeakReference<>(r);
        Class<?> o = Object.class;
        Class<?> i = int.class;
        Class<?> many = int[].class;
        int result;
        if (Build.VERSION.SDK_INT < 31) {
            result = (int) call(r, "native_setup", new Class<?>[] {o, o, many, i, i, i, i, many, String.class, long.class},
                    self, attributes, rates, mask, 0, encoding, size, session, PACKAGE, 0L);
        } else {
            try (AutoCloseable state = (AutoCloseable) call(getAttributionSource(), "asScopedParcelState", new Class<?>[0])) {
                Parcel who = (Parcel) call(state, "getParcel", new Class<?>[0]);
                result = Build.VERSION.SDK_INT < 34
                        ? (int) call(r, "native_setup", new Class<?>[] {o, o, many, i, i, i, i, many, Parcel.class, long.class, i},
                                self, attributes, rates, mask, 0, encoding, size, session, who, 0L, 0)
                        : (int) call(r, "native_setup", new Class<?>[] {o, o, many, i, i, i, i, many, Parcel.class, long.class, i, i},
                                self, attributes, rates, mask, 0, encoding, size, session, who, 0L, 0, 0);
            }
        }
        if (result != AudioRecord.SUCCESS) {
            throw new IllegalStateException();
        }
        set(r, "mSampleRate", rates[0]);
        set(r, "mSessionId", session[0]);
        set(r, "mState", AudioRecord.STATE_INITIALIZED);
        return r;
    }

    private static Object call(Object on, String name, Class<?>[] types, Object... with) throws Exception {
        Method m = on.getClass().getDeclaredMethod(name, types);
        m.setAccessible(true);
        return m.invoke(on, with);
    }

    private static void set(AudioRecord r, String name, Object value) throws Exception {
        set(AudioRecord.class, r, name, value);
    }

    private static void set(Class<?> type, Object on, String name, Object value) throws Exception {
        Field f = type.getDeclaredField(name);
        f.setAccessible(true);
        f.set(on, value);
    }
}
