/*
 * LegacyCompat: the startup helper Game Bridge adds to old games it converted.
 *
 * The converter (converter/src/rewrite.rs and raise_target.rs) adds this class to the game's manifest as a
 * content provider and packs it as the next classesN.dex (assets/compat.dex, built by tools/build-compat-dex.sh).
 * Android runs content providers before Application.onCreate and the first Activity, so the game starts with the
 * fixes already in place. It uses only Android's own framework classes.
 *
 * Main parts, in order: the provider's start-up (attachInfo), the targetSdkVersion lowering and its re-apply
 * hooks, the Gameloft OBB name seeding, and the empty ContentProvider methods.
 */
package dev.braxten.gamebridge;

import android.app.Activity;
import android.app.Application;
import android.content.ComponentCallbacks;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.ApplicationInfo;
import android.content.pm.ProviderInfo;
import android.content.res.Configuration;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.StrictMode;

import java.io.File;

/**
 * Startup compatibility helper injected by Game Bridge into old games.
 *
 * Android runs content providers before Application.onCreate and the first Activity.
 *
 * Authority format: `<package>.gamebridge.compat.<sdk>[.obb]`
 * - `<sdk>` > 0: restores the game's original in-process ApplicationInfo.targetSdkVersion so
 *   legacy framework checks in ContextImpl (implicit service intents before API 21,
 *   MODE_WORLD_READABLE and file:// URIs before API 24) keep behaving as expected after raising
 *   the manifest targetSdkVersion for modern Android. Also re-applies on Activity lifecycle and
 *   configuration updates, and relaxes main-thread StrictMode when `<sdk>` < 11.
 * - `.obb` suffix: for games that read OBB filenames from Gameloft's `ExpansionPrefs`
 *   (`mainFileName`/`patchFileName`), seeds missing or stale entries from the app's own OBB
 *   folder so fresh installs and restores work without Google Play Licensing.
 */
public final class LegacyCompat extends ContentProvider {
    private static final String AUTHORITY_MARKER = ".gamebridge.compat.";
    private static boolean registered;
    private boolean seedExpansionObb;

    @Override
    public void attachInfo(Context context, ProviderInfo info) {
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

    private static void seedExpansionPrefs(Context context) {
        if (context == null) {
            return;
        }
        try {
            File obbDir = context.getObbDir();
            if (obbDir == null || !obbDir.isDirectory()) {
                return;
            }
            File[] files = obbDir.listFiles();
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
                if (needsObbUpdate(obbDir, current, mainFile, "main.", suffix)) {
                    edit = prefs.edit();
                    edit.putString("mainFileName", mainFile);
                }
            }
            if (patchFile != null) {
                String current = prefs.getString("patchFileName", "");
                if (needsObbUpdate(obbDir, current, patchFile, "patch.", suffix)) {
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

    private static boolean needsObbUpdate(File obbDir, String current, String latest, String prefix, String suffix) {
        if (current == null || current.isEmpty() || !new File(obbDir, current).isFile()) {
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
        if (seedExpansionObb) {
            seedExpansionPrefs(getContext());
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
