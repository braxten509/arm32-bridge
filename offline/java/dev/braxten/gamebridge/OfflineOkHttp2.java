/*
 * OfflineOkHttp2: DEX call redirect targets for OkHttp 2 (`com.squareup.okhttp.*`).
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs` when a game
 * uses OkHttp 2. Attaches a deduplicated application interceptor that captures above TLS in Record
 * mode and replays from the offline vault with zero sockets in Offline Play mode.
 *
 * Main parts, in order: `newCall()` redirect, interceptor registration, and `OfflineInterceptor2`.
 */
package dev.braxten.gamebridge;

import com.squareup.okhttp.Call;
import com.squareup.okhttp.Headers;
import com.squareup.okhttp.Interceptor;
import com.squareup.okhttp.MediaType;
import com.squareup.okhttp.OkHttpClient;
import com.squareup.okhttp.Protocol;
import com.squareup.okhttp.Request;
import com.squareup.okhttp.RequestBody;
import com.squareup.okhttp.Response;
import com.squareup.okhttp.ResponseBody;
import java.io.IOException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.UnknownHostException;
import java.util.List;

/**
 * Request-boundary OkHttp 2 adapter handling Record capture and Offline Play replay above TLS.
 */
public final class OfflineOkHttp2 {
    private static final Interceptor SHARED_INTERCEPTOR = new OfflineInterceptor2();

    /** Redirect target for `com.squareup.okhttp.OkHttpClient.newCall(Request)`. */
    public static Call newCall(OkHttpClient client, Request request) {
        if (client != null && Offline.isActive() && !Offline.isInternal()) {
            ensureInterceptor(client);
        }
        return client.newCall(request);
    }

    private static void ensureInterceptor(OkHttpClient client) {
        try {
            List<Interceptor> interceptors = client.interceptors();
            if (interceptors != null && !interceptors.contains(SHARED_INTERCEPTOR)) {
                interceptors.add(0, SHARED_INTERCEPTOR);
            }
        } catch (Throwable ignored) {
        }
    }

    private static final class OfflineInterceptor2 implements Interceptor {
        @Override
        public Response intercept(Chain chain) throws IOException {
            Request request = chain.request();
            if (!Offline.isActive() || Offline.isInternal()) {
                return chain.proceed(request);
            }
            URL url = request.url();
            String scheme = url != null ? url.getProtocol() : "https";
            String host = url != null ? url.getHost() : "";
            int port = url != null ? url.getPort() : -1;
            String targetUri = url != null ? OfflineHttpWire.requestTarget(url) : "/";
            String method = request.method();
            String[] requestHeaders = flattenHeaders(request.headers());
            byte[] requestBody = readRequestBody(request.body());

            if (Offline.isOffline()) {
                byte[] raw = Offline.answer(scheme, host, port, method, targetUri, requestHeaders, requestBody);
                if (raw == null) {
                    throw new UnknownHostException(host);
                }
                return buildResponse(request, OfflineHttpWire.parse(raw));
            }

            Offline.enterInternal();
            try {
                Response live = chain.proceed(request);
                ResponseBody body = live.body();
                byte[] bytes = body != null ? body.bytes() : new byte[0];
                MediaType mediaType = body != null ? body.contentType() : null;
                String[] responseHeaders = flattenHeaders(live.headers());
                Offline.record(
                        scheme,
                        host,
                        port,
                        method,
                        targetUri,
                        requestHeaders,
                        requestBody,
                        live.code(),
                        responseHeaders,
                        bytes);
                return live.newBuilder()
                        .body(ResponseBody.create(mediaType, bytes))
                        .build();
            } finally {
                Offline.leaveInternal();
            }
        }

        private static Response buildResponse(Request request, OfflineHttpWire.ParsedResponse parsed) {
            Response.Builder builder = new Response.Builder()
                    .request(request)
                    .protocol(Protocol.HTTP_1_1)
                    .code(parsed.statusCode)
                    .message(parsed.statusMessage);
            for (int i = 0; i < parsed.headerNames.size(); i++) {
                builder.addHeader(parsed.headerNames.get(i), parsed.headerValues.get(i));
            }
            String contentType = parsed.firstHeader("Content-Type");
            MediaType mediaType = contentType != null ? MediaType.parse(contentType) : null;
            builder.body(ResponseBody.create(mediaType, parsed.body));
            return builder.build();
        }

        private static String[] flattenHeaders(Headers headers) {
            if (headers == null || headers.size() == 0) {
                return new String[0];
            }
            String[] lines = new String[headers.size()];
            for (int i = 0; i < headers.size(); i++) {
                lines[i] = headers.name(i) + ": " + headers.value(i);
            }
            return lines;
        }

        private static byte[] readRequestBody(RequestBody body) {
            if (body == null) {
                return new byte[0];
            }
            try {
                Class<?> bufferClass = Class.forName("okio.Buffer");
                Object buffer = bufferClass.getConstructor().newInstance();
                Class<?> sinkClass = Class.forName("okio.BufferedSink");
                Method writeTo = body.getClass().getMethod("writeTo", sinkClass);
                writeTo.invoke(body, buffer);
                return (byte[]) bufferClass.getMethod("readByteArray").invoke(buffer);
            } catch (Throwable ignored) {
                return new byte[0];
            }
        }
    }

    private OfflineOkHttp2() {
    }
}
