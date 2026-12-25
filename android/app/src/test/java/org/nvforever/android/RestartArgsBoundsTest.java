package org.nvforever.android;

/**
 * Verifies that GameActivity and HandoffCoordinator enforce identical transport-safe
 * bounds on restart arguments across both sides of the Binder IPC boundary.
 */
public final class RestartArgsBoundsTest {
    private static final String REQUEST_ID = "0123456789abcdef0123456789abcdef";
    private static int checks;

    private static void require(boolean condition, String message) {
        checks++;
        if (!condition) throw new AssertionError(message);
    }

    private static String exactLengthArgs(int totalChars) {
        StringBuilder sb = new StringBuilder(totalChars);
        sb.append("[\"");
        for (int i = 0; i < totalChars - 4; i++) sb.append('a');
        sb.append("\"]");
        return sb.toString();
    }

    private static String repeatedArgs(int count) {
        StringBuilder sb = new StringBuilder(count * 3 + 2);
        sb.append('[');
        for (int i = 0; i < count; i++) {
            if (i > 0) sb.append(',');
            sb.append("\"x\"");
        }
        sb.append(']');
        return sb.toString();
    }

    private static void assertBothAccept(String args, String label) {
        String activityErr = GameActivity.validateRestartArgs(args);
        require(activityErr == null, label + ": GameActivity rejected valid args: " + activityErr);
        HandoffCoordinator coordinator = new HandoffCoordinator(REQUEST_ID, args, 42, 0);
        require(coordinator.args.equals(args), label + ": coordinator retained args");
    }

    private static void assertBothReject(String args, String label) {
        String activityErr = GameActivity.validateRestartArgs(args);
        require(activityErr != null && !activityErr.isEmpty(), label + ": GameActivity unexpectedly accepted args");
        boolean coordinatorRejected = false;
        try {
            new HandoffCoordinator(REQUEST_ID, args, 42, 0);
        } catch (IllegalArgumentException expected) {
            coordinatorRejected = true;
        }
        require(coordinatorRejected, label + ": HandoffCoordinator unexpectedly accepted args");
    }

    public static void main(String[] args) {
        // Shared constants stay well below Android's ~1 MiB Binder IPC transaction limit.
        require(HandoffCoordinator.MAX_RESTART_ARGS_CHARS == 262_144, "transport-safe char cap");
        require(HandoffCoordinator.MAX_RESTART_ARGS_COUNT == 4_096, "transport-safe arg count cap");

        assertBothAccept("[]", "empty array");
        assertBothAccept("[\"--play\",\"--load\",\"synthetic\\\\mods\\\\a\\u0041.nvfsave\"]", "escaped strings");
        assertBothAccept("  [ \"--play\" , \"--menu\" ]  ", "whitespace around JSON strings");

        String atMaxChars = exactLengthArgs(HandoffCoordinator.MAX_RESTART_ARGS_CHARS);
        require(atMaxChars.length() == HandoffCoordinator.MAX_RESTART_ARGS_CHARS, "exact char bound length");
        assertBothAccept(atMaxChars, "exact MAX_RESTART_ARGS_CHARS");
        assertBothReject(exactLengthArgs(HandoffCoordinator.MAX_RESTART_ARGS_CHARS + 1), "MAX_RESTART_ARGS_CHARS + 1");

        assertBothAccept(repeatedArgs(HandoffCoordinator.MAX_RESTART_ARGS_COUNT), "exact MAX_RESTART_ARGS_COUNT");
        assertBothReject(repeatedArgs(HandoffCoordinator.MAX_RESTART_ARGS_COUNT + 1), "MAX_RESTART_ARGS_COUNT + 1");

        for (String invalid : new String[]{
            null,
            "",
            "{}",
            "\"--play\"",
            "[123]",
            "[\"--play\", null]",
            "[\"--play\",]",
            "[\"unterminated",
            "[] trailing",
            "[\"bad\\qescape\"]",
            "[\"bad\\u123x\"]",
            "[\"raw\nnewline\"]",
        }) {
            assertBothReject(invalid, "invalid=" + invalid);
        }

        System.out.println("RestartArgsBoundsTest: PASS (" + checks + " checks)");
    }
}
