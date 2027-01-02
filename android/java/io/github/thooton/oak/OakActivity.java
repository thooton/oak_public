package io.github.thooton.oak;

import android.Manifest;
import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.webkit.MimeTypeMap;
import android.widget.FrameLayout;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.Arrays;
import org.json.JSONObject;

/**
 * Oak's window. Everything drawn in it is Oak's own egui (liboak.so, crates/oak-android); this
 * class is what only Java can do for it: the keyboard, the clipboard, file dialogs, other apps and
 * staying alive in the background. Rust asks through {@link #call} and hears through {@link #event}
 * (crates/oak-sys/src/android.rs).
 */
public final class OakActivity extends NativeActivity {
    static {
        // NativeActivity opens the library itself; this is for the native methods below.
        System.loadLibrary("oak");
    }

    /** What happened, for Rust: see `Event` in crates/oak-sys/src/android.rs. */
    static native void event(String kind, String text, int a, int b);

    /** The window is going for good: Oak saves and the process ends. */
    static native void closing();

    private static final int PICK = 1;

    private InputView input;
    private FileDialog dialog;
    /** The file dialog to open once the user has answered about the phone's storage. */
    private JSONObject after;
    private static final String STORAGE = Manifest.permission.WRITE_EXTERNAL_STORAGE;
    private static final int ASK_STORAGE = 7;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Window w = getWindow();
        // (NativeActivity's own onCreate sets another, which opens the keyboard at the start.)
        w.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN | WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        w.setStatusBarColor(Color.TRANSPARENT);
        w.setNavigationBarColor(Color.TRANSPARENT);
        View decor = w.getDecorView();
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams p = w.getAttributes();
            p.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            w.setAttributes(p);
        }
        if (Build.VERSION.SDK_INT >= 30) {
            w.setDecorFitsSystemWindows(false);
        } else {
            decor.setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
        decor.setOnApplyWindowInsetsListener((v, in) -> {
            insets(in);
            return in;
        });
        input = new InputView(this);
        addContentView(input, new FrameLayout.LayoutParams(1, 1));
        input.requestFocus();
        take(getIntent());
    }

    private void insets(WindowInsets in) {
        int l, t, r, b, ime;
        if (Build.VERSION.SDK_INT >= 30) {
            Insets bars = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            l = bars.left;
            t = bars.top;
            r = bars.right;
            b = bars.bottom;
            ime = in.getInsets(WindowInsets.Type.ime()).bottom;
        } else {
            l = in.getSystemWindowInsetLeft();
            t = in.getSystemWindowInsetTop();
            r = in.getSystemWindowInsetRight();
            b = in.getStableInsetBottom();
            ime = in.getSystemWindowInsetBottom();
            ime = ime > b ? ime : 0;
        }
        event("insets", l + " " + t + " " + r + " " + b, ime, 0);
    }

    @Override
    protected void onPause() {
        // Oak's thread waits for its file dialog, and Android waits for that thread as the app
        // leaves the screen: the dialog goes first.
        if (dialog != null) dialog.cancel();
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        event("resume", "", 0, 0);
    }

    @Override
    protected void onStop() {
        event("stop", "", 0, 0);
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        if (dialog != null) dialog.cancel();
        // (Doesn't return: NativeActivity would wait for a thread that doesn't end by itself.)
        closing();
        super.onDestroy();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        take(intent);
    }

    /** What other apps share with Oak, and a tap on one of its notifications. */
    private void take(Intent i) {
        if (i == null) return;
        String open = i.getStringExtra("open");
        if (open != null) event("open", open, 0, 0);
        if (!Intent.ACTION_SEND.equals(i.getAction()) && !Intent.ACTION_SEND_MULTIPLE.equals(i.getAction())) return;
        String text = i.getStringExtra(Intent.EXTRA_TEXT);
        if (text != null) event("shared", text, 0, 0);
        bring(i.getClipData(), null);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == PICK && result == RESULT_OK && data != null) bring(data.getClipData(), data.getData());
    }

    /** Copies what another app gave into Oak's cache: Oak (and its agents) read files by path. */
    private void bring(ClipData clip, Uri one) {
        new Thread(() -> {
            int n = clip == null ? 0 : clip.getItemCount();
            for (int i = 0; i < n; i++) bring(clip.getItemAt(i).getUri());
            if (n == 0) bring(one);
        }).start();
    }

    private void bring(Uri uri) {
        if (uri == null) return;
        String name = null;
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) name = c.getString(0);
        } catch (RuntimeException e) {
            // (No name: one is made up below.)
        }
        if (name == null || name.isEmpty()) name = "file";
        // (A name from another app is not a path.)
        name = name.replace('/', '_').replace('\\', '_');
        if (name.startsWith(".")) name = "_" + name;
        if (name.indexOf('.') < 0) {
            String ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(getContentResolver().getType(uri));
            if (ext != null) name += "." + ext;
        }
        File dir = new File(getCacheDir(), "received/" + System.nanoTime());
        dir.mkdirs();
        File to = new File(dir, name);
        try (InputStream in = getContentResolver().openInputStream(uri); OutputStream out = new FileOutputStream(to)) {
            byte[] buf = new byte[1 << 16];
            for (int n; (n = in.read(buf)) > 0; ) out.write(buf, 0, n);
            event("file", to.getPath(), 0, 0);
        } catch (Exception e) {
            event("toast", "Couldn't read " + name + ": " + e.getMessage(), 0, 0);
        }
    }

    /**
     * What Rust asks for, from any of its threads. `arg` is plain text or JSON. Null for "no".
     */
    @SuppressWarnings("unused")
    String call(String what, String arg) throws Exception {
        switch (what) {
            case "keyboard": {
                JSONObject o = new JSONObject(arg);
                runOnUiThread(() -> input.show(o.optBoolean("lines"), o.optBoolean("secret")));
                return null;
            }
            case "no-keyboard":
                runOnUiThread(input::hide);
                return null;
            case "restart-input":
                runOnUiThread(input::restart);
                return null;
            case "copy":
                clipboard().setPrimaryClip(ClipData.newPlainText("Oak", arg));
                return null;
            case "paste": {
                ClipData c = clipboard().getPrimaryClip();
                if (c == null || c.getItemCount() == 0) return null;
                Uri uri = c.getItemAt(0).getUri();
                if (uri != null && "content".equals(uri.getScheme())) {
                    bring(c, null);
                    return null;
                }
                CharSequence text = c.getItemAt(0).coerceToText(this);
                return text == null ? null : text.toString();
            }
            case "view":
                return view(arg) ? "" : null;
            case "pick": {
                JSONObject o = new JSONObject(arg);
                if (storage(o)) return null;
                FileDialog d = new FileDialog(this, o);
                runOnUiThread(() -> {
                    if (isFinishing()) {
                        d.cancel();
                        return;
                    }
                    dialog = d;
                    d.show();
                });
                String got = d.await();
                dialog = null;
                return got;
            }
            case "folder":
                runOnUiThread(() -> {
                    try {
                        new FileDialog(this, new JSONObject().put("mode", "look").put("dir", arg)).show();
                    } catch (org.json.JSONException e) {
                        throw new RuntimeException(e);
                    }
                });
                return null;
            case "work":
                Work.set(this, arg);
                return null;
            case "notify":
                Work.notify(this, new JSONObject(arg));
                return null;
            case "restart":
                startActivity(Intent.makeRestartActivityTask(getComponentName()));
                Runtime.getRuntime().exit(0);
                return null;
            case "leave":
                runOnUiThread(() -> moveTaskToBack(true));
                return null;
            case "fatal": {
                // Shown until read: the app ends once Rust's thread returns.
                java.util.concurrent.CountDownLatch read = new java.util.concurrent.CountDownLatch(1);
                runOnUiThread(() -> new android.app.AlertDialog.Builder(this)
                        .setTitle("Oak couldn't open its window")
                        .setMessage(arg)
                        .setPositiveButton("Close", null)
                        .setOnDismissListener(d -> read.countDown())
                        .show());
                read.await();
                return null;
            }
            case "may":
                return may(arg) ? "" : null;
            case "has":
                return checkSelfPermission(arg) == PackageManager.PERMISSION_GRANTED ? "" : null;
            case "listen":
                runOnUiThread(() -> Ear.start(this, arg));
                return null;
            case "listen-stop":
                runOnUiThread(Ear::stop);
                return null;
            case "listen-cancel":
                runOnUiThread(Ear::cancel);
                return null;
            case "install": {
                // "" once the installer opens, else why not.
                String no = refused(arg);
                if (no != null) return no;
                startActivity(new Intent(Intent.ACTION_VIEW)
                        .setDataAndType(Files.uri(new File(arg)), "application/vnd.android.package-archive")
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK));
                return "";
            }
            default:
                throw new IllegalArgumentException(what);
        }
    }

    /** Why Android wouldn't install the APK at `path` over this app, if it wouldn't: it only says "App not installed". */
    @SuppressWarnings("deprecation")
    private String refused(String path) throws PackageManager.NameNotFoundException {
        PackageManager m = getPackageManager();
        PackageInfo with = m.getPackageArchiveInfo(path, PackageManager.GET_SIGNATURES);
        if (with == null || !getPackageName().equals(with.packageName)) return "The download isn't an Oak app that Android can read.";
        PackageInfo is = m.getPackageInfo(getPackageName(), PackageManager.GET_SIGNATURES);
        // (Without a signature it can name, the installer decides.)
        if (with.signatures == null || with.signatures.length == 0 || Arrays.equals(with.signatures, is.signatures)) return null;
        return "This Oak was signed with another key than the releases, so Android won't update it. Uninstall it, which deletes its conversations and logins, and install the release's APK.";
    }

    private ClipboardManager clipboard() {
        return (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
    }

    /** Whether Oak has the permission, asking for it when it doesn't (the answer is for next time). */
    boolean may(String permission) {
        if (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return true;
        runOnUiThread(() -> requestPermissions(new String[] {permission}, 0));
        return false;
    }

    /**
     * Asks for the phone's shared storage, once ever, before the first file dialog. The question
     * pauses the app, which would end the dialog (see onPause), so `o`'s is opened after it. True:
     * it was asked.
     */
    private boolean storage(JSONObject o) {
        android.content.SharedPreferences asked = getPreferences(MODE_PRIVATE);
        if (checkSelfPermission(STORAGE) == PackageManager.PERMISSION_GRANTED || asked.getBoolean("storage", false)) return false;
        asked.edit().putBoolean("storage", true).apply();
        runOnUiThread(() -> {
            after = o;
            requestPermissions(new String[] {STORAGE}, ASK_STORAGE);
        });
        return true;
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] names, int[] given) {
        super.onRequestPermissionsResult(request, names, given);
        JSONObject o = after;
        if (request != ASK_STORAGE || o == null) return;
        after = null;
        // What is attached can come later, as if dropped on the window; the other dialogs' callers
        // have gone on without an answer.
        if (o.optString("mode").equals("files")) new FileDialog(this, o).bring().show();
        else android.widget.Toast.makeText(this, "Now choose again", android.widget.Toast.LENGTH_SHORT).show();
    }

    /** A web address, or a file by its path, in the app that opens it. */
    private boolean view(String what) {
        Intent i = new Intent(Intent.ACTION_VIEW).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (what.startsWith("/")) {
            File f = new File(what);
            i.setDataAndType(Files.uri(f), Files.type(f)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        } else {
            i.setData(Uri.parse(what));
        }
        try {
            startActivity(i);
            return true;
        } catch (RuntimeException e) {
            event("toast", "No app opens this", 0, 0);
            return false;
        }
    }

    /** The system's own picker: photos, and what other apps have. What it gives comes as "file". */
    void pickElsewhere() {
        try {
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), PICK);
        } catch (RuntimeException e) {
            event("toast", "This phone has no file picker", 0, 0);
        }
    }
}
