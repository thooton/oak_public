package io.github.thooton.oak;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import java.util.List;

/**
 * The phone's own speech recognizer, for Oak's microphone button. It stops at each pause, so it is
 * started again until Oak says to stop. Used on the UI thread only.
 */
final class Ear implements RecognitionListener {
    // What `event("speech", text, code, level)` says: see `Event::Speech`.
    private static final int SAYING = 0, SAID = 1, LEVEL = 2, END = 3, FAILED = 4;

    private static Ear now;

    private final Intent how;
    private final SpeechRecognizer by;
    private boolean stop;

    private Ear(Activity act, String language) {
        by = SpeechRecognizer.createSpeechRecognizer(act);
        by.setRecognitionListener(this);
        how = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true);
        if (!language.isEmpty()) how.putExtra(RecognizerIntent.EXTRA_LANGUAGE, language);
    }

    static void start(Activity act, String language) {
        cancel();
        if (!SpeechRecognizer.isRecognitionAvailable(act)) {
            OakActivity.event("speech", "This phone has no speech recognizer", FAILED, 0);
            return;
        }
        now = new Ear(act, language);
        now.by.startListening(now.how);
    }

    /** The last words still come. */
    static void stop() {
        if (now == null) return;
        now.stop = true;
        now.by.stopListening();
    }

    static void cancel() {
        if (now == null) return;
        now.by.destroy();
        now = null;
    }

    private void end(int code, String why) {
        if (now != this) return;
        cancel();
        OakActivity.event("speech", why, code, 0);
    }

    private void again() {
        if (now != this) return;
        if (stop) end(END, "");
        else by.startListening(how);
    }

    private static String words(Bundle b) {
        List<String> all = b.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
        return all == null || all.isEmpty() ? "" : all.get(0);
    }

    @Override
    public void onPartialResults(Bundle b) {
        if (now == this && !words(b).isEmpty()) OakActivity.event("speech", words(b), SAYING, 0);
    }

    @Override
    public void onResults(Bundle b) {
        if (now != this) return;
        OakActivity.event("speech", words(b), SAID, 0);
        again();
    }

    @Override
    public void onError(int code) {
        switch (code) {
            case SpeechRecognizer.ERROR_NO_MATCH:
            case SpeechRecognizer.ERROR_SPEECH_TIMEOUT:
                again();
                break;
            case SpeechRecognizer.ERROR_NETWORK:
            case SpeechRecognizer.ERROR_NETWORK_TIMEOUT:
                end(FAILED, "The phone's speech recognizer needs the internet for this language");
                break;
            case SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS:
                end(FAILED, "The phone's speech recognizer may not use the microphone");
                break;
            default:
                end(FAILED, "The phone's speech recognizer stopped (error " + code + ")");
        }
    }

    @Override
    public void onRmsChanged(float db) {
        // (About -2 to 10.)
        if (now == this) OakActivity.event("speech", "", LEVEL, (int) (Math.max(0, Math.min(1, (db + 2) / 12)) * 1000));
    }

    @Override
    public void onReadyForSpeech(Bundle b) {}

    @Override
    public void onBeginningOfSpeech() {}

    @Override
    public void onBufferReceived(byte[] b) {}

    @Override
    public void onEndOfSpeech() {}

    @Override
    public void onEvent(int type, Bundle b) {}
}
