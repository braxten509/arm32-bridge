/*
 * OfflineApache: DEX call redirect targets for Apache `HttpClient.execute(...)` (all 8 overloads).
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs` (replacing
 * the old in-place string rename). Covers `HttpClient` interface calls (`invoke-interface`),
 * `DefaultHttpClient`, `AbstractHttpClient`, `AndroidHttpClient`, and custom subclasses.
 *
 * Main parts, in order: the 8 public `execute(...)` redirect methods, Record-mode live capture
 * helper, Offline-mode vault responder, and Apache header/entity conversion helpers.
 */
package dev.braxten.gamebridge;

import java.io.IOException;
import java.net.URI;
import java.net.UnknownHostException;
import org.apache.http.Header;
import org.apache.http.HttpEntity;
import org.apache.http.HttpEntityEnclosingRequest;
import org.apache.http.HttpHost;
import org.apache.http.HttpRequest;
import org.apache.http.HttpResponse;
import org.apache.http.HttpVersion;
import org.apache.http.client.HttpClient;
import org.apache.http.client.ResponseHandler;
import org.apache.http.client.methods.HttpUriRequest;
import org.apache.http.entity.ByteArrayEntity;
import org.apache.http.message.BasicHttpResponse;
import org.apache.http.message.BasicStatusLine;
import org.apache.http.protocol.HttpContext;
import org.apache.http.util.EntityUtils;

/**
 * Request-boundary Apache `HttpClient` adapter for Off, Record, and Offline Play modes.
 */
public final class OfflineApache {
    public static HttpResponse execute(HttpClient client, HttpUriRequest request) throws IOException {
        return executeUri(client, request, null);
    }

    public static HttpResponse execute(HttpClient client, HttpUriRequest request, HttpContext context)
            throws IOException {
        return executeUri(client, request, context);
    }

    public static HttpResponse execute(HttpClient client, HttpHost target, HttpRequest request) throws IOException {
        return executeHost(client, target, request, null);
    }

    public static HttpResponse execute(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            HttpContext context)
            throws IOException {
        return executeHost(client, target, request, context);
    }

    public static <T> T execute(
            HttpClient client,
            HttpUriRequest request,
            ResponseHandler<? extends T> handler)
            throws IOException {
        HttpResponse response = executeUri(client, request, null);
        return handler.handleResponse(response);
    }

    public static <T> T execute(
            HttpClient client,
            HttpUriRequest request,
            ResponseHandler<? extends T> handler,
            HttpContext context)
            throws IOException {
        HttpResponse response = executeUri(client, request, context);
        return handler.handleResponse(response);
    }

    public static <T> T execute(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            ResponseHandler<? extends T> handler)
            throws IOException {
        HttpResponse response = executeHost(client, target, request, null);
        return handler.handleResponse(response);
    }

    public static <T> T execute(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            ResponseHandler<? extends T> handler,
            HttpContext context)
            throws IOException {
        HttpResponse response = executeHost(client, target, request, context);
        return handler.handleResponse(response);
    }

    private static HttpResponse executeUri(HttpClient client, HttpUriRequest request, HttpContext context)
            throws IOException {
        if (!Offline.isActive() || Offline.isInternal()) {
            return context == null ? client.execute(request) : client.execute(request, context);
        }
        URI uri = request.getURI();
        String scheme = uri != null && uri.getScheme() != null ? uri.getScheme() : "http";
        String host = uri != null && uri.getHost() != null ? uri.getHost() : "";
        int port = uri != null ? uri.getPort() : -1;
        String targetUri = request.getRequestLine() != null
                ? request.getRequestLine().getUri()
                : (uri != null ? uri.toString() : "/");
        if (Offline.isOffline()) {
            return answerOffline(scheme, host, port, request, targetUri);
        }
        byte[] requestBody = captureRequestBody(request);
        String[] requestHeaders = flattenApacheHeaders(request.getAllHeaders());
        Offline.enterInternal();
        try {
            HttpResponse response = context == null ? client.execute(request) : client.execute(request, context);
            return recordLiveResponse(scheme, host, port, request, targetUri, requestHeaders, requestBody, response);
        } finally {
            Offline.leaveInternal();
        }
    }

    private static HttpResponse executeHost(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            HttpContext context)
            throws IOException {
        if (!Offline.isActive() || Offline.isInternal()) {
            return context == null ? client.execute(target, request) : client.execute(target, request, context);
        }
        String scheme = target != null && target.getSchemeName() != null ? target.getSchemeName() : "http";
        String host = target != null && target.getHostName() != null ? target.getHostName() : "";
        int port = target != null ? target.getPort() : -1;
        String targetUri = request.getRequestLine() != null ? request.getRequestLine().getUri() : "/";
        if (Offline.isOffline()) {
            return answerOffline(scheme, host, port, request, targetUri);
        }
        byte[] requestBody = captureRequestBody(request);
        String[] requestHeaders = flattenApacheHeaders(request.getAllHeaders());
        Offline.enterInternal();
        try {
            HttpResponse response = context == null
                    ? client.execute(target, request)
                    : client.execute(target, request, context);
            return recordLiveResponse(scheme, host, port, request, targetUri, requestHeaders, requestBody, response);
        } finally {
            Offline.leaveInternal();
        }
    }

    private static HttpResponse answerOffline(
            String scheme,
            String host,
            int port,
            HttpRequest request,
            String targetUri)
            throws IOException {
        String method = request.getRequestLine() != null ? request.getRequestLine().getMethod() : "GET";
        String[] headers = flattenApacheHeaders(request.getAllHeaders());
        byte[] body = captureRequestBody(request);
        byte[] raw = Offline.answer(scheme, host, port, method, targetUri, headers, body);
        if (raw == null) {
            throw new UnknownHostException(host);
        }
        return buildApacheResponse(OfflineHttpWire.parse(raw));
    }

    private static HttpResponse recordLiveResponse(
            String scheme,
            String host,
            int port,
            HttpRequest request,
            String targetUri,
            String[] requestHeaders,
            byte[] requestBody,
            HttpResponse response)
            throws IOException {
        if (response == null) {
            return null;
        }
        int status = response.getStatusLine() != null ? response.getStatusLine().getStatusCode() : 200;
        String[] responseHeaders = flattenApacheHeaders(response.getAllHeaders());
        byte[] responseBody = new byte[0];
        HttpEntity entity = response.getEntity();
        if (entity != null) {
            Header contentType = entity.getContentType();
            Header contentEncoding = entity.getContentEncoding();
            responseBody = EntityUtils.toByteArray(entity);
            ByteArrayEntity replayable = new ByteArrayEntity(responseBody);
            if (contentType != null) {
                replayable.setContentType(contentType);
            }
            if (contentEncoding != null) {
                replayable.setContentEncoding(contentEncoding);
            }
            response.setEntity(replayable);
        }
        String method = request.getRequestLine() != null ? request.getRequestLine().getMethod() : "GET";
        Offline.record(
                scheme,
                host,
                port,
                method,
                targetUri,
                requestHeaders,
                requestBody,
                status,
                responseHeaders,
                responseBody);
        return response;
    }

    private static byte[] captureRequestBody(HttpRequest request) throws IOException {
        if (!(request instanceof HttpEntityEnclosingRequest)) {
            return new byte[0];
        }
        HttpEntityEnclosingRequest enclosing = (HttpEntityEnclosingRequest) request;
        HttpEntity entity = enclosing.getEntity();
        if (entity == null) {
            return new byte[0];
        }
        Header contentType = entity.getContentType();
        Header contentEncoding = entity.getContentEncoding();
        byte[] body = EntityUtils.toByteArray(entity);
        ByteArrayEntity replayable = new ByteArrayEntity(body);
        if (contentType != null) {
            replayable.setContentType(contentType);
        }
        if (contentEncoding != null) {
            replayable.setContentEncoding(contentEncoding);
        }
        enclosing.setEntity(replayable);
        return body;
    }

    private static String[] flattenApacheHeaders(Header[] all) {
        if (all == null || all.length == 0) {
            return new String[0];
        }
        String[] lines = new String[all.length];
        for (int i = 0; i < all.length; i++) {
            lines[i] = all[i].getName() + ": " + all[i].getValue();
        }
        return lines;
    }

    private static HttpResponse buildApacheResponse(OfflineHttpWire.ParsedResponse parsed) {
        BasicHttpResponse response = new BasicHttpResponse(
                new BasicStatusLine(HttpVersion.HTTP_1_1, parsed.statusCode, parsed.statusMessage));
        for (int i = 0; i < parsed.headerNames.size(); i++) {
            response.addHeader(parsed.headerNames.get(i), parsed.headerValues.get(i));
        }
        ByteArrayEntity entity = new ByteArrayEntity(parsed.body);
        String contentType = parsed.firstHeader("Content-Type");
        if (contentType != null) {
            entity.setContentType(contentType);
        }
        String contentEncoding = parsed.firstHeader("Content-Encoding");
        if (contentEncoding != null) {
            entity.setContentEncoding(contentEncoding);
        }
        response.setEntity(entity);
        return response;
    }

    private OfflineApache() {
    }
}
