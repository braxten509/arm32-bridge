/*
 * OfflineLifecycle: knows whether the converted game is open.
 *
 * Registered by `Offline.java` once offline mode is active, and asked by `GameBridgeOfflineProvider`
 * (`game_open`). Uses Android's `ActivityLifecycleCallbacks`.
 *
 * Main parts, in order: the count of live screens, registration, the open question, and the listener.
 */
package dev.braxten.gamebridge;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.os.Bundle;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/** Counts the game's live screens. */
public final class OfflineLifecycle {
    private static final AtomicBoolean REGISTERED = new AtomicBoolean(false);
    private static final AtomicInteger LIVE_ACTIVITIES = new AtomicInteger(0);

    /** Registers activity tracking once for the game's `Application` when offline mode is enabled. */
    public static void register(Context context) {
        if (context == null || !REGISTERED.compareAndSet(false, true)) {
            return;
        }
        Context applicationContext = context.getApplicationContext();
        if (!(applicationContext instanceof Application)) {
            REGISTERED.set(false);
            return;
        }
        ((Application) applicationContext).registerActivityLifecycleCallbacks(new ActivityWatcher());
    }

    /** Returns true while at least one game `Activity` is still alive in this process. */
    public static boolean isGameOpen() {
        return LIVE_ACTIVITIES.get() > 0;
    }

    private static final class ActivityWatcher implements Application.ActivityLifecycleCallbacks {
        @Override
        public void onActivityCreated(Activity activity, Bundle savedInstanceState) {
            LIVE_ACTIVITIES.incrementAndGet();
        }

        @Override
        public void onActivityStarted(Activity activity) {
        }

        @Override
        public void onActivityResumed(Activity activity) {
        }

        @Override
        public void onActivityPaused(Activity activity) {
        }

        @Override
        public void onActivityStopped(Activity activity) {
        }

        @Override
        public void onActivitySaveInstanceState(Activity activity, Bundle outState) {
        }

        @Override
        public void onActivityDestroyed(Activity activity) {
            if (LIVE_ACTIVITIES.decrementAndGet() < 0) {
                LIVE_ACTIVITIES.set(0);
            }
        }
    }

    private OfflineLifecycle() {
    }
}
