package io.conduit.call;

/** The phone's own microphone may be off only while the computer really sends its own: a computer that sleeps, crashes or
 *  loses the connection must not leave anyone unheard in a running call. */
final class Leash {
    /** The computer sends every 20 ms, silence included. Milliseconds. */
    static final long LIMIT = 1500;

    private boolean isWanted;
    private boolean isQuiet;
    private boolean hasHeard;
    private long last;

    synchronized void want(boolean on) {
        isWanted = on;
        hasHeard = false;
    }

    /** The user muted themselves: then a pause of the connection must not make anybody heard. */
    synchronized void quiet(boolean on) {
        isQuiet = on;
    }

    synchronized boolean isQuiet() {
        return isQuiet;
    }

    synchronized void heard(long now) {
        hasHeard = true;
        last = now;
    }

    synchronized boolean mayBeOff(long now) {
        return isWanted && hasHeard && (isQuiet || now - last <= LIMIT);
    }

    /**
     * How many of {@code count} samples to put behind the ones that still wait. What arrives in a heap after a pause is
     * left out, or everything said from then on would come late.
     */
    static int room(int waiting, int count, int limit) {
        return waiting < 0 ? count : Math.max(0, Math.min(count, limit - waiting));
    }
}
