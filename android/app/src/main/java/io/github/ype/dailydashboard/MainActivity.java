package io.github.ype.dailydashboard;

import android.app.Activity;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.TextView;

import java.util.TimeZone;

/**
 * Fullscreen, always-on WebView showing the dashboard served by the embedded
 * Rust server on 127.0.0.1.
 */
public class MainActivity extends Activity {
    private static final long RETRY_MS = 3000;

    private final Handler main = new Handler(Looper.getMainLooper());
    private WebView web;
    private String home;

    @Override
    @SuppressWarnings("deprecation") // FLAG_FULLSCREEN: the replacement needs Android 11; this targets 9
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        requestWindowFeature(Window.FEATURE_NO_TITLE);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                | WindowManager.LayoutParams.FLAG_FULLSCREEN);

        web = new WebView(this);
        web.setBackgroundColor(Color.WHITE);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setTextZoom(100); // ignore the system font size; the page scales itself
        s.setCacheMode(WebSettings.LOAD_NO_CACHE);
        web.setWebViewClient(new Client());
        setContentView(web);

        final String dataDir = getFilesDir().getAbsolutePath();
        final String tz = TimeZone.getDefault().getID();
        new Thread(() -> {
            final String result = Native.start(dataDir, tz);
            main.post(() -> {
                if (result.startsWith("error")) {
                    showError(result);
                } else {
                    home = result;
                    web.loadUrl(home);
                }
            });
        }, "dashboard-start").start();
    }

    private void showError(String message) {
        TextView t = new TextView(this);
        t.setText("The dashboard could not start.\n\n" + message);
        t.setTextColor(Color.BLACK);
        t.setBackgroundColor(Color.WHITE);
        t.setTextSize(20);
        t.setPadding(48, 48, 48, 48);
        t.setGravity(Gravity.CENTER_VERTICAL);
        setContentView(t);
    }

    private final class Client extends WebViewClient {
        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
            Uri u = req.getUrl();
            // Stay inside the app for our own pages; ignore anything else.
            return !"127.0.0.1".equals(u.getHost()) && !"localhost".equals(u.getHost());
        }

        @Override
        public void onReceivedError(WebView view, WebResourceRequest req, WebResourceError err) {
            if (req.isForMainFrame() && home != null) {
                // Server not up yet, or restarting: try again shortly.
                main.postDelayed(() -> view.loadUrl(home), RETRY_MS);
            }
        }
    }

    @Override
    @SuppressWarnings("deprecation") // OnBackPressedDispatcher needs AndroidX; this is a plain Activity
    public void onBackPressed() {
        if (web.canGoBack()) {
            web.goBack();
        } else if (home != null && !home.equals(web.getUrl())) {
            web.loadUrl(home);
        }
        // On the dashboard itself, Back does nothing: it's a wall display.
    }

    @Override
    protected void onResume() {
        super.onResume();
        web.onResume();
        if (home != null) {
            web.reload(); // redraw fresh after the screen was off or the app hidden
        }
        hideSystemUi();
    }

    @Override
    protected void onPause() {
        web.onPause();
        super.onPause();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) hideSystemUi();
    }

    @SuppressWarnings("deprecation") // the non-deprecated API needs Android 11; this targets 9
    private void hideSystemUi() {
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                        | View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                        | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
    }
}
