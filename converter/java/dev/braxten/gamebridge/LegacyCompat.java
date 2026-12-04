package dev.braxten.gamebridge;

import android.app.Activity;
import android.app.Application;
import android.content.ComponentCallbacks;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.content.pm.ProviderInfo;
import android.content.res.Configuration;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.StrictMode;

/**
 * Restores an old game's original in-process targetSdkVersion when Game Bridge had to raise
 * the manifest's targetSdkVersion so modern Android would install it. Android runs providers
 * before Application.onCreate and the first Activity, so legacy framework checks in ContextImpl
 * (implicit service intents before API 21, MODE_WORLD_READABLE and file:// URIs before API 24)
 * keep behaving as the game expects. Also re-applies the lowered targetSdkVersion if Android
 * refreshes ApplicationInfo later (e.g. theme/overlay updates) and relaxes main-thread network
 * StrictMode when the original target was below API 11. The original SDK version is encoded
 * after the last dot in the provider's authority (<package>.gamebridge.compat.<sdk>).
 */
public final class LegacyCompat extends ContentProvider {
    private static boolean registered;

    @Override
    public void attachInfo(Context context, ProviderInfo info) {
        if (context != null && info != null && info.authority != null) {
            int dot = info.authority.lastIndexOf('.');
            if (dot >= 0 && dot + 1 < info.authority.length()) {
                try {
                    int original = Integer.parseInt(info.authority.substring(dot + 1));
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
