/*
 * OfflineShadedMsebera: DEX redirect targets for shaded Apache `cz.msebera.android.httpclient`.
 *
 * Used by converted games embedding `cz.msebera.android.httpclient` (newer LoopJ android-async-http
 * releases). Shares all reflective capture and response construction logic with `OfflineShadedBoye`.
 *
 * Main parts, in order: the 4 `execute(...)` redirect methods and the typed original-call delegate.
 */
package dev.braxten.gamebridge;

import cz.msebera.android.httpclient.HttpHost;
import cz.msebera.android.httpclient.HttpRequest;
import cz.msebera.android.httpclient.HttpResponse;
import cz.msebera.android.httpclient.client.HttpClient;
import cz.msebera.android.httpclient.client.methods.HttpUriRequest;
import cz.msebera.android.httpclient.protocol.HttpContext;
import java.io.IOException;
import java.net.UnknownHostException;

/**
 * Shaded Apache (`cz.msebera.android.httpclient`) request-boundary adapter.
 */
public final class OfflineShadedMsebera {
    private static final String PREFIX = "cz.msebera.android.httpclient";

    public static HttpResponse execute(HttpClient client, HttpUriRequest request) throws IOException {
        return handle(client, null, request, null);
    }

    public static HttpResponse execute(HttpClient client, HttpUriRequest request, HttpContext context)
            throws IOException {
        return handle(client, null, request, context);
    }

    public static HttpResponse execute(HttpClient client, HttpHost target, HttpRequest request) throws IOException {
        return handle(client, target, request, null);
    }

    public static HttpResponse execute(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            HttpContext context)
            throws IOException {
        return handle(client, target, request, context);
    }

    private static HttpResponse handle(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            HttpContext context)
            throws IOException {
        if (!Offline.isActive() || Offline.isInternal()) {
            return invokeOriginal(client, target, request, context);
        }
        String[] coordinates = OfflineShadedBoye.extractCoordinates(target, request);
        String scheme = coordinates[0];
        String host = coordinates[1];
        int port = Integer.parseInt(coordinates[2]);
        String method = coordinates[3];
        String targetUri = coordinates[4];
        String[] requestHeaders = OfflineShadedBoye.readHeaders(request);
        byte[] requestBody = OfflineShadedBoye.readAndRewrapEntity(PREFIX, request);

        if (Offline.isOffline()) {
            byte[] raw = Offline.answer(scheme, host, port, method, targetUri, requestHeaders, requestBody);
            if (raw == null) {
                throw new UnknownHostException(host);
            }
            return (HttpResponse) OfflineShadedBoye.buildShadedResponse(PREFIX, OfflineHttpWire.parse(raw));
        }

        Offline.enterInternal();
        try {
            HttpResponse response = invokeOriginal(client, target, request, context);
            OfflineShadedBoye.recordShadedResponse(
                    PREFIX,
                    scheme,
                    host,
                    port,
                    method,
                    targetUri,
                    requestHeaders,
                    requestBody,
                    response);
            return response;
        } finally {
            Offline.leaveInternal();
        }
    }

    private static HttpResponse invokeOriginal(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            HttpContext context)
            throws IOException {
        if (target == null && context == null) {
            return client.execute((HttpUriRequest) request);
        }
        if (target == null) {
            return client.execute((HttpUriRequest) request, context);
        }
        if (context == null) {
            return client.execute(target, request);
        }
        return client.execute(target, request, context);
    }

    private OfflineShadedMsebera() {
    }
}
