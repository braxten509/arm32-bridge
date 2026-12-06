/*
 * GameBridgeOfflineProvider: locked private IPC link between converted games and the Game Bridge app.
 *
 * Injected into converted Android APKs by `converter/src/rewrite.rs`. Verifies `Binder.getCallingUid()`
 * belongs to `dev.braxten.gamebridge` AND matches Game Bridge's embedded signing certificate lineage
 * on every entry point (including `openFile` and `call`).
 *
 * Keeps startup completely inert (`Offline.init` only checks `config.json` in `Off` mode without
 * loading native libraries or graphics). Supports live status, mode switching, crawler control,
 * diagnostics queries, and single-writer streaming vault export/import for Backup & Restore.
 *
 * Main parts, in order: constants, startup `onCreate()`, `call()` command dispatcher, streaming
 * `openFile()` export/import handler, strict caller-certificate verification, and empty CRUD stubs.
 */
package dev.braxten.gamebridge;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.content.pm.SigningInfo;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Build;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.security.MessageDigest;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;

/**
 * Certificate-pinned ContentProvider linking each converted game's private offline vault to Game Bridge.
 */
public final class GameBridgeOfflineProvider extends ContentProvider {
    private static final String GAMEBRIDGE_PACKAGE = "dev.braxten.gamebridge";
    private static final String CERT_META_KEY = "dev.braxten.gamebridge.offline_cert";
    private static final String EXPORT_FILE_NAME = "vault-export-staging.bin";
    private static final String IMPORT_FILE_NAME = "vault-import-staging.bin";

    private static final Object TRANSFER_LOCK = new Object();

    @Override
    public boolean onCreate() {
        Context context = getContext();
        if (context != null) {
            Offline.init(context);
        }
        return true;
    }

    @Override
    public Bundle call(String method, String argument, Bundle extras) {
        enforceCallerIdentity();
        Context context = getContext();
        if (context == null) {
            return Bundle.EMPTY;
        }
        Offline.init(context);
        Bundle reply = new Bundle();
        if ("status".equals(method)) {
            reply.putString("json", Offline.statusJson());
            reply.putBoolean("crawler_running", OfflineCrawler.isRunning());
            reply.putBoolean("game_open", OfflineLifecycle.isGameOpen());
            return reply;
        }
        if ("diagnostics".equals(method)) {
            reply.putString("json", Offline.diagnosticsJson());
            return reply;
        }
        if ("set_mode".equals(method)) {
            int modeCode = parseModeCode(argument);
            boolean manual = extras != null && extras.getBoolean("manual", false);
            boolean autoSwitched = extras != null && extras.getBoolean("auto_switched", false);
            boolean updated = Offline.setMode(modeCode, manual, autoSwitched);
            if (updated && Offline.isRecording()) {
                OfflineCrawler.startIfPending(context);
            } else if (!Offline.isRecording()) {
                OfflineCrawler.pause();
            }
            reply.putBoolean("ok", updated);
            reply.putString("json", Offline.statusJson());
            reply.putBoolean("crawler_running", OfflineCrawler.isRunning());
            reply.putBoolean("game_open", OfflineLifecycle.isGameOpen());
            return reply;
        }
        if ("dismiss_reminder".equals(method)) {
            reply.putBoolean("ok", Offline.dismissReminder());
            reply.putString("json", Offline.statusJson());
            return reply;
        }
        if ("start_crawl".equals(method)) {
            OfflineCrawler.startIfPending(context);
            reply.putBoolean("ok", true);
            reply.putBoolean("crawler_running", OfflineCrawler.isRunning());
            return reply;
        }
        if ("pause_crawl".equals(method)) {
            OfflineCrawler.pause();
            reply.putBoolean("ok", true);
            reply.putBoolean("crawler_running", OfflineCrawler.isRunning());
            return reply;
        }
        if ("retry_crawl".equals(method)) {
            int reset = Offline.retryFailedCrawl();
            OfflineCrawler.startIfPending(context);
            reply.putInt("reset", reset);
            reply.putBoolean("ok", true);
            return reply;
        }
        if ("commit_import".equals(method)) {
            synchronized (TRANSFER_LOCK) {
                File staging = new File(context.getCacheDir(), IMPORT_FILE_NAME);
                boolean imported = false;
                try {
                    String expectedHash = argument == null ? "" : argument.trim().toLowerCase(Locale.US);
                    if (staging.isFile() && expectedHash.length() == 64) {
                        String actualHash = sha256FileHex(staging);
                        if (expectedHash.equals(actualHash)) {
                            imported = Offline.importVault(staging.getAbsolutePath());
                        }
                    }
                } finally {
                    staging.delete();
                }
                reply.putBoolean("ok", imported);
                reply.putString("json", Offline.statusJson());
                return reply;
            }
        }
        if ("cancel_import".equals(method)) {
            synchronized (TRANSFER_LOCK) {
                File staging = new File(context.getCacheDir(), IMPORT_FILE_NAME);
                staging.delete();
                reply.putBoolean("ok", true);
                return reply;
            }
        }
        if ("cleanup_export".equals(method)) {
            synchronized (TRANSFER_LOCK) {
                File staging = new File(context.getCacheDir(), EXPORT_FILE_NAME);
                staging.delete();
                reply.putBoolean("ok", true);
                return reply;
            }
        }
        reply.putBoolean("ok", false);
        reply.putString("error", "unknown command: " + method);
        return reply;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        enforceCallerIdentity();
        Context context = getContext();
        if (context == null || uri == null) {
            throw new FileNotFoundException("missing context or uri");
        }
        Offline.init(context);
        String path = uri.getPath();
        synchronized (TRANSFER_LOCK) {
            if ("/vault/export".equals(path)) {
                if (!"r".equals(mode)) {
                    throw new SecurityException("export descriptor must be opened read-only");
                }
                File staging = new File(context.getCacheDir(), EXPORT_FILE_NAME);
                if (!Offline.exportVault(staging.getAbsolutePath())) {
                    throw new FileNotFoundException("could not export offline vault");
                }
                return ParcelFileDescriptor.open(staging, ParcelFileDescriptor.MODE_READ_ONLY);
            }
            if ("/vault/import".equals(path)) {
                if (!"w".equals(mode) && !"wt".equals(mode)) {
                    throw new SecurityException("import descriptor must be opened write-only");
                }
                File staging = new File(context.getCacheDir(), IMPORT_FILE_NAME);
                staging.delete();
                return ParcelFileDescriptor.open(
                        staging,
                        ParcelFileDescriptor.MODE_CREATE
                                | ParcelFileDescriptor.MODE_TRUNCATE
                                | ParcelFileDescriptor.MODE_WRITE_ONLY);
            }
        }
        throw new FileNotFoundException("unknown vault stream: " + path);
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] arguments, String sortOrder) {
        enforceCallerIdentity();
        return null;
    }

    @Override
    public String getType(Uri uri) {
        enforceCallerIdentity();
        return "application/octet-stream";
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        enforceCallerIdentity();
        return null;
    }

    @Override
    public int delete(Uri uri, String selection, String[] arguments) {
        enforceCallerIdentity();
        return 0;
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] arguments) {
        enforceCallerIdentity();
        return 0;
    }

    /**
     * Enforces that the IPC caller is either this process itself or `dev.braxten.gamebridge` signed
     * by the exact certificate lineage embedded at conversion time (or matching self in dev builds).
     */
    private void enforceCallerIdentity() {
        int callingUid = Binder.getCallingUid();
        if (callingUid == Process.myUid()) {
            return;
        }
        Context context = getContext();
        if (context == null) {
            throw new SecurityException("offline provider context unavailable");
        }
        PackageManager manager = context.getPackageManager();
        String[] callerPackages = manager.getPackagesForUid(callingUid);
        boolean isGameBridgePackage = false;
        if (callerPackages != null) {
            for (String packageName : callerPackages) {
                if (GAMEBRIDGE_PACKAGE.equals(packageName)) {
                    isGameBridgePackage = true;
                    break;
                }
            }
        }
        if (!isGameBridgePackage) {
            throw new SecurityException("unauthorized caller UID " + callingUid);
        }

        Set<String> callerDigests = readPackageCertDigests(manager, GAMEBRIDGE_PACKAGE);
        if (callerDigests.isEmpty()) {
            throw new SecurityException("caller signing certificate unavailable");
        }

        Set<String> expectedDigests = readEmbeddedAllowedDigests(context);
        if (expectedDigests.isEmpty()) {
            // Dev/CLI conversion without --gamebridge-cert: allow only when signed by our own key.
            expectedDigests = readPackageCertDigests(manager, context.getPackageName());
        }
        for (String digest : callerDigests) {
            if (expectedDigests.contains(digest)) {
                return;
            }
        }
        throw new SecurityException("caller signing certificate does not match Game Bridge lineage");
    }

    private static Set<String> readEmbeddedAllowedDigests(Context context) {
        Set<String> digests = new HashSet<String>();
        try {
            ApplicationInfo info = context.getPackageManager()
                    .getApplicationInfo(context.getPackageName(), PackageManager.GET_META_DATA);
            if (info.metaData != null) {
                String raw = info.metaData.getString(CERT_META_KEY);
                if (raw != null) {
                    for (String part : raw.split(",")) {
                        String clean = part.trim().toLowerCase(Locale.US);
                        if (!clean.isEmpty()) {
                            digests.add(clean);
                        }
                    }
                }
            }
        } catch (Throwable ignored) {
        }
        return digests;
    }

    private static Set<String> readPackageCertDigests(PackageManager manager, String packageName) {
        Set<String> digests = new HashSet<String>();
        try {
            if (Build.VERSION.SDK_INT >= 28) {
                PackageInfo info = manager.getPackageInfo(packageName, PackageManager.GET_SIGNING_CERTIFICATES);
                SigningInfo signingInfo = info.signingInfo;
                if (signingInfo != null) {
                    Signature[] history = signingInfo.getSigningCertificateHistory();
                    if (history != null) {
                        for (Signature signature : history) {
                            digests.add(sha256Hex(signature.toByteArray()));
                        }
                    }
                    Signature[] current = signingInfo.getApkContentsSigners();
                    if (current != null) {
                        for (Signature signature : current) {
                            digests.add(sha256Hex(signature.toByteArray()));
                        }
                    }
                }
            } else {
                @SuppressWarnings("deprecation")
                PackageInfo info = manager.getPackageInfo(packageName, PackageManager.GET_SIGNATURES);
                if (info.signatures != null) {
                    for (Signature signature : info.signatures) {
                        digests.add(sha256Hex(signature.toByteArray()));
                    }
                }
            }
        } catch (Throwable ignored) {
        }
        return digests;
    }

    private static String sha256FileHex(File file) {
        try (FileInputStream input = new FileInputStream(file)) {
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            byte[] chunk = new byte[64 * 1024];
            int count;
            while ((count = input.read(chunk)) >= 0) {
                if (count > 0) {
                    digest.update(chunk, 0, count);
                }
            }
            byte[] hash = digest.digest();
            StringBuilder builder = new StringBuilder(hash.length * 2);
            for (byte value : hash) {
                builder.append(String.format(Locale.US, "%02x", value & 0xFF));
            }
            return builder.toString();
        } catch (Throwable failure) {
            return "";
        }
    }

    private static String sha256Hex(byte[] bytes) {
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(bytes);
            StringBuilder builder = new StringBuilder(digest.length * 2);
            for (byte value : digest) {
                builder.append(String.format(Locale.US, "%02x", value & 0xFF));
            }
            return builder.toString();
        } catch (Throwable failure) {
            return "";
        }
    }

    private static int parseModeCode(String argument) {
        if (argument == null) {
            return Offline.MODE_OFF;
        }
        String lower = argument.trim().toLowerCase(Locale.US);
        if ("record".equals(lower) || "1".equals(lower)) {
            return Offline.MODE_RECORD;
        }
        if ("offline".equals(lower) || "2".equals(lower)) {
            return Offline.MODE_OFFLINE;
        }
        return Offline.MODE_OFF;
    }
}
