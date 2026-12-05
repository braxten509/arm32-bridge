/*
 * LegacyCompat: the startup and runtime compatibility helper Game Bridge adds to converted games.
 *
 * The converter (converter/src/rewrite.rs and raise_target.rs) adds this class to the game's manifest as a
 * content provider and packs it as the next classesN.dex (assets/compat.dex, built by tools/build-compat-dex.sh).
 * Android runs content providers before Application.onCreate and the first Activity, so the game starts with the
 * fixes already in place. It uses only Android's own public framework classes.
 *
 * Main parts, in order: the provider start-up (attachInfo and onCreate), targetSdkVersion lowering and re-apply
 * hooks, Gameloft OBB name seeding, Android 8/12/14 runtime shims (Notification channels, PendingIntent flags,
 * BroadcastReceiver export flags), and the empty ContentProvider methods.
 */
package dev.braxten.gamebridge;

import android.app.Activity;
import android.app.AlarmManager;
import android.app.Application;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.ComponentCallbacks;
import android.content.ComponentName;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.pm.ApplicationInfo;
import android.content.pm.ProviderInfo;
import android.content.res.Configuration;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.StrictMode;
import android.system.Os;

import java.io.File;

/**
 * Startup and runtime compatibility helper injected by Game Bridge into converted games.
 *
 * Android runs content providers before Application.onCreate and the first Activity.
 *
 * Authority format: `<package>.gamebridge.compat.<sdk>[.obb]`
 * - `<sdk>` > 0: restores the game's original in-process ApplicationInfo.targetSdkVersion and
 *   relaxes legacy StrictMode policies when needed.
 * - `.obb` suffix: seeds Gameloft `ExpansionPrefs` from local OBB files on fresh installs.
 * - Static runtime shims keep legacy PendingIntent, BroadcastReceiver, and Notification calls
 *   working when the manifest targetSdkVersion is raised to Android 8, 12, or 14+.
 */
public final class LegacyCompat extends ContentProvider {
    private static final String AUTHORITY_MARKER = ".gamebridge.compat.";
    private static final String DEFAULT_CHANNEL_ID = "gamebridge_default";
    private static final String DEFAULT_CHANNEL_NAME = "Game Notifications";
    private static final int PENDING_INTENT_FLAG_IMMUTABLE = 0x04000000;
    private static final int PENDING_INTENT_FLAG_MUTABLE = 0x02000000;
    private static final int CONTEXT_RECEIVER_EXPORTED = 0x00000002;
    private static final int CONTEXT_RECEIVER_NOT_EXPORTED = 0x00000004;
    private static boolean registered;
    private static volatile Context applicationContext;
    private boolean seedExpansionObb;

    @Override
    public void attachInfo(Context context, ProviderInfo info) {
        if (context != null) {
            Context resolved = context.getApplicationContext();
            applicationContext = resolved != null ? resolved : context;
            exportExternalFilesDir(applicationContext);
        }
        if (context != null && info != null && info.authority != null) {
            int marker = info.authority.lastIndexOf(AUTHORITY_MARKER);
            if (marker >= 0) {
                String tail = info.authority.substring(marker + AUTHORITY_MARKER.length());
                boolean obb = tail.endsWith(".obb");
                String sdkText = obb ? tail.substring(0, tail.length() - 4) : tail;
                this.seedExpansionObb = obb;
                try {
                    int original = Integer.parseInt(sdkText);
                    if (original > 0) {
                        lowerTarget(context.getApplicationInfo(), original);
                        Context appContext = context.getApplicationContext();
                        if (appContext != null) {
                            lowerTarget(appContext.getApplicationInfo(), original);
                        }
                        if (original < 24) {
                            StrictMode.setVmPolicy(StrictMode.VmPolicy.LAX);
                        }
                        if (original < 11) {
                            StrictMode.setThreadPolicy(StrictMode.ThreadPolicy.LAX);
                            new Handler(Looper.getMainLooper()).postAtFrontOfQueue(new Runnable() {
                                @Override
                                public void run() {
                                    StrictMode.setThreadPolicy(StrictMode.ThreadPolicy.LAX);
                                }
                            });
                        }
                        Application app = (appContext instanceof Application)
                                ? (Application) appContext
                                : (context instanceof Application ? (Application) context : null);
                        if (app != null && !registered) {
                            registered = true;
                            Reapplier reapplier = new Reapplier(app, original);
                            app.registerActivityLifecycleCallbacks(reapplier);
                            app.registerComponentCallbacks(reapplier);
                        }
                    }
                } catch (NumberFormatException ignored) {
                }
            }
        }
        super.attachInfo(context, info);
    }

    private static void lowerTarget(ApplicationInfo app, int original) {
        if (app != null && original < app.targetSdkVersion) {
            app.targetSdkVersion = original;
        }
    }

    private static int patchPendingIntentFlags(int flags) {
        if (Build.VERSION.SDK_INT >= 31
                && (flags & (PENDING_INTENT_FLAG_IMMUTABLE | PENDING_INTENT_FLAG_MUTABLE)) == 0) {
            return flags | PENDING_INTENT_FLAG_IMMUTABLE;
        }
        return flags;
    }

    /** Wraps PendingIntent.getActivity(Context, int, Intent, int) with Android 12+ mutability flags. */
    public static PendingIntent getActivity(Context context, int requestCode, Intent intent, int flags) {
        return PendingIntent.getActivity(context, requestCode, intent, patchPendingIntentFlags(flags));
    }

    /** Wraps PendingIntent.getActivity(Context, int, Intent, int, Bundle) with Android 12+ mutability flags. */
    public static PendingIntent getActivity(
            Context context, int requestCode, Intent intent, int flags, Bundle options) {
        return PendingIntent.getActivity(context, requestCode, intent, patchPendingIntentFlags(flags), options);
    }

    /** Wraps PendingIntent.getActivities(Context, int, Intent[], int) with Android 12+ mutability flags. */
    public static PendingIntent getActivities(Context context, int requestCode, Intent[] intents, int flags) {
        return PendingIntent.getActivities(context, requestCode, intents, patchPendingIntentFlags(flags));
    }

    /** Wraps PendingIntent.getActivities(Context, int, Intent[], int, Bundle) with Android 12+ mutability flags. */
    public static PendingIntent getActivities(
            Context context, int requestCode, Intent[] intents, int flags, Bundle options) {
        return PendingIntent.getActivities(context, requestCode, intents, patchPendingIntentFlags(flags), options);
    }

    /** Wraps PendingIntent.getBroadcast(Context, int, Intent, int) with Android 12+ mutability flags. */
    public static PendingIntent getBroadcast(Context context, int requestCode, Intent intent, int flags) {
        return PendingIntent.getBroadcast(context, requestCode, intent, patchPendingIntentFlags(flags));
    }

    /** Wraps PendingIntent.getService(Context, int, Intent, int) with Android 12+ mutability flags. */
    public static PendingIntent getService(Context context, int requestCode, Intent intent, int flags) {
        return PendingIntent.getService(context, requestCode, intent, patchPendingIntentFlags(flags));
    }

    /** Wraps PendingIntent.getForegroundService(Context, int, Intent, int) with Android 12+ mutability flags. */
    public static PendingIntent getForegroundService(Context context, int requestCode, Intent intent, int flags) {
        int patched = patchPendingIntentFlags(flags);
        if (Build.VERSION.SDK_INT >= 26) {
            return PendingIntent.getForegroundService(context, requestCode, intent, patched);
        }
        return PendingIntent.getService(context, requestCode, intent, patched);
    }

    private static int patchReceiverFlags(int flags) {
        if ((flags & (CONTEXT_RECEIVER_EXPORTED | CONTEXT_RECEIVER_NOT_EXPORTED)) == 0) {
            return flags | CONTEXT_RECEIVER_EXPORTED;
        }
        return flags;
    }

    /** Wraps 2-arg Context.registerReceiver with RECEIVER_EXPORTED on Android 13/14+. */
    public static Intent registerReceiver(Context context, BroadcastReceiver receiver, IntentFilter filter) {
        if (context == null) {
            return null;
        }
        if (Build.VERSION.SDK_INT >= 33 && receiver != null && filter != null) {
            return context.registerReceiver(receiver, filter, CONTEXT_RECEIVER_EXPORTED);
        }
        return context.registerReceiver(receiver, filter);
    }

    /** Wraps 3-arg Context.registerReceiver to ensure an export flag is set on Android 13/14+. */
    public static Intent registerReceiver(
            Context context, BroadcastReceiver receiver, IntentFilter filter, int flags) {
        if (context == null) {
            return null;
        }
        if (Build.VERSION.SDK_INT >= 33 && receiver != null && filter != null) {
            return context.registerReceiver(receiver, filter, patchReceiverFlags(flags));
        }
        if (Build.VERSION.SDK_INT >= 26) {
            return context.registerReceiver(receiver, filter, flags);
        }
        return context.registerReceiver(receiver, filter);
    }

    /** Wraps 4-arg Context.registerReceiver with RECEIVER_EXPORTED on Android 13/14+. */
    public static Intent registerReceiver(
            Context context,
            BroadcastReceiver receiver,
            IntentFilter filter,
            String broadcastPermission,
            Handler scheduler) {
        if (context == null) {
            return null;
        }
        if (Build.VERSION.SDK_INT >= 33 && receiver != null && filter != null) {
            return context.registerReceiver(
                    receiver, filter, broadcastPermission, scheduler, CONTEXT_RECEIVER_EXPORTED);
        }
        return context.registerReceiver(receiver, filter, broadcastPermission, scheduler);
    }

    /** Wraps 5-arg Context.registerReceiver to ensure an export flag is set on Android 13/14+. */
    public static Intent registerReceiver(
            Context context,
            BroadcastReceiver receiver,
            IntentFilter filter,
            String broadcastPermission,
            Handler scheduler,
            int flags) {
        if (context == null) {
            return null;
        }
        if (Build.VERSION.SDK_INT >= 33 && receiver != null && filter != null) {
            return context.registerReceiver(
                    receiver, filter, broadcastPermission, scheduler, patchReceiverFlags(flags));
        }
        if (Build.VERSION.SDK_INT >= 26) {
            return context.registerReceiver(receiver, filter, broadcastPermission, scheduler, flags);
        }
        return context.registerReceiver(receiver, filter, broadcastPermission, scheduler);
    }

    /** Ensures Android 8+ Notification.Builder.build() results carry a registered channel ID. */
    public static Notification buildNotification(Notification.Builder builder) {
        if (builder == null) {
            return null;
        }
        Notification notification = builder.build();
        return attachChannelToBuiltNotification(builder, notification);
    }

    /** Ensures Android 8+ Notification.Builder.getNotification() results carry a registered channel ID. */
    @SuppressWarnings("deprecation")
    public static Notification getNotification(Notification.Builder builder) {
        if (builder == null) {
            return null;
        }
        Notification notification = builder.getNotification();
        return attachChannelToBuiltNotification(builder, notification);
    }

    private static Notification attachChannelToBuiltNotification(
            Notification.Builder builder, Notification notification) {
        if (Build.VERSION.SDK_INT >= 26 && notification != null) {
            String channelId = notification.getChannelId();
            if (channelId == null || channelId.isEmpty()) {
                ensureDefaultChannel(applicationContext);
                if (builder.getClass() == Notification.Builder.class) {
                    builder.setChannelId(DEFAULT_CHANNEL_ID);
                    return builder.build();
                }
                Context context = applicationContext;
                if (context != null) {
                    try {
                        Notification.Builder recovered = Notification.Builder.recoverBuilder(context, notification);
                        recovered.setChannelId(DEFAULT_CHANNEL_ID);
                        return recovered.build();
                    } catch (Throwable ignored) {
                    }
                }
            }
        }
        return notification;
    }

    /** Wraps NotificationManager.notify(int, Notification) and ensures the default channel exists. */
    public static void notify(NotificationManager manager, int identifier, Notification notification) {
        if (manager == null) {
            return;
        }
        manager.notify(identifier, ensureNotificationChannel(manager, notification));
    }

    /** Wraps NotificationManager.notify(String, int, Notification) and ensures the default channel exists. */
    public static void notify(NotificationManager manager, String tag, int identifier, Notification notification) {
        if (manager == null) {
            return;
        }
        manager.notify(tag, identifier, ensureNotificationChannel(manager, notification));
    }

    private static Notification ensureNotificationChannel(NotificationManager manager, Notification notification) {
        if (Build.VERSION.SDK_INT < 26 || notification == null) {
            return notification;
        }
        String channelId = notification.getChannelId();
        if (channelId == null || channelId.isEmpty()) {
            ensureDefaultChannel(manager);
            Context context = applicationContext;
            if (context != null) {
                try {
                    Notification.Builder recovered = Notification.Builder.recoverBuilder(context, notification);
                    recovered.setChannelId(DEFAULT_CHANNEL_ID);
                    return recovered.build();
                } catch (Throwable ignored) {
                }
            }
        } else if (DEFAULT_CHANNEL_ID.equals(channelId)) {
            ensureDefaultChannel(manager);
        }
        return notification;
    }

    private static void exportExternalFilesDir(Context context) {
        if (context == null || Build.VERSION.SDK_INT < 21) {
            return;
        }
        try {
            File external = context.getExternalFilesDir(null);
            if (external != null) {
                Os.setenv("GAMEBRIDGE_EXTERNAL_FILES_DIR", external.getAbsolutePath(), false);
            }
        } catch (Throwable ignored) {
        }
    }

    /** Wraps Activity.setRequestedOrientation(int) to ignore Android 8+ translucent activity restrictions. */
    public static void setRequestedOrientation(Activity activity, int orientation) {
        if (activity == null) {
            return;
        }
        try {
            activity.setRequestedOrientation(orientation);
        } catch (IllegalStateException ignored) {
        }
    }

    /** Wraps Context.startService(Intent) to return null instead of crashing on Android 8+ background limits. */
    public static ComponentName startService(Context context, Intent service) {
        if (context == null) {
            return null;
        }
        try {
            return context.startService(service);
        } catch (IllegalStateException ignored) {
            return null;
        }
    }

    /** Wraps Build.getSerial() to return Build.UNKNOWN instead of throwing SecurityException on Android 9+. */
    public static String getSerial() {
        if (Build.VERSION.SDK_INT >= 26) {
            try {
                return Build.getSerial();
            } catch (SecurityException ignored) {
                return Build.UNKNOWN;
            }
        }
        return Build.UNKNOWN;
    }

    /** Wraps AlarmManager.setExact to fall back to AlarmManager.set when SCHEDULE_EXACT_ALARM is denied. */
    public static void setExact(AlarmManager manager, int type, long triggerAtMillis, PendingIntent operation) {
        if (manager == null) {
            return;
        }
        try {
            manager.setExact(type, triggerAtMillis, operation);
        } catch (SecurityException ignored) {
            manager.set(type, triggerAtMillis, operation);
        }
    }

    /** Wraps AlarmManager.setExact listener overload to fall back when SCHEDULE_EXACT_ALARM is denied. */
    public static void setExact(
            AlarmManager manager,
            int type,
            long triggerAtMillis,
            String tag,
            AlarmManager.OnAlarmListener listener,
            Handler targetHandler) {
        if (manager == null || Build.VERSION.SDK_INT < 24) {
            return;
        }
        try {
            manager.setExact(type, triggerAtMillis, tag, listener, targetHandler);
        } catch (SecurityException ignored) {
            manager.set(type, triggerAtMillis, tag, listener, targetHandler);
        }
    }

    /** Wraps AlarmManager.setExactAndAllowWhileIdle to fall back when SCHEDULE_EXACT_ALARM is denied. */
    public static void setExactAndAllowWhileIdle(
            AlarmManager manager, int type, long triggerAtMillis, PendingIntent operation) {
        if (manager == null) {
            return;
        }
        if (Build.VERSION.SDK_INT >= 23) {
            try {
                manager.setExactAndAllowWhileIdle(type, triggerAtMillis, operation);
                return;
            } catch (SecurityException ignored) {
                manager.setAndAllowWhileIdle(type, triggerAtMillis, operation);
                return;
            }
        }
        manager.set(type, triggerAtMillis, operation);
    }

    private static void ensureDefaultChannel(Context context) {
        if (Build.VERSION.SDK_INT < 26 || context == null) {
            return;
        }
        try {
            Object service = context.getSystemService(Context.NOTIFICATION_SERVICE);
            if (service instanceof NotificationManager) {
                ensureDefaultChannel((NotificationManager) service);
            }
        } catch (Throwable ignored) {
        }
    }

    private static void ensureDefaultChannel(NotificationManager manager) {
        if (Build.VERSION.SDK_INT < 26 || manager == null) {
            return;
        }
        try {
            if (manager.getNotificationChannel(DEFAULT_CHANNEL_ID) == null) {
                NotificationChannel channel = new NotificationChannel(
                        DEFAULT_CHANNEL_ID, DEFAULT_CHANNEL_NAME, NotificationManager.IMPORTANCE_DEFAULT);
                manager.createNotificationChannel(channel);
            }
        } catch (Throwable ignored) {
        }
    }

    private static void seedExpansionPrefs(Context context) {
        if (context == null) {
            return;
        }
        try {
            File obbFolder = context.getObbDir();
            if (obbFolder == null || !obbFolder.isDirectory()) {
                return;
            }
            File[] files = obbFolder.listFiles();
            if (files == null || files.length == 0) {
                return;
            }
            String suffix = "." + context.getPackageName() + ".obb";
            String mainFile = latestObb(files, "main.", suffix);
            String patchFile = latestObb(files, "patch.", suffix);
            if (mainFile == null && patchFile == null) {
                return;
            }
            SharedPreferences prefs = context.getSharedPreferences("ExpansionPrefs", Context.MODE_PRIVATE);
            SharedPreferences.Editor edit = null;
            if (mainFile != null) {
                String current = prefs.getString("mainFileName", "");
                if (needsObbUpdate(obbFolder, current, mainFile, "main.", suffix)) {
                    edit = prefs.edit();
                    edit.putString("mainFileName", mainFile);
                }
            }
            if (patchFile != null) {
                String current = prefs.getString("patchFileName", "");
                if (needsObbUpdate(obbFolder, current, patchFile, "patch.", suffix)) {
                    if (edit == null) {
                        edit = prefs.edit();
                    }
                    edit.putString("patchFileName", patchFile);
                }
            }
            if (edit != null) {
                if (!prefs.contains("TimeStamp")) {
                    edit.putLong("TimeStamp", System.currentTimeMillis() / 1000L);
                }
                edit.commit();
            }
        } catch (Throwable ignored) {
        }
    }

    private static boolean needsObbUpdate(
            File obbFolder, String current, String latest, String prefix, String suffix) {
        if (current == null || current.isEmpty() || !new File(obbFolder, current).isFile()) {
            return true;
        }
        long currentVersion = obbVersion(current, prefix, suffix);
        long latestVersion = obbVersion(latest, prefix, suffix);
        return currentVersion >= 0 && latestVersion > currentVersion;
    }

    private static long obbVersion(String name, String prefix, String suffix) {
        if (name == null || !name.startsWith(prefix) || !name.endsWith(suffix)
                || name.length() <= prefix.length() + suffix.length()) {
            return -1;
        }
        String middle = name.substring(prefix.length(), name.length() - suffix.length());
        try {
            long version = Long.parseLong(middle);
            return version >= 0 ? version : -1;
        } catch (NumberFormatException ignored) {
            return -1;
        }
    }

    private static String latestObb(File[] files, String prefix, String suffix) {
        String best = null;
        long bestVersion = -1;
        for (File file : files) {
            if (file == null || !file.isFile()) {
                continue;
            }
            String name = file.getName();
            long version = obbVersion(name, prefix, suffix);
            if (version >= 0 && version >= bestVersion) {
                bestVersion = version;
                best = name;
            }
        }
        return best;
    }

    private static final class Reapplier implements Application.ActivityLifecycleCallbacks, ComponentCallbacks {
        private final Application app;
        private final int original;

        Reapplier(Application app, int original) {
            this.app = app;
            this.original = original;
        }

        private void reapply(Context context) {
            lowerTarget(app.getApplicationInfo(), original);
            if (context != null) {
                lowerTarget(context.getApplicationInfo(), original);
            }
        }

        @Override
        public void onActivityPreCreated(Activity activity, Bundle savedInstanceState) {
            reapply(activity);
        }

        @Override
        public void onActivityCreated(Activity activity, Bundle savedInstanceState) {
            reapply(activity);
        }

        @Override
        public void onActivityStarted(Activity activity) {
            reapply(activity);
        }

        @Override
        public void onActivityResumed(Activity activity) {
            reapply(activity);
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
        }

        @Override
        public void onConfigurationChanged(Configuration newConfig) {
            reapply(null);
        }

        @Override
        public void onLowMemory() {
        }
    }

    @Override
    public boolean onCreate() {
        Context context = getContext();
        if (context != null && applicationContext == null) {
            Context resolved = context.getApplicationContext();
            applicationContext = resolved != null ? resolved : context;
            exportExternalFilesDir(applicationContext);
        }
        if (seedExpansionObb) {
            seedExpansionPrefs(context);
        }
        return true;
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] arguments, String order) {
        return null;
    }

    @Override
    public String getType(Uri uri) {
        return null;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        return null;
    }

    @Override
    public int delete(Uri uri, String selection, String[] arguments) {
        return 0;
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] arguments) {
        return 0;
    }
}
