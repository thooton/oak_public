package io.github.thooton.oak;

import android.content.Context;
import android.os.Build;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowInsets;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/**
 * What the keyboard types into. egui draws the text field, so this is an unseen view that takes the
 * keyboard's words and passes them on: composing text, commits (with autocorrect), deletions.
 *
 * It keeps the text typed since the field was entered or its cursor was moved, not what was there
 * before: enough for the keyboard's suggestions and capitals.
 */
final class InputView extends View {
    private boolean lines = true, secret;
    private Typing typing;

    InputView(Context c) {
        super(c);
        setFocusable(true);
        setFocusableInTouchMode(true);
    }

    private InputMethodManager manager() {
        return (InputMethodManager) getContext().getSystemService(Context.INPUT_METHOD_SERVICE);
    }

    void show(boolean lines, boolean secret) {
        boolean other = this.lines != lines || this.secret != secret || typing == null;
        this.lines = lines;
        this.secret = secret;
        requestFocus();
        if (other) restart();
        if (Build.VERSION.SDK_INT >= 30 && getWindowInsetsController() != null) {
            getWindowInsetsController().show(WindowInsets.Type.ime());
        }
        manager().showSoftInput(this, 0);
    }

    void hide() {
        manager().hideSoftInputFromWindow(getWindowToken(), 0);
        typing = null;
    }

    /** Another field, or the cursor moved: what was typed before is no longer before the cursor. */
    void restart() {
        typing = null;
        manager().restartInput(this);
    }

    @Override
    public boolean onCheckIsTextEditor() {
        return true;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo info) {
        if (secret) {
            info.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD;
        } else {
            info.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
            if (lines) info.inputType |= InputType.TYPE_TEXT_FLAG_MULTI_LINE;
        }
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN | (lines ? EditorInfo.IME_ACTION_NONE : EditorInfo.IME_ACTION_DONE);
        typing = new Typing();
        info.initialSelStart = info.initialSelEnd = 0;
        info.initialCapsMode = typing.getCursorCapsMode(info.inputType);
        return typing;
    }

    private final class Typing extends BaseInputConnection {
        Typing() {
            super(InputView.this, true);
        }

        private void send(String kind, CharSequence text, int a, int b) {
            OakActivity.event(kind, text.toString(), a, b);
        }

        /** Tells the keyboard where the cursor is, or its suggestions stop following. */
        private void tell() {
            Editable e = getEditable();
            manager().updateSelection(InputView.this, Selection.getSelectionStart(e), Selection.getSelectionEnd(e), getComposingSpanStart(e), getComposingSpanEnd(e));
        }

        @Override
        public boolean setComposingText(CharSequence text, int cursor) {
            boolean ok = super.setComposingText(text, cursor);
            send("preedit", text, 0, 0);
            tell();
            return ok;
        }

        @Override
        public boolean commitText(CharSequence text, int cursor) {
            boolean ok = super.commitText(text, cursor);
            if (text.toString().equals("\n")) {
                send("newline", "", 0, 0);
            } else {
                send("commit", text, 0, 0);
            }
            tell();
            return ok;
        }

        @Override
        public boolean finishComposingText() {
            Editable e = getEditable();
            int a = getComposingSpanStart(e), b = getComposingSpanEnd(e);
            if (a >= 0 && b > a) send("commit", e.subSequence(a, b), 0, 0);
            boolean ok = super.finishComposingText();
            tell();
            return ok;
        }

        /** A word already typed is taken up again (a backspace into it): it is composed anew. */
        @Override
        public boolean setComposingRegion(int start, int end) {
            Editable e = getEditable();
            int a = Math.max(0, Math.min(start, end)), b = Math.min(e.length(), Math.max(start, end));
            int had = getComposingSpanStart(e);
            if (had >= 0 && had == a && getComposingSpanEnd(e) == b) return true;
            // (Only right before the cursor: egui composes nowhere else.)
            if (b <= a || had >= 0 || Selection.getSelectionEnd(e) != b) return false;
            CharSequence word = e.subSequence(a, b);
            send("delete", "", Character.codePointCount(word, 0, word.length()), 0);
            send("preedit", word, 0, 0);
            return super.setComposingRegion(a, b);
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            Editable e = getEditable();
            int at = Selection.getSelectionStart(e);
            // (`before` counts UTF-16 units; more than is known here are characters from before.)
            int known = Math.min(before, Math.max(at, 0));
            int chars = Character.codePointCount(e, at - known, at) + before - known;
            boolean ok = super.deleteSurroundingText(before, after);
            send("delete", "", chars, after);
            tell();
            return ok;
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            boolean ok = super.deleteSurroundingTextInCodePoints(before, after);
            send("delete", "", before, after);
            tell();
            return ok;
        }

        @Override
        public boolean sendKeyEvent(KeyEvent k) {
            if (k.getAction() != KeyEvent.ACTION_DOWN) return true;
            switch (k.getKeyCode()) {
                case KeyEvent.KEYCODE_DEL: {
                    // (As a key, so that it deletes what is selected.)
                    Editable e = getEditable();
                    int at = Selection.getSelectionStart(e);
                    if (at > 0) e.delete(Character.offsetByCodePoints(e, at, -1), at);
                    send("key", "backspace", 0, 0);
                    tell();
                    return true;
                }
                case KeyEvent.KEYCODE_ENTER:
                case KeyEvent.KEYCODE_NUMPAD_ENTER:
                    send(lines ? "newline" : "key", lines ? "" : "enter", 0, 0);
                    return true;
                case KeyEvent.KEYCODE_FORWARD_DEL:
                    send("key", "delete", 0, 0);
                    return true;
                case KeyEvent.KEYCODE_TAB:
                    send("key", "tab", 0, 0);
                    return true;
                case KeyEvent.KEYCODE_DPAD_LEFT:
                    send("key", "left", 0, 0);
                    return true;
                case KeyEvent.KEYCODE_DPAD_RIGHT:
                    send("key", "right", 0, 0);
                    return true;
                case KeyEvent.KEYCODE_DPAD_UP:
                    send("key", "up", 0, 0);
                    return true;
                case KeyEvent.KEYCODE_DPAD_DOWN:
                    send("key", "down", 0, 0);
                    return true;
                default:
                    int c = k.getUnicodeChar();
                    if (c > 0) commitText(new String(Character.toChars(c)), 1);
                    return true;
            }
        }

        @Override
        public boolean performEditorAction(int action) {
            send("key", "enter", 0, 0);
            return true;
        }

        @Override
        public boolean performContextMenuAction(int id) {
            if (id == android.R.id.paste || id == android.R.id.pasteAsPlainText) send("edit", "paste", 0, 0);
            else if (id == android.R.id.copy) send("edit", "copy", 0, 0);
            else if (id == android.R.id.cut) send("edit", "cut", 0, 0);
            else if (id == android.R.id.selectAll) send("edit", "all", 0, 0);
            else return false;
            return true;
        }
    }
}
