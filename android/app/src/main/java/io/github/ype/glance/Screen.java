package io.github.ype.glance;

import android.os.Build;

import java.util.Locale;
import java.util.regex.Pattern;

/**
 * Guesses what kind of screen this device has, so the dashboard can choose
 * its look: "eink" (black and white), "color-eink" (Kaleido) or "color"
 * (an ordinary LCD/OLED tablet or phone). The dashboard's config or
 * Settings can always override the guess.
 */
final class Screen {
    private Screen() {}

    /** Makers whose Android devices are all (or almost all) e-ink. */
    private static final String[] EINK_MAKERS = {
            "onyx", "boox", "bigme", "meebook", "boyue", "likebook", "pocketbook",
            "ireader", "hanvon", "dasung", "ratta", "supernote", "mobiscribe", "moaan",
            "inkpalm", "xrz", "eewrite",
    };

    /** Colour e-ink models: "Note Air3 C", "Tab Ultra C Pro", "Go Color 7", "B751C"… */
    private static final Pattern COLOR_MODEL = Pattern.compile(
            ".*(colou?r|kaleido|gallery).*|.*[0-9 ]c( ?pro| ?plus)?$");

    /** Hisense makes both: its e-ink phones are the A5, A7 and A9 lines. */
    private static final Pattern HISENSE_EINK = Pattern.compile(".*\\ba[579]\\b.*|^hlte.*");

    static String guess() {
        String maker = (Build.MANUFACTURER + " " + Build.BRAND).toLowerCase(Locale.ROOT);
        String model = Build.MODEL.toLowerCase(Locale.ROOT).trim();
        return classify(maker, model);
    }

    static String classify(String maker, String model) {
        boolean eink = false;
        for (String m : EINK_MAKERS) {
            if (maker.contains(m)) {
                eink = true;
                break;
            }
        }
        if (!eink && maker.contains("hisense") && HISENSE_EINK.matcher(model).matches()) {
            eink = true;
        }
        if (!eink) return "color";
        return COLOR_MODEL.matcher(model).matches() ? "color-eink" : "eink";
    }
}
