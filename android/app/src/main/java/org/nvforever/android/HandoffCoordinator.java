package org.nvforever.android;

/** Pure request admission/state machine. Android adapters own actual UI/process operations. */
final class HandoffCoordinator {
    /**
     * Transport-safe restart argument bounds shared across GameActivity and RestartActivity.
     * 262,144 UTF-16 chars (~512 KiB in Binder Parcel) stays safely below Android's ~1 MiB
     * shared per-process Binder IPC transaction buffer limit while allowing thousands of mod layers.
     */
    static final int MAX_RESTART_ARGS_CHARS = 262_144;
    static final int MAX_RESTART_ARGS_COUNT = 4_096;

    enum Stage { COVERING, STOPPING, WAITING, COMPLETE, FAILED, CANCELLED }
    interface Processes {
        boolean alive(int pid);
        boolean owned(int pid);
        int successor(int oldPid);
        void stop(int pid);
        void launch(String request, String args) throws Exception;
    }
    final String request, args;
    final int oldPid;
    private Stage stage = Stage.COVERING;
    private int successor = -1;
    private boolean foreground, committed, overlay;
    private long coverEpoch, elapsed, sampled;
    private String error = "";
    /**
     * Validates restart arguments before crossing Binder IPC between GameActivity and RestartActivity.
     * Returns null when valid, or a descriptive error string matching GameActivity.restartEngine.
     */
    static String validateRestartArgs(String args) {
        if (args == null || args.length() > MAX_RESTART_ARGS_CHARS) return "Loading arguments exceed bounds";
        int len = args.length();
        int i = skipJsonWs(args, 0, len);
        if (i >= len || args.charAt(i) != '[') return "Invalid loading arguments";
        i = skipJsonWs(args, i + 1, len);
        if (i >= len) return "Invalid loading arguments";
        if (args.charAt(i) == ']') {
            return skipJsonWs(args, i + 1, len) == len ? null : "Invalid loading arguments";
        }
        int count = 0;
        while (true) {
            if (i >= len) return "Invalid loading arguments";
            if (args.charAt(i) != '"') return "Invalid loading argument";
            count++;
            if (count > MAX_RESTART_ARGS_COUNT) return "Too many loading arguments";
            i = skipJsonString(args, i, len);
            if (i < 0) return "Invalid loading arguments";
            i = skipJsonWs(args, i, len);
            if (i >= len) return "Invalid loading arguments";
            char ch = args.charAt(i);
            if (ch == ']') {
                return skipJsonWs(args, i + 1, len) == len ? null : "Invalid loading arguments";
            }
            if (ch != ',') return "Invalid loading arguments";
            i = skipJsonWs(args, i + 1, len);
            if (i < len && args.charAt(i) == ']') return "Invalid loading arguments";
        }
    }

    private static int skipJsonWs(String s, int i, int len) {
        while (i < len) {
            char c = s.charAt(i);
            if (c != ' ' && c != '\t' && c != '\r' && c != '\n') break;
            i++;
        }
        return i;
    }

    private static int skipJsonString(String s, int i, int len) {
        i++;
        while (i < len) {
            char c = s.charAt(i++);
            if (c == '"') return i;
            if (c < 0x20) return -1;
            if (c == '\\') {
                if (i >= len) return -1;
                char esc = s.charAt(i++);
                switch (esc) {
                    case '"', '\\', '/', 'b', 'f', 'n', 'r', 't' -> {}
                    case 'u' -> {
                        if (i + 4 > len) return -1;
                        for (int k = 0; k < 4; k++) {
                            char h = s.charAt(i++);
                            boolean hex = (h >= '0' && h <= '9')
                                || (h >= 'a' && h <= 'f')
                                || (h >= 'A' && h <= 'F');
                            if (!hex) return -1;
                        }
                    }
                    default -> { return -1; }
                }
            }
        }
        return -1;
    }

    HandoffCoordinator(String request, String args, int oldPid, long now) {
        if (request == null || !request.matches("[0-9a-f]{32}") || validateRestartArgs(args) != null || oldPid <= 0)
            throw new IllegalArgumentException("Invalid private handoff request");
        this.request = request; this.args = args; this.oldPid = oldPid; sampled = now;
    }
    synchronized Stage stage() { return stage; }
    synchronized String error() { return error; }
    synchronized int successorPid() { return successor; }
    synchronized long coverEpoch() { return coverEpoch; }
    synchronized boolean terminal() { return stage == Stage.COMPLETE || stage == Stage.FAILED || stage == Stage.CANCELLED; }
    private void advance(long now) {
        if (foreground && now >= sampled) elapsed += Math.min(now - sampled, 300000);
        sampled = now;
    }
    synchronized void foreground(boolean active, long now) {
        advance(now);
        if (active != foreground && stage == Stage.COVERING) { coverEpoch++; committed = false; }
        foreground = active;
    }
    synchronized void coverCommitted(String id, long epoch) {
        if (stage == Stage.COVERING && foreground && request.equals(id) && coverEpoch == epoch) committed = true;
    }
    synchronized void tick(long now, Processes processes) {
        advance(now);
        if (terminal() || !foreground) return;
        try {
            if (stage == Stage.COVERING) {
                if (elapsed > 15000) { fail("The loading screen could not be prepared."); return; }
                if (!committed) return;
                if (processes.alive(oldPid)) {
                    if (!processes.owned(oldPid)) { fail("The previous game could not be identified."); return; }
                    processes.stop(oldPid);
                }
                stage = Stage.STOPPING; elapsed = 0;
            }
            if (stage == Stage.STOPPING) {
                if (processes.alive(oldPid)) {
                    if (!processes.owned(oldPid)) fail("The previous game could not be identified.");
                    else if (elapsed > 10000) fail("The previous game did not stop.");
                    return;
                }
                // Commit admission before invoking an adapter that can call back immediately.
                stage = Stage.WAITING; elapsed = 0;
                processes.launch(request, args);
            }
            if (stage == Stage.WAITING) {
                int current = processes.successor(oldPid);
                if (successor < 0 && current > 0) successor = current;
                if (successor > 0 && (!processes.alive(successor) || !processes.owned(successor)))
                    fail("The game stopped while loading.");
                else if (elapsed > 180000) fail("Loading took too long. You can return to the launcher.");
            }
        } catch (Exception failure) { fail("The game could not be started. Return to the launcher."); }
    }
    synchronized void overlay(String id, int pid, boolean owned) {
        if (stage != Stage.WAITING || !request.equals(id) || !owned || pid <= 0 || pid == oldPid) return;
        if (successor > 0 && successor != pid) return;
        successor = pid; overlay = true;
    }
    synchronized boolean submitted(String id, int pid, boolean owned) {
        if (stage != Stage.WAITING || !overlay || !request.equals(id) || !owned || successor != pid) return false;
        stage = Stage.COMPLETE; return true;
    }
    synchronized void fail(String message) {
        if (stage == Stage.COMPLETE || stage == Stage.CANCELLED) return;
        stage = Stage.FAILED; error = message;
    }
    synchronized void cancel(Processes processes) {
        if (stage == Stage.COMPLETE || stage == Stage.CANCELLED) return;
        stage = Stage.CANCELLED;
        if (processes.owned(oldPid)) processes.stop(oldPid);
        if (successor > 0 && successor != oldPid && processes.owned(successor)) processes.stop(successor);
    }
}
