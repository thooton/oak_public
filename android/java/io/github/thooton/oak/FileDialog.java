package io.github.thooton.oak;

import android.app.AlertDialog;
import android.os.Environment;
import android.text.InputType;
import android.widget.ArrayAdapter;
import android.widget.EditText;
import android.widget.ListView;
import android.widget.Toast;
import java.io.File;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Oak's file dialogs: Oak and its agents work on files by their paths, which Android's own picker
 * doesn't give. A list of a folder in a dialog over the window, so that the window isn't paused and
 * Oak's thread can wait for the answer ({@link #await}) as it does on a desktop.
 */
final class FileDialog {
    /** "files", "file", "folder", "save", or "look" (at a folder, nothing picked). */
    private final String mode, name;
    private final List<String> only = new ArrayList<>();
    private final OakActivity act;
    private final BlockingQueue<String> answer = new ArrayBlockingQueue<>(1);
    private final List<File> places = new ArrayList<>(), shown = new ArrayList<>();
    private final ArrayList<String> labels = new ArrayList<>();
    private ArrayAdapter<String> rows;
    private AlertDialog dialog;
    /** Null: the places. */
    private File dir;
    /** Nobody waits: what is picked comes as if dropped on the window. */
    private boolean bring;

    FileDialog(OakActivity act, JSONObject o) {
        this.act = act;
        mode = o.optString("mode");
        name = o.optString("name");
        JSONArray e = o.optJSONArray("only");
        for (int i = 0; e != null && i < e.length(); i++) only.add(e.optString(i).toLowerCase());
        places.add(new File(act.getFilesDir(), "home"));
        places.add(Environment.getExternalStorageDirectory());
        File start = new File(o.optString("dir"));
        dir = start.isDirectory() ? start : null;
        // What is saved is for other apps too, which can't see into Oak's own folder.
        File downloads = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
        if (o.optString("mode").equals("save") && (dir == null || dir.equals(places.get(0))) && downloads.canWrite()) dir = downloads;
    }

    /** What was picked: a JSON list of paths. Null when the user picked nothing. */
    String await() throws InterruptedException {
        String got = answer.take();
        return got.isEmpty() ? null : got;
    }

    FileDialog bring() {
        bring = true;
        return this;
    }

    void cancel() {
        answer.offer("");
        if (dialog != null) act.runOnUiThread(dialog::dismiss);
    }

    private void give(File f) {
        if (bring) OakActivity.event("file", f.getPath(), 0, 0);
        answer.offer(new JSONArray(Arrays.asList(f.getPath())).toString());
        dialog.dismiss();
    }

    void show() {
        rows = new ArrayAdapter<>(act, android.R.layout.simple_list_item_1, labels);
        ListView list = new ListView(act);
        list.setAdapter(rows);
        list.setOnItemClickListener((p, v, i, id) -> tap(shown.get(i)));
        AlertDialog.Builder b = new AlertDialog.Builder(act).setTitle(" ").setView(list).setNegativeButton(mode.equals("look") ? "Close" : "Cancel", null);
        // (Their clicks are set below: these would close the dialog.)
        if (mode.equals("folder")) b.setPositiveButton("Use this folder", null).setNeutralButton("New folder", null);
        if (mode.equals("save")) b.setPositiveButton("Save here", null).setNeutralButton("New folder", null);
        if (files()) b.setNeutralButton("Photos and other apps", null);
        dialog = b.create();
        dialog.setOnDismissListener(d -> answer.offer(""));
        dialog.setOnKeyListener((d, key, e) -> {
            if (key != android.view.KeyEvent.KEYCODE_BACK || e.getAction() != android.view.KeyEvent.ACTION_UP || dir == null) return false;
            up();
            return true;
        });
        dialog.show();
        if (mode.equals("folder")) dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> give(dir));
        if (mode.equals("save")) dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> ask("Save as", name, n -> give(new File(dir, n))));
        if (!files() && !mode.equals("look")) dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener(v -> ask("New folder", "", n -> {
            File made = new File(dir, n);
            if (!made.mkdirs()) Toast.makeText(act, "Couldn't make the folder", Toast.LENGTH_SHORT).show();
            else go(made);
        }));
        if (files()) dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener(v -> {
            // What it gives arrives later, as if dropped on the window: Oak can't wait for it here.
            dialog.dismiss();
            act.pickElsewhere();
        });
        go(dir);
    }

    private interface Named {
        void take(String name);
    }

    private void ask(String title, String start, Named then) {
        EditText field = new EditText(act);
        field.setSingleLine();
        field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        field.setText(start);
        new AlertDialog.Builder(act).setTitle(title).setView(field).setNegativeButton("Cancel", null).setPositiveButton("OK", (d, w) -> {
            String n = field.getText().toString().trim();
            if (!n.isEmpty() && !n.contains("/")) then.take(n);
        }).show();
        field.requestFocus();
    }

    private boolean files() {
        return mode.equals("files") || mode.equals("file");
    }

    private boolean place(File f) {
        return places.contains(f);
    }

    private void up() {
        go(place(dir) ? null : dir.getParentFile());
    }

    private void tap(File f) {
        if (f == null) up();
        else if (f.isDirectory()) go(f);
        else if (mode.equals("look")) act.runOnUiThread(() -> {
            try {
                act.call("view", f.getPath());
            } catch (Exception e) {
                throw new RuntimeException(e);
            }
        });
        else if (files()) give(f);
    }

    private void go(File to) {
        dir = to;
        shown.clear();
        labels.clear();
        if (to == null) {
            dialog.setTitle("Files");
            shown.addAll(places);
            labels.addAll(Arrays.asList("Oak's own folder", "Phone storage"));
        } else {
            dialog.setTitle(place(to) ? (to == places.get(0) || to.equals(places.get(0)) ? "Oak's own folder" : "Phone storage") : to.getName());
            shown.add(null);
            labels.add("‹  Back");
            File[] all = to.listFiles();
            if (all == null) {
                Toast.makeText(act, "Oak can't read this folder. Allow it to use files in Android's settings.", Toast.LENGTH_LONG).show();
                all = new File[0];
            }
            Arrays.sort(all, (a, b) -> a.isDirectory() != b.isDirectory() ? (a.isDirectory() ? -1 : 1) : a.getName().compareToIgnoreCase(b.getName()));
            for (File f : all) {
                if (!f.isDirectory() && (mode.equals("folder") || !fits(f))) continue;
                shown.add(f);
                labels.add(f.isDirectory() ? f.getName() + "/" : f.getName());
            }
        }
        rows.notifyDataSetChanged();
        if (mode.equals("folder") || mode.equals("save")) {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(to != null);
            dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setEnabled(to != null);
        }
    }

    private boolean fits(File f) {
        if (only.isEmpty()) return true;
        String n = f.getName().toLowerCase();
        for (String e : only) if (e.equals("*") || n.endsWith("." + e)) return true;
        return false;
    }
}
