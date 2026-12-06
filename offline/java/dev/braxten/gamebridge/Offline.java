/*
 * Offline: the Java gateway to Game Bridge's shared native offline engine (32-bit and 64-bit).
 *
 * Used by every Java offline adapter (`OfflineNetwork`, `OfflineApache`, `OfflineOkHttp*`,
 * `OfflineWebView`, `OfflineDownloadManager`, `OfflineSockets`, `OfflineConnectivity`,
 * `OfflineCrawler`, and `GameBridgeOfflineProvider`). Loads `libarm32_bridge.so` or
 * `libgamebridge_pacer.so` lazily only when offline mode or provider commands need it.
 *
 * Main parts, in order: mode constants and state fields, fast lock-free mode checks and
 * re-entrancy guards, inert startup `init()`, JNI wrapper methods, and native declarations.
 */
package dev.braxten.gamebridge;

import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import java.io.File;
import java.io.FileInputStream;
import java.nio.charset.StandardCharsets;

/**
 * Shared Java entry point to the Rust offline engine in 32-bit and 64-bit games.
 *
 * Bridges into `libarm32_bridge.so` (32-bit) or `libgamebridge_pacer.so` (64-bit). In `MODE_OFF`
 * (the default for offline-native games), `isActive()` returns false via a single volatile read
 * without loading native libraries or touching disk.
 */
public final class Offline {
    public static final int MODE_OFF = 0;
    public static final int MODE_RECORD = 1;
    public static final int MODE_OFFLINE = 2;

    private static final String LOG_TAG = "arm32bridge";
    private static final String VAULT_FOLDER_NAME = "gamebridge-offline";
    private static final String CONFIG_FILE_NAME = "config.json";
    private static final String PACK_FILE_NAME = "libarm32_bridge_offline.so";
    private static final String SKIPPED_DEX_META_KEY = "dev.braxten.gamebridge.offline_skipped_dex";
    private static final int MAX_CONFIG_READ_BYTES = 65536;

    private static volatile int activeMode = MODE_OFF;
    private static volatile boolean nativeLoaded;
    private static volatile boolean nativeInitialized;
    private static volatile Context applicationContext;
    private static volatile String cachedFilesFolder;
    private static volatile String cachedLibraryFolder;
    private static volatile String cachedApkPath;
    private static volatile String cachedBuildId = "";

    private static final ThreadLocal<Integer> INTERNAL_DEPTH = new ThreadLocal<Integer>() {
        @Override
        protected Integer initialValue() {
            return 0;
        }
    };

    /** Returns true when Record or Offline Play mode is active. */
    public static boolean isActive() {
        return activeMode != MODE_OFF;
    }

    /** Returns true when Record mode is active. */
    public static boolean isRecording() {
        return activeMode == MODE_RECORD;
    }

    /** Returns true when Offline Play mode is active. */
    public static boolean isOffline() {
        return activeMode == MODE_OFFLINE;
    }

    /** Returns the active numeric mode (`0=off`, `1=record`, `2=offline`). */
    public static int mode() {
        return activeMode;
    }

    /** Returns the stored application context from provider startup, if available. */
    public static Context context() {
        return applicationContext;
    }

    /** Enters an internal Game Bridge network call so lower-level hooks skip it. */
    public static void enterInternal() {
        Integer depth = INTERNAL_DEPTH.get();
        INTERNAL_DEPTH.set((depth == null ? 0 : depth) + 1);
    }

    /** Leaves an internal Game Bridge network call. */
    public static void leaveInternal() {
        Integer depth = INTERNAL_DEPTH.get();
        int next = (depth == null ? 0 : depth) - 1;
        INTERNAL_DEPTH.set(Math.max(0, next));
    }

    /** True when the current thread is already inside a Game Bridge adapter or crawler call. */
    public static boolean isInternal() {
        Integer depth = INTERNAL_DEPTH.get();
        return depth != null && depth > 0;
    }

    /**
     * Inert startup entry called by `GameBridgeOfflineProvider.onCreate()`.
     *
     * Checks `config.json` and legacy pack presence in plain Java first so games with Offline
     * Mode set to Off pay zero native loading or I/O cost.
     */
    public static synchronized void init(Context context) {
        if (context == null) {
            return;
        }
        Context resolved = context.getApplicationContext();
        applicationContext = resolved != null ? resolved : context;
        File filesDirectory = applicationContext.getFilesDir();
        if (filesDirectory == null) {
            return;
        }
        ApplicationInfo info = applicationContext.getApplicationInfo();
        cachedFilesFolder = filesDirectory.getAbsolutePath();
        cachedLibraryFolder = info != null && info.nativeLibraryDir != null ? info.nativeLibraryDir : "";
        cachedApkPath = info != null && info.sourceDir != null ? info.sourceDir : "";
        cachedBuildId = readBuildId(applicationContext);

        File vaultFolder = new File(filesDirectory, VAULT_FOLDER_NAME);
        File configFile = new File(vaultFolder, CONFIG_FILE_NAME);
        boolean hasLegacyPack = !cachedLibraryFolder.isEmpty()
                && new File(cachedLibraryFolder, PACK_FILE_NAME).isFile();

        int quickMode = readQuickMode(configFile);
        if (quickMode == MODE_OFF && !hasLegacyPack) {
            activeMode = MODE_OFF;
            return;
        }

        if (ensureNativeInitialized()) {
            OfflineLifecycle.register(applicationContext);
            recordSkippedDexMetadata(applicationContext);
            if (activeMode == MODE_RECORD) {
                OfflineCrawler.startIfPending(applicationContext);
            }
        }
    }

    /** Loads the native library and initializes the vault on demand (used by provider commands). */
    public static synchronized boolean ensureNativeInitialized() {
        if (!ensureLibraryLoaded()) {
            return false;
        }
        if (nativeInitialized) {
            return true;
        }
        String files = cachedFilesFolder;
        if (files == null || files.isEmpty()) {
            return false;
        }
        try {
            int resolvedMode = nativeInit(
                    files,
                    cachedLibraryFolder == null ? "" : cachedLibraryFolder,
                    cachedApkPath == null ? "" : cachedApkPath,
                    cachedBuildId == null ? "" : cachedBuildId);
            activeMode = resolvedMode;
            nativeInitialized = true;
            return true;
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] nativeInit failed: " + failure);
            return false;
        }
    }

    /** Returns an HTTP/1.1 response from the vault/family server, or null if none exists. */
    public static byte[] answer(
            String scheme,
            String host,
            int port,
            String method,
            String uri,
            String[] headers,
            byte[] body) {
        if (!nativeInitialized && !ensureLibraryLoaded()) {
            return null;
        }
        try {
            return nativeAnswer(
                    scheme == null ? "http" : scheme,
                    host == null ? "" : host,
                    port,
                    method == null ? "GET" : method,
                    uri == null ? "/" : uri,
                    headers == null ? new String[0] : headers,
                    body == null ? new byte[0] : body);
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] answer failed for " + host + uri + ": " + failure);
            return null;
        }
    }

    /** Records a live server exchange during Record mode. */
    public static boolean record(
            String scheme,
            String host,
            int port,
            String method,
            String uri,
            String[] requestHeaders,
            byte[] requestBody,
            int status,
            String[] responseHeaders,
            byte[] responseBody) {
        if (activeMode != MODE_RECORD || !ensureNativeInitialized()) {
            return false;
        }
        try {
            boolean stored = nativeRecord(
                    scheme == null ? "http" : scheme,
                    host == null ? "" : host,
                    port,
                    method == null ? "GET" : method,
                    uri == null ? "/" : uri,
                    requestHeaders == null ? new String[0] : requestHeaders,
                    requestBody == null ? new byte[0] : requestBody,
                    status,
                    responseHeaders == null ? new String[0] : responseHeaders,
                    responseBody == null ? new byte[0] : responseBody);
            if (stored && applicationContext != null) {
                OfflineCrawler.startIfPending(applicationContext);
            }
            return stored;
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] record failed for " + host + uri + ": " + failure);
            return false;
        }
    }

    /** Records a structured diagnostic event into `diagnostics.json`. */
    public static void recordDiagnostic(String kind, String target, String detail, boolean blocking) {
        if (!ensureNativeInitialized()) {
            return;
        }
        try {
            nativeRecordDiagnostic(
                    kind == null ? "missing_file" : kind,
                    target == null ? "" : target,
                    detail == null ? "" : detail,
                    blocking);
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] recordDiagnostic failed: " + failure);
        }
    }

    /** Returns the live JSON status summary for Game Bridge's UI. */
    public static String statusJson() {
        if (!ensureNativeInitialized()) {
            return "{\"mode\":\"off\",\"mode_code\":0,\"readiness\":\"not_configured\"}";
        }
        try {
            String result = nativeStatusJson();
            return result != null ? result : "{}";
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] statusJson failed: " + failure);
            return "{}";
        }
    }

    /** Returns the structured JSON diagnostics report. */
    public static String diagnosticsJson() {
        if (!ensureNativeInitialized()) {
            return "{\"issues\":[]}";
        }
        try {
            String result = nativeDiagnosticsJson();
            return result != null ? result : "{\"issues\":[]}";
        } catch (Throwable failure) {
            return "{\"issues\":[]}";
        }
    }

    /** Updates the per-game offline mode in `config.json`. */
    public static boolean setMode(int modeCode) {
        return setMode(modeCode, false, false);
    }

    /** Updates the per-game offline mode with manual-override and auto-switch metadata. */
    public static boolean setMode(int modeCode, boolean manualUserChoice, boolean autoSwitched) {
        if (!ensureNativeInitialized()) {
            return false;
        }
        try {
            boolean saved = nativeSetModeOptions(modeCode, manualUserChoice, autoSwitched);
            if (saved) {
                activeMode = nativeMode();
                if (activeMode != MODE_OFF && applicationContext != null) {
                    OfflineLifecycle.register(applicationContext);
                }
            }
            return saved;
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] setMode failed: " + failure);
            return false;
        }
    }

    /** Switches Record to Offline Play automatically if saved data looks complete and opt-out is unset. */
    public static boolean tryAutoSwitchOffline(boolean requireQuietWindow) {
        if (activeMode != MODE_RECORD || !ensureNativeInitialized()) {
            return false;
        }
        try {
            boolean switched = nativeTryAutoSwitchOffline(requireQuietWindow);
            if (switched) {
                activeMode = MODE_OFFLINE;
                OfflineCrawler.pause();
            }
            return switched;
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] tryAutoSwitchOffline failed: " + failure);
            return false;
        }
    }

    /** Dismisses the pending "turn Network back off" reminder. */
    public static boolean dismissReminder() {
        if (!ensureNativeInitialized()) {
            return false;
        }
        try {
            return nativeDismissReminder();
        } catch (Throwable failure) {
            return false;
        }
    }

    /** Scans the game APK to mark already-bundled assets in the crawl queue. */
    public static int scanApkAssets() {
        if (!ensureNativeInitialized() || cachedApkPath == null || cachedApkPath.isEmpty()) {
            return 0;
        }
        try {
            return nativeScanApk(cachedApkPath);
        } catch (Throwable failure) {
            return 0;
        }
    }

    /** Pops up to `limit` pending URLs from the catalog crawl queue as a JSON array string. */
    public static String popCrawlBatch(int limit) {
        if (!ensureNativeInitialized()) {
            return "[]";
        }
        try {
            String batch = nativePopCrawlBatch(limit);
            return batch != null ? batch : "[]";
        } catch (Throwable failure) {
            return "[]";
        }
    }

    /** Reports one crawled asset download outcome to the native vault and crawl queue. */
    public static boolean reportCrawlResult(
            String url,
            int httpStatus,
            String[] headers,
            byte[] body,
            String errorMessage) {
        if (!ensureNativeInitialized()) {
            return false;
        }
        try {
            return nativeReportCrawlResult(
                    url == null ? "" : url,
                    httpStatus,
                    headers == null ? new String[0] : headers,
                    body == null ? new byte[0] : body,
                    errorMessage == null ? "" : errorMessage);
        } catch (Throwable failure) {
            return false;
        }
    }

    /** Resets retryable failed crawl items back to pending. */
    public static int retryFailedCrawl() {
        if (!ensureNativeInitialized()) {
            return 0;
        }
        try {
            return nativeRetryFailedCrawl();
        } catch (Throwable failure) {
            return 0;
        }
    }

    /** Streams the full vault to `outputPath`. */
    public static boolean exportVault(String outputPath) {
        if (!ensureNativeInitialized()) {
            return false;
        }
        try {
            return nativeExportVault(outputPath);
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] exportVault failed: " + failure);
            return false;
        }
    }

    /** Atomically imports a vault backup archive from `inputPath` and refreshes mode state. */
    public static synchronized boolean importVault(String inputPath) {
        if (!ensureNativeInitialized()) {
            return false;
        }
        try {
            boolean imported = nativeImportVault(inputPath);
            if (imported) {
                activeMode = nativeMode();
            }
            return imported;
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] importVault failed: " + failure);
            return false;
        }
    }

    private static synchronized boolean ensureLibraryLoaded() {
        if (nativeLoaded) {
            return true;
        }
        try {
            System.loadLibrary("arm32_bridge");
            nativeLoaded = true;
            return true;
        } catch (Throwable ignored) {
            // 64-bit games ship libgamebridge_pacer.so instead of libarm32_bridge.so.
        }
        try {
            System.loadLibrary("gamebridge_pacer");
            nativeLoaded = true;
            return true;
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] no native offline library loaded: " + failure);
            return false;
        }
    }

    private static int readQuickMode(File configFile) {
        if (!configFile.isFile() || configFile.length() > MAX_CONFIG_READ_BYTES) {
            return MODE_OFF;
        }
        FileInputStream stream = null;
        try {
            stream = new FileInputStream(configFile);
            byte[] data = new byte[(int) configFile.length()];
            int offset = 0;
            while (offset < data.length) {
                int read = stream.read(data, offset, data.length - offset);
                if (read <= 0) {
                    break;
                }
                offset += read;
            }
            String text = new String(data, 0, offset, StandardCharsets.UTF_8);
            if (text.contains("\"mode\"") && text.contains("\"record\"")) {
                return MODE_RECORD;
            }
            if (text.contains("\"mode\"") && text.contains("\"offline\"")) {
                return MODE_OFFLINE;
            }
        } catch (Throwable ignored) {
            // Fall through to default MODE_OFF.
        } finally {
            if (stream != null) {
                try {
                    stream.close();
                } catch (Throwable ignored) {
                }
            }
        }
        return MODE_OFF;
    }

    private static String readBuildId(Context context) {
        try {
            PackageInfo info = context.getPackageManager().getPackageInfo(context.getPackageName(), 0);
            if (Build.VERSION.SDK_INT >= 28) {
                return Long.toString(info.getLongVersionCode());
            }
            return Integer.toString(info.versionCode);
        } catch (Throwable ignored) {
            return "";
        }
    }

    private static void recordSkippedDexMetadata(Context context) {
        try {
            ApplicationInfo info = context.getPackageManager()
                    .getApplicationInfo(context.getPackageName(), PackageManager.GET_META_DATA);
            Bundle metadata = info.metaData;
            if (metadata == null) {
                return;
            }
            String skipped = metadata.getString(SKIPPED_DEX_META_KEY);
            if (skipped == null || skipped.trim().isEmpty()) {
                return;
            }
            for (String dexName : skipped.split(",")) {
                String trimmed = dexName.trim();
                if (!trimmed.isEmpty()) {
                    recordDiagnostic(
                            "skipped_dex",
                            trimmed,
                            "Skipped offline Java hooks in " + trimmed + " due to DEX 65K table limits",
                            false);
                }
            }
        } catch (Throwable ignored) {
        }
    }

    private static native int nativeInit(
            String filesFolder,
            String libraryFolder,
            String apkPath,
            String buildId);

    private static native int nativeMode();

    private static native byte[] nativeAnswer(
            String scheme,
            String host,
            int port,
            String method,
            String uri,
            String[] headers,
            byte[] body);

    private static native boolean nativeRecord(
            String scheme,
            String host,
            int port,
            String method,
            String uri,
            String[] requestHeaders,
            byte[] requestBody,
            int status,
            String[] responseHeaders,
            byte[] responseBody);

    private static native void nativeRecordDiagnostic(
            String kind,
            String target,
            String detail,
            boolean blocking);

    private static native String nativeStatusJson();

    private static native String nativeDiagnosticsJson();

    private static native boolean nativeSetMode(int modeCode);

    private static native boolean nativeSetModeOptions(
            int modeCode,
            boolean manualUserChoice,
            boolean autoSwitched);

    private static native boolean nativeTryAutoSwitchOffline(boolean requireQuietWindow);

    private static native boolean nativeDismissReminder();

    private static native int nativeScanApk(String apkPath);

    private static native String nativePopCrawlBatch(int limit);

    private static native boolean nativeReportCrawlResult(
            String url,
            int httpStatus,
            String[] headers,
            byte[] body,
            String errorMessage);

    private static native int nativeRetryFailedCrawl();

    private static native boolean nativeExportVault(String outputPath);

    private static native boolean nativeImportVault(String inputPath);

    private Offline() {
    }
}
