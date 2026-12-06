/*
 * OfflineLifecycle: tracks live game activities so closed Android games auto-switch to Offline Play.
 *
 * Registered by `Offline.java` once offline mode is active, and queried by `GameBridgeOfflineProvider`
 * (`game_open`) and `OfflineCrawler` (`onCrawlerFinished`). Uses Android's `ActivityLifecycleCallbacks`.
 *
 * Main parts, in order: constants and atomic state, registration and open-state queries, crawler-end
 * hook, delayed background auto-switch check, and the activity lifecycle listener.
 */
package dev.braxten.gamebridge;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Watches converted game activity lifecycles to switch finished games from Record to Offline Play.
 *
 * Waits a short settle delay after the last activity closes so splash-screen handoffs and screen
 * rotations are never mistaken for closing the game.
 */
public final class OfflineLifecycle {
    private static final long CLOSE_SETTLE_DELAY_MILLISECONDS = 3000L;

    private static final AtomicBoolean REGISTERED = new AtomicBoolean(false);
    private static final AtomicBoolean FIRST_LAUNCH_CHECKED = new AtomicBoolean(false);
    private static final AtomicInteger LIVE_ACTIVITIES = new AtomicInteger(0);
    private static final Handler MAIN_HANDLER = new Handler(Looper.getMainLooper());

    private static final Runnable CLOSE_CHECK_TASK = new Runnable() {
        @Override
        public void run() {
            if (isGameOpen() || !Offline.isRecording() || OfflineCrawler.isRunning()) {
                return;
            }
            Thread worker = new Thread(new Runnable() {
                @Override
                public void run() {
                    if (!isGameOpen() && Offline.isRecording() && !OfflineCrawler.isRunning()) {
                        Offline.tryAutoSwitchOffline(false);
                    }
                }
            }, "gb-offline-autoswitch");
            worker.setDaemon(true);
            worker.start();
        }
    };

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

    /** Triggered when the background catalog crawler stops; auto-switches if the game is already closed. */
    public static void onCrawlerFinished() {
        if (!isGameOpen() && Offline.isRecording()) {
            scheduleClosedCheck();
        }
    }

    private static void scheduleClosedCheck() {
        MAIN_HANDLER.removeCallbacks(CLOSE_CHECK_TASK);
        MAIN_HANDLER.postDelayed(CLOSE_CHECK_TASK, CLOSE_SETTLE_DELAY_MILLISECONDS);
    }

    private static final class ActivityWatcher implements Application.ActivityLifecycleCallbacks {
        @Override
        public void onActivityCreated(Activity activity, Bundle savedInstanceState) {
            MAIN_HANDLER.removeCallbacks(CLOSE_CHECK_TASK);
            int previousCount = LIVE_ACTIVITIES.getAndIncrement();
            if (previousCount == 0 && FIRST_LAUNCH_CHECKED.compareAndSet(false, true)) {
                if (Offline.isRecording() && !OfflineCrawler.isRunning()) {
                    Offline.tryAutoSwitchOffline(false);
                }
            }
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
            int remaining = LIVE_ACTIVITIES.decrementAndGet();
            if (remaining < 0) {
                LIVE_ACTIVITIES.set(0);
                remaining = 0;
            }
            if (remaining == 0 && !activity.isChangingConfigurations() && Offline.isRecording()) {
                scheduleClosedCheck();
            }
        }
    }

    private OfflineLifecycle() {
    }
}
