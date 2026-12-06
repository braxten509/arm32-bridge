/*
 * OfflineShadedBoye: DEX redirect targets for shaded Apache `ch.boye.httpclientandroidlib` clients.
 *
 * Used by converted games that embed `ch.boye.httpclientandroidlib` (LoopJ android-async-http and
 * older Android libraries). Compiled against build-time stub interfaces in `tools/build-offline-dex.sh`
 * so Dalvik bytecode verification passes cleanly and the game's real shaded classes are used at runtime.
 *
 * Main parts, in order: the 4 `execute(...)` entry points and the shared reflective capture/replay bridge.
 */
package dev.braxten.gamebridge;

import ch.boye.httpclientandroidlib.HttpHost;
import ch.boye.httpclientandroidlib.HttpRequest;
import ch.boye.httpclientandroidlib.HttpResponse;
import ch.boye.httpclientandroidlib.client.HttpClient;
import ch.boye.httpclientandroidlib.client.methods.HttpUriRequest;
import ch.boye.httpclientandroidlib.protocol.HttpContext;
import java.io.IOException;
import java.io.InputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.net.URI;
import java.net.UnknownHostException;

/**
 * Shaded Apache (`ch.boye.httpclientandroidlib`) request-boundary adapter.
 */
public final class OfflineShadedBoye {
    private static final String PREFIX = "ch.boye.httpclientandroidlib";

    public static HttpResponse execute(HttpClient client, HttpUriRequest request) throws IOException {
        return (HttpResponse) handle(client, null, request, null);
    }

    public static HttpResponse execute(HttpClient client, HttpUriRequest request, HttpContext context)
            throws IOException {
        return (HttpResponse) handle(client, null, request, context);
    }

    public static HttpResponse execute(HttpClient client, HttpHost target, HttpRequest request) throws IOException {
        return (HttpResponse) handle(client, target, request, null);
    }

    public static HttpResponse execute(
            HttpClient client,
            HttpHost target,
            HttpRequest request,
            HttpContext context)
            throws IOException {
        return (HttpResponse) handle(client, target, request, context);
    }

    static Object handle(Object client, Object target, Object request, Object context) throws IOException {
        if (!Offline.isActive() || Offline.isInternal()) {
            return invokeOriginal(client, target, request, context);
        }
        String[] coordinates = extractCoordinates(target, request);
        String scheme = coordinates[0];
        String host = coordinates[1];
        int port = Integer.parseInt(coordinates[2]);
        String method = coordinates[3];
        String targetUri = coordinates[4];
        String[] requestHeaders = readHeaders(request);
        byte[] requestBody = readAndRewrapEntity(PREFIX, request);

        if (Offline.isOffline()) {
            byte[] raw = Offline.answer(scheme, host, port, method, targetUri, requestHeaders, requestBody);
            if (raw == null) {
                throw new UnknownHostException(host);
            }
            return buildShadedResponse(PREFIX, OfflineHttpWire.parse(raw));
        }

        Offline.enterInternal();
        try {
            Object response = invokeOriginal(client, target, request, context);
            recordShadedResponse(PREFIX, scheme, host, port, method, targetUri, requestHeaders, requestBody, response);
            return response;
        } finally {
            Offline.leaveInternal();
        }
    }

    static Object invokeOriginal(Object client, Object target, Object request, Object context) throws IOException {
        try {
            if (target == null && context == null) {
                return ((HttpClient) client).execute((HttpUriRequest) request);
            }
            if (target == null) {
                return ((HttpClient) client).execute((HttpUriRequest) request, (HttpContext) context);
            }
            if (context == null) {
                return ((HttpClient) client).execute((HttpHost) target, (HttpRequest) request);
            }
            return ((HttpClient) client).execute((HttpHost) target, (HttpRequest) request, (HttpContext) context);
        } catch (IOException error) {
            throw error;
        } catch (Throwable failure) {
            throw new IOException("shaded Apache execute failed: " + failure, failure);
        }
    }

    static String[] extractCoordinates(Object target, Object request) {
        String scheme = "http";
        String host = "";
        int port = -1;
        String method = "GET";
        String uriText = "/";
        try {
            if (target != null) {
                Object schemeValue = target.getClass().getMethod("getSchemeName").invoke(target);
                Object hostValue = target.getClass().getMethod("getHostName").invoke(target);
                Object portValue = target.getClass().getMethod("getPort").invoke(target);
                if (schemeValue != null) {
                    scheme = schemeValue.toString();
                }
                if (hostValue != null) {
                    host = hostValue.toString();
                }
                if (portValue instanceof Integer) {
                    port = (Integer) portValue;
                }
            }
            Object line = request.getClass().getMethod("getRequestLine").invoke(request);
            if (line != null) {
                Object methodValue = line.getClass().getMethod("getMethod").invoke(line);
                Object lineUri = line.getClass().getMethod("getUri").invoke(line);
                if (methodValue != null) {
                    method = methodValue.toString();
                }
                if (lineUri != null) {
                    uriText = lineUri.toString();
                }
            }
            if (host.isEmpty()) {
                Method getUri = request.getClass().getMethod("getURI");
                URI parsed = (URI) getUri.invoke(request);
                if (parsed != null) {
                    if (parsed.getScheme() != null) {
                        scheme = parsed.getScheme();
                    }
                    if (parsed.getHost() != null) {
                        host = parsed.getHost();
                    }
                    port = parsed.getPort();
                }
            }
        } catch (Throwable ignored) {
        }
        return new String[] {scheme, host, Integer.toString(port), method, uriText};
    }

    static String[] readHeaders(Object message) {
        try {
            Object[] all = (Object[]) message.getClass().getMethod("getAllHeaders").invoke(message);
            if (all == null || all.length == 0) {
                return new String[0];
            }
            String[] lines = new String[all.length];
            for (int i = 0; i < all.length; i++) {
                Object name = all[i].getClass().getMethod("getName").invoke(all[i]);
                Object value = all[i].getClass().getMethod("getValue").invoke(all[i]);
                lines[i] = name + ": " + value;
            }
            return lines;
        } catch (Throwable ignored) {
            return new String[0];
        }
    }

    static byte[] readAndRewrapEntity(String prefix, Object container) {
        try {
            Method getEntity = container.getClass().getMethod("getEntity");
            Object entity = getEntity.invoke(container);
            if (entity == null) {
                return new byte[0];
            }
            InputStream stream = (InputStream) entity.getClass().getMethod("getContent").invoke(entity);
            byte[] bytes = OfflineHttpWire.readAll(stream);
            if (stream != null) {
                stream.close();
            }
            Class<?> byteArrayEntityClass = Class.forName(prefix + ".entity.ByteArrayEntity");
            Object replayable = byteArrayEntityClass.getConstructor(byte[].class).newInstance((Object) bytes);
            Object contentType = entity.getClass().getMethod("getContentType").invoke(entity);
            if (contentType != null) {
                Class<?> headerClass = Class.forName(prefix + ".Header");
                byteArrayEntityClass.getMethod("setContentType", headerClass).invoke(replayable, contentType);
            }
            Class<?> entityInterface = Class.forName(prefix + ".HttpEntity");
            container.getClass().getMethod("setEntity", entityInterface).invoke(container, replayable);
            return bytes;
        } catch (Throwable ignored) {
            return new byte[0];
        }
    }

    static void recordShadedResponse(
            String prefix,
            String scheme,
            String host,
            int port,
            String method,
            String targetUri,
            String[] requestHeaders,
            byte[] requestBody,
            Object response) {
        if (response == null) {
            return;
        }
        int status = 200;
        try {
            Object statusLine = response.getClass().getMethod("getStatusLine").invoke(response);
            if (statusLine != null) {
                Object code = statusLine.getClass().getMethod("getStatusCode").invoke(statusLine);
                if (code instanceof Integer) {
                    status = (Integer) code;
                }
            }
        } catch (Throwable ignored) {
        }
        String[] responseHeaders = readHeaders(response);
        byte[] responseBody = readAndRewrapEntity(prefix, response);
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
    }

    static Object buildShadedResponse(String prefix, OfflineHttpWire.ParsedResponse parsed) throws IOException {
        try {
            Class<?> httpVersionClass = Class.forName(prefix + ".HttpVersion");
            Object http11 = httpVersionClass.getField("HTTP_1_1").get(null);
            Class<?> protocolVersionClass = Class.forName(prefix + ".ProtocolVersion");
            Class<?> statusLineInterface = Class.forName(prefix + ".StatusLine");
            Class<?> basicStatusLineClass = Class.forName(prefix + ".message.BasicStatusLine");
            Constructor<?> statusCtor = basicStatusLineClass.getConstructor(
                    protocolVersionClass, int.class, String.class);
            Object statusLine = statusCtor.newInstance(http11, parsed.statusCode, parsed.statusMessage);
            Class<?> basicResponseClass = Class.forName(prefix + ".message.BasicHttpResponse");
            Object response = basicResponseClass.getConstructor(statusLineInterface).newInstance(statusLine);
            Method addHeader = basicResponseClass.getMethod("addHeader", String.class, String.class);
            for (int i = 0; i < parsed.headerNames.size(); i++) {
                addHeader.invoke(response, parsed.headerNames.get(i), parsed.headerValues.get(i));
            }
            Class<?> byteArrayEntityClass = Class.forName(prefix + ".entity.ByteArrayEntity");
            Object entity = byteArrayEntityClass.getConstructor(byte[].class).newInstance((Object) parsed.body);
            String contentType = parsed.firstHeader("Content-Type");
            if (contentType != null) {
                byteArrayEntityClass.getMethod("setContentType", String.class).invoke(entity, contentType);
            }
            Class<?> entityInterface = Class.forName(prefix + ".HttpEntity");
            basicResponseClass.getMethod("setEntity", entityInterface).invoke(response, entity);
            return response;
        } catch (Throwable failure) {
            throw new IOException("failed to construct shaded Apache response: " + failure, failure);
        }
    }

    private OfflineShadedBoye() {
    }
}
