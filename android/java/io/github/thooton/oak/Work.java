package io.github.thooton.oak;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.os.IBinder;
import android.os.PowerManager;
import org.json.JSONObject;

/**
 * Keeps Oak running while its conversations work and the app isn't on the screen: Android stops
 * apps without a service in the foreground within minutes. Its notification says what is going on.
 */
public final class Work extends Service {
    private static final String WORK = "work", NEWS = "news";
    private static PowerManager.WakeLock awake;

    /** Keeps Oak running, saying `text`; "" lets Android have it again. */
    static synchronized void set(Context c, String text) {
        Intent i = new Intent(c, Work.class).putExtra("text", text);
        if (awake == null) {
            awake = ((PowerManager) c.getSystemService(Context.POWER_SERVICE)).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "oak:work");
            awake.setReferenceCounted(false);
        }
        if (text.isEmpty()) {
            awake.release();
            c.stopService(i);
            return;
        }
        awake.acquire();
        try {
            c.startForegroundService(i);
        } catch (IllegalStateException e) {
            // Android 12: not from the background. It started with the app on the screen, or not.
        }
    }

    private static NotificationManager manager(Context c) {
        NotificationManager m = (NotificationManager) c.getSystemService(Context.NOTIFICATION_SERVICE);
        m.createNotificationChannel(new NotificationChannel(WORK, "Working in the background", NotificationManager.IMPORTANCE_LOW));
        m.createNotificationChannel(new NotificationChannel(NEWS, "Messages from Oak", NotificationManager.IMPORTANCE_HIGH));
        return m;
    }

    private static Notification.Builder builder(Context c, String channel, String open) {
        Intent i = new Intent(c, OakActivity.class).setAction("open " + open).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
        if (!open.isEmpty()) i.putExtra("open", open);
        return new Notification.Builder(c, channel)
                .setSmallIcon(R.drawable.notify)
                .setContentIntent(PendingIntent.getActivity(c, 0, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
    }

    static void notify(Context c, JSONObject o) {
        String body = o.optString("body"), tag = o.optString("tag");
        manager(c).notify(tag.isEmpty() ? "oak-" + System.nanoTime() : tag, 2, builder(c, NEWS, o.optString("open"))
                .setContentTitle(o.optString("title", "Oak"))
                .setContentText(body)
                .setStyle(new Notification.BigTextStyle().bigText(body))
                .setAutoCancel(true)
                .build());
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        String text = i == null ? "" : i.getStringExtra("text");
        manager(this);
        startForeground(1, builder(this, WORK, "").setContentTitle("Oak").setContentText(text).setOngoing(true).build());
        // (Nothing to go on with when Android ended Oak: its conversations are offered for resuming.)
        if (i == null) stopSelf();
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent i) {
        return null;
    }
}
