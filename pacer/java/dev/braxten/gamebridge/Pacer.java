/*
 * Pacer: the Java loader and window refresh-rate requester for Game Bridge's frame helper in 64-bit games.
 *
 * The converter (converter/src/rewrite.rs) adds this class to the game as the next classesN.dex (built by
 * tools/build-pacer-dex.sh) and lists it in the manifest as a content provider. It loads libgamebridge_pacer.so
 * (pacer/src) with System.loadLibrary, reads the per-game target refresh rate over JNI, and requests that rate
 * on resumed Activity windows and their SurfaceViews so Java GLSurfaceView games also reach 120 Hz.
 *
 * Main parts, in order: constants and library loading, ContentProvider entry (`onCreate` and empty query stubs),
 * ActivityLifecycleCallbacks (`onActivityResumed`/`onActivityPaused`), SurfaceHolder.Callback, and window/surface
 * refresh helpers plus the deferred layout observer.
 */
package dev.braxten.gamebridge;

import android.app.Activity;
import android.app.Application;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.view.Display;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.view.Window;
import android.view.WindowManager;
import java.util.Collections;
import java.util.Set;
import java.util.WeakHashMap;

/**
 * Loads Game Bridge's frame helper and requests the target refresh rate on 64-bit games.
 *
 * The converter adds this class to the game and lists it in the game's manifest as a content provider.
 * Android creates providers before the game's Application.onCreate and its first screen, so the helper is in
 * place before the game loads its own libraries. It answers no queries.
 */
public final class Pacer extends ContentProvider
        implements Application.ActivityLifecycleCallbacks, SurfaceHolder.Callback {
    private static final String LOG_TAG = "gamebridge";
    private static final int API_DISPLAY_MODES = 23;
    private static final int API_SURFACE_FRAME_RATE = 30;
    private static final float REFRESH_TOLERANCE_HZ = 0.01f;

    private static boolean libraryLoaded;

    static {
        try {
            System.loadLibrary("gamebridge_pacer");
            libraryLoaded = true;
        } catch (Throwable failure) {
            // Without the helper the game still runs, just with its own frame limits.
            Log.w(LOG_TAG, "[pacer] not loaded: " + failure);
        }
    }

    private final Set<SurfaceHolder> watchedHolders =
            Collections.newSetFromMap(new WeakHashMap<SurfaceHolder, Boolean>());
    private final Set<SurfaceHolder> loggedHolders =
            Collections.newSetFromMap(new WeakHashMap<SurfaceHolder, Boolean>());
    private final WeakHashMap<Activity, SurfaceObserver> layoutObservers =
            new WeakHashMap<Activity, SurfaceObserver>();
    private float desiredRefreshRate;

    private static native float targetRefreshRate();

    @Override
    public boolean onCreate() {
        if (!libraryLoaded) {
            return true;
        }
        try {
            desiredRefreshRate = targetRefreshRate();
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[pacer] could not read target refresh rate: " + failure);
            return true;
        }
        if (desiredRefreshRate <= 0.0f) {
            return true;
        }
        Context context = getContext();
        if (context == null) {
            return true;
        }
        Context applicationContext = context.getApplicationContext();
        Application application = null;
        if (applicationContext instanceof Application) {
            application = (Application) applicationContext;
        } else if (context instanceof Application) {
            application = (Application) context;
        }
        if (application != null) {
            application.registerActivityLifecycleCallbacks(this);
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

    @Override
    public void onActivityCreated(Activity activity, Bundle savedInstanceState) {}

    @Override
    public void onActivityStarted(Activity activity) {}

    @Override
    public void onActivityResumed(Activity activity) {
        if (activity == null || desiredRefreshRate <= 0.0f) {
            return;
        }
        try {
            Window window = activity.getWindow();
            if (window == null) {
                return;
            }
            requestWindowRefreshRate(activity, window);
            if (Build.VERSION.SDK_INT >= API_SURFACE_FRAME_RATE) {
                View decorView = window.getDecorView();
                if (decorView != null) {
                    attachSurfaceViews(decorView);
                    watchLateSurfaceViews(activity, decorView);
                }
            }
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[pacer] refresh rate request failed: " + failure);
        }
    }

    @Override
    public void onActivityPaused(Activity activity) {}

    @Override
    public void onActivityStopped(Activity activity) {
        detachObserver(activity);
    }

    @Override
    public void onActivitySaveInstanceState(Activity activity, Bundle outState) {}

    @Override
    public void onActivityDestroyed(Activity activity) {
        detachObserver(activity);
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        applySurfaceFrameRate(holder);
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        applySurfaceFrameRate(holder);
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        synchronized (loggedHolders) {
            loggedHolders.remove(holder);
        }
    }

    private void detachObserver(Activity activity) {
        if (activity == null) {
            return;
        }
        SurfaceObserver observer = layoutObservers.remove(activity);
        if (observer != null) {
            observer.detach();
        }
    }

    private void watchLateSurfaceViews(Activity activity, View decorView) {
        SurfaceObserver existing = layoutObservers.remove(activity);
        if (existing != null) {
            existing.detach();
        }
        SurfaceObserver observer = new SurfaceObserver(this, decorView);
        ViewTreeObserver treeObserver = decorView.getViewTreeObserver();
        if (treeObserver != null && treeObserver.isAlive()) {
            treeObserver.addOnGlobalLayoutListener(observer);
            layoutObservers.put(activity, observer);
        }
    }

    private void requestWindowRefreshRate(Activity activity, Window window) {
        WindowManager.LayoutParams attributes = window.getAttributes();
        if (attributes == null) {
            return;
        }
        if (Build.VERSION.SDK_INT >= API_DISPLAY_MODES) {
            int chosenModeId = attributes.preferredDisplayModeId;
            float chosenRate = desiredRefreshRate;
            Display display = resolveDisplay(activity, window);
            Display.Mode bestMode = chooseDisplayMode(display);
            if (bestMode != null) {
                chosenModeId = bestMode.getModeId();
                chosenRate = bestMode.getRefreshRate();
            }
            boolean modeChanged = attributes.preferredDisplayModeId != chosenModeId;
            boolean rateChanged =
                    Math.abs(attributes.preferredRefreshRate - desiredRefreshRate) > REFRESH_TOLERANCE_HZ;
            if (!modeChanged && !rateChanged) {
                return;
            }
            attributes.preferredDisplayModeId = chosenModeId;
            attributes.preferredRefreshRate = desiredRefreshRate;
            window.setAttributes(attributes);
            Log.i(
                    LOG_TAG,
                    "[pacer] asked for "
                            + Math.round(desiredRefreshRate)
                            + " Hz on activity window (mode "
                            + chosenModeId
                            + ", "
                            + Math.round(chosenRate)
                            + " Hz)");
        } else {
            Display display = resolveDisplay(activity, window);
            float chosenRate = chooseLegacyRefreshRate(display);
            if (chosenRate <= 0.0f
                    || Math.abs(attributes.preferredRefreshRate - chosenRate) <= REFRESH_TOLERANCE_HZ) {
                return;
            }
            attributes.preferredRefreshRate = chosenRate;
            window.setAttributes(attributes);
            Log.i(LOG_TAG, "[pacer] asked for " + Math.round(chosenRate) + " Hz on activity window");
        }
    }

    private float chooseLegacyRefreshRate(Display display) {
        if (display == null) {
            return 0.0f;
        }
        float[] rates = display.getSupportedRefreshRates();
        if (rates == null || rates.length == 0) {
            return 0.0f;
        }
        float bestRate = 0.0f;
        float bestDifference = Float.MAX_VALUE;
        for (float candidate : rates) {
            float difference = Math.abs(candidate - desiredRefreshRate);
            boolean closer = difference + REFRESH_TOLERANCE_HZ < bestDifference;
            boolean higherOnTie =
                    Math.abs(difference - bestDifference) <= REFRESH_TOLERANCE_HZ && candidate > bestRate;
            if (bestRate <= 0.0f || closer || higherOnTie) {
                bestRate = candidate;
                bestDifference = difference;
            }
        }
        return bestRate;
    }

    private Display resolveDisplay(Activity activity, Window window) {
        Display display = null;
        if (Build.VERSION.SDK_INT >= API_SURFACE_FRAME_RATE) {
            display = activity.getDisplay();
        }
        if (display == null) {
            WindowManager manager = window.getWindowManager();
            if (manager != null) {
                display = manager.getDefaultDisplay();
            }
        }
        return display;
    }

    private Display.Mode chooseDisplayMode(Display display) {
        if (display == null) {
            return null;
        }
        Display.Mode currentMode = display.getMode();
        Display.Mode[] supportedModes = display.getSupportedModes();
        if (currentMode == null || supportedModes == null) {
            return null;
        }
        Display.Mode bestMode = null;
        float bestDifference = Float.MAX_VALUE;
        for (Display.Mode candidate : supportedModes) {
            if (candidate.getPhysicalWidth() != currentMode.getPhysicalWidth()
                    || candidate.getPhysicalHeight() != currentMode.getPhysicalHeight()) {
                continue;
            }
            float difference = Math.abs(candidate.getRefreshRate() - desiredRefreshRate);
            boolean closer = difference + REFRESH_TOLERANCE_HZ < bestDifference;
            boolean higherOnTie =
                    Math.abs(difference - bestDifference) <= REFRESH_TOLERANCE_HZ
                            && bestMode != null
                            && candidate.getRefreshRate() > bestMode.getRefreshRate();
            if (bestMode == null || closer || higherOnTie) {
                bestMode = candidate;
                bestDifference = difference;
            }
        }
        return bestMode;
    }

    private void attachSurfaceViews(View view) {
        if (view instanceof SurfaceView) {
            SurfaceHolder holder = ((SurfaceView) view).getHolder();
            if (holder != null) {
                boolean added;
                synchronized (watchedHolders) {
                    added = watchedHolders.add(holder);
                }
                if (added) {
                    holder.addCallback(this);
                    applySurfaceFrameRate(holder);
                }
            }
        }
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int index = 0; index < group.getChildCount(); index++) {
                View child = group.getChildAt(index);
                if (child != null) {
                    attachSurfaceViews(child);
                }
            }
        }
    }

    private void applySurfaceFrameRate(SurfaceHolder holder) {
        if (holder == null || Build.VERSION.SDK_INT < API_SURFACE_FRAME_RATE || desiredRefreshRate <= 0.0f) {
            return;
        }
        try {
            Surface surface = holder.getSurface();
            if (surface == null || !surface.isValid()) {
                return;
            }
            surface.setFrameRate(desiredRefreshRate, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
            boolean firstLog;
            synchronized (loggedHolders) {
                firstLog = loggedHolders.add(holder);
            }
            if (firstLog) {
                Log.i(LOG_TAG, "[pacer] asked for " + Math.round(desiredRefreshRate) + " Hz on SurfaceView");
            }
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[pacer] SurfaceView frame rate request failed: " + failure);
        }
    }

    private static final class SurfaceObserver implements ViewTreeObserver.OnGlobalLayoutListener {
        private final Pacer pacer;
        private final View rootView;

        SurfaceObserver(Pacer pacer, View rootView) {
            this.pacer = pacer;
            this.rootView = rootView;
        }

        @Override
        public void onGlobalLayout() {
            try {
                pacer.attachSurfaceViews(rootView);
            } catch (Throwable failure) {
                Log.w(LOG_TAG, "[pacer] layout SurfaceView scan failed: " + failure);
            }
        }

        void detach() {
            try {
                ViewTreeObserver treeObserver = rootView.getViewTreeObserver();
                if (treeObserver != null && treeObserver.isAlive()) {
                    treeObserver.removeOnGlobalLayoutListener(this);
                }
            } catch (Throwable failure) {
                Log.w(LOG_TAG, "[pacer] detaching layout observer failed: " + failure);
            }
        }
    }
}
