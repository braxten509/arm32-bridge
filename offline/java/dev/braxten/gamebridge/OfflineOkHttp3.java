/*
 * OfflineOkHttp3: DEX call redirect targets for OkHttp 3 and OkHttp 4 (`okhttp3.*`).
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs` when a game
 * uses OkHttp 3/4, Retrofit 2, Glide, Picasso, Coil, or Apollo. Hooks `OkHttpClient$Builder.build()`,
 * `OkHttpClient.newBuilder()`, and `OkHttpClient.newCall()` so cloned clients keep the interceptor.
 *
 * Keeps real TLS and certificate pinning intact in Record mode, and answers above TLS with zero
 * sockets in Offline Play mode.
 *
 * Main parts, in order: `build()`, `newBuilder()`, `newCall()`, interceptor attachment, and
 * `OfflineInterceptor3` supporting both OkHttp 3 Java and OkHttp 4 Kotlin signatures.
 */
package dev.braxten.gamebridge;

import java.io.IOException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.UnknownHostException;
import java.util.List;
import okhttp3.Call;
import okhttp3.Headers;
import okhttp3.HttpUrl;
import okhttp3.Interceptor;
import okhttp3.MediaType;
import okhttp3.OkHttpClient;
import okhttp3.Protocol;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * Request-boundary OkHttp 3/4 adapter handling cloned clients, streaming bodies, cancellation,
 * real TLS pinning in Record mode, and zero-socket above-TLS replay in Offline Play mode.
 */
public final class OfflineOkHttp3 {
    private static final Interceptor SHARED_INTERCEPTOR = new OfflineInterceptor3();

    /** Redirect target for `okhttp3.OkHttpClient$Builder.build()`. */
    public static OkHttpClient build(OkHttpClient.Builder builder) {
        if (builder != null && Offline.isActive() && !Offline.isInternal()) {
            attachToBuilder(builder);
        }
        return builder.build();
    }

    /** Redirect target for `okhttp3.OkHttpClient.newBuilder()`. */
    public static OkHttpClient.Builder newBuilder(OkHttpClient client) {
        OkHttpClient.Builder builder = client.newBuilder();
        if (builder != null && Offline.isActive() && !Offline.isInternal()) {
            attachToBuilder(builder);
        }
        return builder;
    }

    /** Redirect target for `okhttp3.OkHttpClient.newCall(Request)`. */
    public static Call newCall(OkHttpClient client, Request request) {
        if (client == null || !Offline.isActive() || Offline.isInternal()) {
            return client.newCall(request);
        }
        if (!hasInterceptor(client)) {
            OkHttpClient.Builder builder = client.newBuilder();
            attachToBuilder(builder);
            return builder.build().newCall(request);
        }
        return client.newCall(request);
    }

    private static boolean hasInterceptor(OkHttpClient client) {
        try {
            List<Interceptor> list = client.interceptors();
            return list != null && list.contains(SHARED_INTERCEPTOR);
        } catch (Throwable ignored) {
            return false;
        }
    }

    private static void attachToBuilder(OkHttpClient.Builder builder) {
        try {
            List<Interceptor> list = builder.interceptors();
            if (list != null && !list.contains(SHARED_INTERCEPTOR)) {
                list.add(0, SHARED_INTERCEPTOR);
            }
        } catch (Throwable ignored) {
            try {
                builder.addInterceptor(SHARED_INTERCEPTOR);
            } catch (Throwable secondFailure) {
            }
        }
    }

    private static final class OfflineInterceptor3 implements Interceptor {
        @Override
        public Response intercept(Chain chain) throws IOException {
            Request request = chain.request();
            if (!Offline.isActive() || Offline.isInternal()) {
                return chain.proceed(request);
            }
            HttpUrl httpUrl = request.url();
            URL url = httpUrl != null ? httpUrl.url() : null;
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
                        .body(createResponseBody(mediaType, bytes))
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
            MediaType mediaType = parseMediaType(contentType);
            builder.body(createResponseBody(mediaType, parsed.body));
            return builder.build();
        }

        private static MediaType parseMediaType(String value) {
            if (value == null || value.isEmpty()) {
                return null;
            }
            try {
                return MediaType.parse(value);
            } catch (Throwable ignored) {
                return null;
            }
        }

        private static ResponseBody createResponseBody(MediaType mediaType, byte[] bytes) {
            try {
                Method create = ResponseBody.class.getMethod("create", MediaType.class, byte[].class);
                return (ResponseBody) create.invoke(null, mediaType, bytes);
            } catch (Throwable ignored) {
            }
            try {
                Method createSwapped = ResponseBody.class.getMethod("create", byte[].class, MediaType.class);
                return (ResponseBody) createSwapped.invoke(null, bytes, mediaType);
            } catch (Throwable ignored) {
            }
            return ResponseBody.create(mediaType, bytes);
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

    private OfflineOkHttp3() {
    }
}
