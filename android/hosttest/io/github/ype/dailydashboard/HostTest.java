package io.github.ype.dailydashboard;

import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;

/**
 * Calls the real JNI entry point (Native.start) from a desktop JVM, the same
 * way MainActivity does, then fetches the dashboard over HTTP.
 * Run via android/hosttest/run.sh.
 */
public class HostTest {
    public static void main(String[] args) throws Exception {
        Path dir = Files.createTempDirectory("dd-hosttest");
        String url = Native.start(dir.toString(), "Europe/London");
        System.out.println("start() -> " + url);
        check(url.startsWith("http://127.0.0.1:"), "start returned a URL");
        check(Files.exists(dir.resolve("config.yaml")), "first run wrote config.yaml");
        check(Native.start(dir.toString(), "Europe/London").equals(url), "second start() is a no-op");

        String html = get(url);
        check(html.contains("id=\"clock\""), "dashboard page served");
        check(html.contains("Demo data"), "first run shows demo data");
        check(get(url + "settings").contains("Edit from your computer"), "settings page served");
        System.out.println("OK: JNI bridge, first-run config and server all work");
        System.exit(0);
    }

    static String get(String u) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(u).openConnection();
        c.setConnectTimeout(5000);
        c.setReadTimeout(10000);
        try (InputStream in = c.getInputStream()) {
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        }
    }

    static void check(boolean ok, String what) {
        System.out.println((ok ? "  pass: " : "  FAIL: ") + what);
        if (!ok) System.exit(1);
    }
}
