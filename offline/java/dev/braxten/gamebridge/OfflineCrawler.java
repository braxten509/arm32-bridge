/*
 * OfflineCrawler: resumable background catalog art downloader for Android games in Record mode.
 *
 * Started by `Offline.init()`, `Offline.record()`, and `GameBridgeOfflineProvider` (`start_crawl`).
 * Scans the game's APK once to skip bundled art, fetches pending catalog URLs with bounded
 * concurrency inside `Offline.enterInternal()`, and stores results into the shared Rust vault.
 *
 * Main parts, in order: thread-pool and pause state, `startIfPending()`, `pause()`, `isRunning()`,
 * worker batch loop, and single-URL HTTP fetch with redirect and size-quota safety.
 */
package dev.braxten.gamebridge;

import android.content.Context;
import android.util.Log;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicBoolean;
import org.json.JSONArray;

/**
 * Bounded-concurrency resumable background downloader draining `crawl_queue.json`.
 */
public final class OfflineCrawler {
    private static final String LOG_TAG = "arm32bridge";
    private static final int WORKER_THREADS = 2;
    private static final int BATCH_SIZE = 16;
    private static final int CONNECT_TIMEOUT_MS = 10000;
    private static final int READ_TIMEOUT_MS = 20000;
    private static final int MAX_REDIRECTS = 5;

    private static final AtomicBoolean RUNNING = new AtomicBoolean(false);
    private static final AtomicBoolean PAUSED = new AtomicBoolean(false);
    private static final AtomicBoolean APK_SCANNED = new AtomicBoolean(false);

    /** Returns true while the background art crawler loop is active. */
    public static boolean isRunning() {
        return RUNNING.get();
    }

    /** Pauses background crawling cleanly between URLs so the user can resume anytime. */
    public static void pause() {
        PAUSED.set(true);
    }

    /** Starts or resumes the background catalog crawler if pending items exist and mode is Record. */
    public static void startIfPending(Context context) {
        if (!Offline.isRecording()) {
            return;
        }
        PAUSED.set(false);
        if (!RUNNING.compareAndSet(false, true)) {
            return;
        }
        Thread coordinator = new Thread(new Runnable() {
            @Override
            public void run() {
                runCrawlerLoop();
            }
        }, "gb-offline-crawler");
        coordinator.setDaemon(true);
        coordinator.start();
    }

    private static void runCrawlerLoop() {
        ExecutorService pool = Executors.newFixedThreadPool(WORKER_THREADS);
        try {
            if (APK_SCANNED.compareAndSet(false, true)) {
                Offline.scanApkAssets();
            }
            while (!PAUSED.get() && Offline.isRecording()) {
                List<String> batch = parseBatch(Offline.popCrawlBatch(BATCH_SIZE));
                if (batch.isEmpty()) {
                    break;
                }
                List<Future<?>> tasks = new ArrayList<Future<?>>(batch.size());
                for (final String url : batch) {
                    tasks.add(pool.submit(new Runnable() {
                        @Override
                        public void run() {
                            if (!PAUSED.get() && Offline.isRecording()) {
                                fetchAndReport(url);
                            }
                        }
                    }));
                }
                for (Future<?> task : tasks) {
                    try {
                        task.get();
                    } catch (Throwable ignored) {
                    }
                }
            }
        } catch (Throwable failure) {
            Log.w(LOG_TAG, "[offline] crawler loop stopped: " + failure);
        } finally {
            pool.shutdownNow();
            RUNNING.set(false);
            OfflineLifecycle.onCrawlerFinished();
        }
    }

    private static void fetchAndReport(String urlText) {
        Offline.enterInternal();
        HttpURLConnection connection = null;
        try {
            URL current = new URL(urlText);
            int status = 0;
            String[] headers = new String[0];
            byte[] body = new byte[0];

            for (int hop = 0; hop <= MAX_REDIRECTS; hop++) {
                connection = (HttpURLConnection) current.openConnection();
                connection.setRequestMethod("GET");
                connection.setConnectTimeout(CONNECT_TIMEOUT_MS);
                connection.setReadTimeout(READ_TIMEOUT_MS);
                connection.setInstanceFollowRedirects(false);
                status = connection.getResponseCode();
                if (OfflineHttpWire.isRedirectStatus(status)) {
                    String location = connection.getHeaderField("Location");
                    connection.disconnect();
                    connection = null;
                    if (location == null || location.isEmpty()) {
                        break;
                    }
                    current = new URL(current, location);
                    continue;
                }
                headers = OfflineHttpWire.flattenHeaders(connection.getHeaderFields());
                if (status >= 200 && status < 300) {
                    InputStream stream = connection.getInputStream();
                    try {
                        body = OfflineHttpWire.readAll(stream);
                    } finally {
                        if (stream != null) {
                            stream.close();
                        }
                    }
                }
                break;
            }
            Offline.reportCrawlResult(urlText, status, headers, body, "");
        } catch (IOException error) {
            Offline.reportCrawlResult(urlText, 0, new String[0], new byte[0], error.toString());
        } catch (Throwable failure) {
            Offline.reportCrawlResult(urlText, 0, new String[0], new byte[0], failure.toString());
        } finally {
            if (connection != null) {
                try {
                    connection.disconnect();
                } catch (Throwable ignored) {
                }
            }
            Offline.leaveInternal();
        }
    }

    private static List<String> parseBatch(String jsonText) {
        List<String> urls = new ArrayList<String>();
        try {
            JSONArray array = new JSONArray(jsonText);
            for (int i = 0; i < array.length(); i++) {
                String url = array.optString(i, "");
                if (!url.isEmpty()) {
                    urls.add(url);
                }
            }
        } catch (Throwable ignored) {
        }
        return urls;
    }

    private OfflineCrawler() {
    }
}
