/*
 * OfflineDownloadManager: vault-backed emulation of Android's `DownloadManager` for games.
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs`. Emulates
 * persistent download IDs, standard `COLUMN_*` cursor fields, destination file paths, readable
 * `ParcelFileDescriptor` and file URIs, and `ACTION_DOWNLOAD_COMPLETE` broadcasts so games that
 * fetch OBBs or asset zips through Android's system downloader record cleanly and never hang offline.
 *
 * Main parts, in order: download record model, `enqueue()`/`query()`/`openDownloadedFile()`/
 * `getUriForDownloadedFile()`/`remove()`, worker execution, and broadcast + cursor builders.
 */
package dev.braxten.gamebridge;

import android.app.DownloadManager;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.lang.reflect.Field;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Local vault-backed `DownloadManager` adapter for Record and Offline Play modes.
 */
public final class OfflineDownloadManager {
    private static final String[] CURSOR_COLUMNS = new String[] {
        DownloadManager.COLUMN_ID,
        DownloadManager.COLUMN_TITLE,
        DownloadManager.COLUMN_DESCRIPTION,
        DownloadManager.COLUMN_URI,
        DownloadManager.COLUMN_MEDIA_TYPE,
        DownloadManager.COLUMN_TOTAL_SIZE_BYTES,
        DownloadManager.COLUMN_LOCAL_URI,
        "local_filename",
        DownloadManager.COLUMN_STATUS,
        DownloadManager.COLUMN_REASON,
        DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR,
        DownloadManager.COLUMN_LAST_MODIFIED_TIMESTAMP,
    };

    private static final AtomicLong NEXT_ID = new AtomicLong(900001L);
    private static final Map<Long, DownloadRecord> RECORDS = new LinkedHashMap<Long, DownloadRecord>();

    private static final class DownloadRecord {
        final long id;
        final String uri;
        final String title;
        final String description;
        final File destination;
        volatile String mimeType;
        volatile int status;
        volatile int reason;
        volatile long totalBytes;
        volatile long downloadedBytes;
        volatile long lastModified;

        DownloadRecord(long id, String uri, String title, String description, File destination, String mimeType) {
            this.id = id;
            this.uri = uri;
            this.title = title;
            this.description = description;
            this.destination = destination;
            this.mimeType = mimeType;
            this.status = DownloadManager.STATUS_RUNNING;
            this.reason = 0;
            this.totalBytes = -1;
            this.downloadedBytes = 0;
            this.lastModified = System.currentTimeMillis();
        }
    }

    /** Redirect target for `DownloadManager.enqueue(DownloadManager.Request)`. */
    public static long enqueue(DownloadManager manager, DownloadManager.Request request) {
        if (!Offline.isActive() || request == null) {
            return manager.enqueue(request);
        }
        Uri sourceUri = readField(request, "mUri", Uri.class);
        if (sourceUri == null || !OfflineHttpWire.isHttpScheme(sourceUri.getScheme())) {
            return manager.enqueue(request);
        }
        long id = NEXT_ID.getAndIncrement();
        Uri destinationUri = readField(request, "mDestinationUri", Uri.class);
        CharSequence titleSequence = readField(request, "mTitle", CharSequence.class);
        CharSequence descriptionSequence = readField(request, "mDescription", CharSequence.class);
        String mimeType = readField(request, "mMimeType", String.class);
        File destination = resolveDestination(id, sourceUri, destinationUri);

        final DownloadRecord record = new DownloadRecord(
                id,
                sourceUri.toString(),
                titleSequence != null ? titleSequence.toString() : destination.getName(),
                descriptionSequence != null ? descriptionSequence.toString() : "",
                destination,
                mimeType != null ? mimeType : "application/octet-stream");
        synchronized (RECORDS) {
            RECORDS.put(id, record);
        }
        Thread worker = new Thread(new Runnable() {
            @Override
            public void run() {
                runDownload(record);
            }
        }, "gb-offline-download-" + id);
        worker.setDaemon(true);
        worker.start();
        return id;
    }

    /** Redirect target for `DownloadManager.query(DownloadManager.Query)`. */
    public static Cursor query(DownloadManager manager, DownloadManager.Query query) {
        if (!Offline.isActive()) {
            return manager.query(query);
        }
        long[] filterIds = readField(query, "mIds", long[].class);
        Integer filterStatus = readField(query, "mStatusFlags", Integer.class);
        List<DownloadRecord> matching = new ArrayList<DownloadRecord>();
        synchronized (RECORDS) {
            for (DownloadRecord record : RECORDS.values()) {
                if (filterIds != null && filterIds.length > 0 && !containsId(filterIds, record.id)) {
                    continue;
                }
                if (filterStatus != null && filterStatus != 0 && (record.status & filterStatus) == 0) {
                    continue;
                }
                matching.add(record);
            }
        }
        if (matching.isEmpty() && !Offline.isOffline()) {
            return manager.query(query);
        }
        MatrixCursor cursor = new MatrixCursor(CURSOR_COLUMNS, matching.size());
        for (DownloadRecord record : matching) {
            cursor.addRow(new Object[] {
                record.id,
                record.title,
                record.description,
                record.uri,
                record.mimeType,
                record.totalBytes,
                Uri.fromFile(record.destination).toString(),
                record.destination.getAbsolutePath(),
                record.status,
                record.reason,
                record.downloadedBytes,
                record.lastModified,
            });
        }
        return cursor;
    }

    /** Redirect target for `DownloadManager.openDownloadedFile(long)`. */
    public static ParcelFileDescriptor openDownloadedFile(DownloadManager manager, long id)
            throws FileNotFoundException {
        DownloadRecord record;
        synchronized (RECORDS) {
            record = RECORDS.get(id);
        }
        if (record != null && record.destination.isFile()) {
            return ParcelFileDescriptor.open(record.destination, ParcelFileDescriptor.MODE_READ_ONLY);
        }
        return manager.openDownloadedFile(id);
    }

    /** Redirect target for `DownloadManager.getUriForDownloadedFile(long)`. */
    public static Uri getUriForDownloadedFile(DownloadManager manager, long id) {
        DownloadRecord record;
        synchronized (RECORDS) {
            record = RECORDS.get(id);
        }
        if (record != null && record.destination.isFile()) {
            return Uri.fromFile(record.destination);
        }
        return manager.getUriForDownloadedFile(id);
    }

    /** Redirect target for `DownloadManager.remove(long...)`. */
    public static int remove(DownloadManager manager, long... ids) {
        if (ids == null || ids.length == 0) {
            return 0;
        }
        int removed = 0;
        List<Long> remaining = new ArrayList<Long>();
        synchronized (RECORDS) {
            for (long id : ids) {
                DownloadRecord record = RECORDS.remove(id);
                if (record != null) {
                    record.destination.delete();
                    removed++;
                } else {
                    remaining.add(id);
                }
            }
        }
        if (!remaining.isEmpty() && !Offline.isOffline()) {
            long[] forward = new long[remaining.size()];
            for (int i = 0; i < remaining.size(); i++) {
                forward[i] = remaining.get(i);
            }
            removed += manager.remove(forward);
        }
        return removed;
    }

    private static void runDownload(DownloadRecord record) {
        try {
            File parent = record.destination.getParentFile();
            if (parent != null) {
                parent.mkdirs();
            }
            byte[] data;
            String contentType = record.mimeType;
            if (Offline.isOffline()) {
                URL url = new URL(record.uri);
                byte[] raw = Offline.answer(
                        url.getProtocol(),
                        url.getHost(),
                        url.getPort(),
                        "GET",
                        OfflineHttpWire.requestTarget(url),
                        new String[0],
                        new byte[0]);
                if (raw == null) {
                    markFailed(record, DownloadManager.ERROR_HTTP_DATA_ERROR);
                    return;
                }
                OfflineHttpWire.ParsedResponse parsed = OfflineHttpWire.parse(raw);
                if (parsed.statusCode < 200 || parsed.statusCode >= 300) {
                    markFailed(record, parsed.statusCode);
                    return;
                }
                data = parsed.body;
                String parsedType = parsed.firstHeader("Content-Type");
                if (parsedType != null) {
                    contentType = parsedType;
                }
            } else {
                Offline.enterInternal();
                HttpURLConnection connection = null;
                try {
                    URL url = new URL(record.uri);
                    connection = (HttpURLConnection) url.openConnection();
                    connection.setInstanceFollowRedirects(true);
                    int status = connection.getResponseCode();
                    if (status < 200 || status >= 300) {
                        markFailed(record, status);
                        return;
                    }
                    InputStream stream = connection.getInputStream();
                    try {
                        data = OfflineHttpWire.readAll(stream);
                    } finally {
                        if (stream != null) {
                            stream.close();
                        }
                    }
                    if (connection.getContentType() != null) {
                        contentType = connection.getContentType();
                    }
                    String[] responseHeaders = OfflineHttpWire.flattenHeaders(connection.getHeaderFields());
                    Offline.record(
                            url.getProtocol(),
                            url.getHost(),
                            url.getPort(),
                            "GET",
                            OfflineHttpWire.requestTarget(url),
                            new String[0],
                            new byte[0],
                            status,
                            responseHeaders,
                            data);
                } finally {
                    if (connection != null) {
                        connection.disconnect();
                    }
                    Offline.leaveInternal();
                }
            }
            File tempFile = new File(record.destination.getAbsolutePath() + ".tmp");
            FileOutputStream output = new FileOutputStream(tempFile);
            try {
                output.write(data);
                output.getFD().sync();
            } finally {
                output.close();
            }
            if (!tempFile.renameTo(record.destination)) {
                tempFile.delete();
                markFailed(record, DownloadManager.ERROR_FILE_ERROR);
                return;
            }
            record.mimeType = contentType;
            record.totalBytes = data.length;
            record.downloadedBytes = data.length;
            record.status = DownloadManager.STATUS_SUCCESSFUL;
            record.reason = 0;
            record.lastModified = System.currentTimeMillis();
            notifyComplete(record.id);
        } catch (Throwable failure) {
            markFailed(record, DownloadManager.ERROR_UNKNOWN);
        }
    }

    private static void markFailed(DownloadRecord record, int reason) {
        record.status = DownloadManager.STATUS_FAILED;
        record.reason = reason;
        record.lastModified = System.currentTimeMillis();
        notifyComplete(record.id);
    }

    private static void notifyComplete(long id) {
        Context context = Offline.context();
        if (context == null) {
            return;
        }
        try {
            Intent intent = new Intent(DownloadManager.ACTION_DOWNLOAD_COMPLETE);
            intent.putExtra(DownloadManager.EXTRA_DOWNLOAD_ID, id);
            intent.setPackage(context.getPackageName());
            context.sendBroadcast(intent);
        } catch (Throwable ignored) {
        }
    }

    private static File resolveDestination(long id, Uri sourceUri, Uri destinationUri) {
        if (destinationUri != null && "file".equalsIgnoreCase(destinationUri.getScheme())) {
            String path = destinationUri.getPath();
            if (path != null && !path.isEmpty()) {
                return new File(path);
            }
        }
        Context context = Offline.context();
        File base = context != null ? new File(context.getFilesDir(), "gamebridge-offline/downloads") : new File("/tmp");
        String fileName = sourceUri.getLastPathSegment();
        if (fileName == null || fileName.isEmpty()) {
            fileName = "download-" + id + ".bin";
        }
        return new File(base, id + "-" + fileName);
    }

    private static boolean containsId(long[] list, long target) {
        for (long item : list) {
            if (item == target) {
                return true;
            }
        }
        return false;
    }

    @SuppressWarnings("unchecked")
    private static <T> T readField(Object instance, String fieldName, Class<T> type) {
        if (instance == null) {
            return null;
        }
        Class<?> cursor = instance.getClass();
        while (cursor != null) {
            try {
                Field field = cursor.getDeclaredField(fieldName);
                field.setAccessible(true);
                Object value = field.get(instance);
                return type.isInstance(value) ? (T) value : null;
            } catch (Throwable ignored) {
                cursor = cursor.getSuperclass();
            }
        }
        return null;
    }

    private OfflineDownloadManager() {
    }
}
