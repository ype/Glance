package io.github.ype.glance;

/** The Rust dashboard server (libglance.so). */
final class Native {
    static {
        System.loadLibrary("glance");
    }

    private Native() {}

    /**
     * Starts the server on a background thread (once per process) and returns
     * its URL, or a message starting with "error:".
     *
     * @param dataDir where config.yaml lives; created with demo data on first run
     * @param timezone IANA zone for the first-run config, e.g. "Europe/London"
     */
    static native String start(String dataDir, String timezone);
}
