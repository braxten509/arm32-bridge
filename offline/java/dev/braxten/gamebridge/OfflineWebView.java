/*
 * OfflineWebView: DEX call redirect targets for Android `WebView` and `ServiceWorkerController`.
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs`. Wraps
 * `WebViewClient.shouldInterceptRequest` and `ServiceWorkerClient.shouldInterceptRequest` to
 * record and replay remote `http`/`https` pages while leaving local packaged resources
 * (`file:///android_asset/`, `file:///android_res/`, `blob:`, `data:`) untouched.
 *
 * Explicitly detects and logs Android WebView platform limits (hidden POST bodies and synthetic
 * 3xx redirects) into `diagnostics.json` rather than silently hiding failures.
 *
 * Main parts, in order: redirect targets (`setWebViewClient`, `loadUrl`, `loadDataWithBaseURL`,
 * `setServiceWorkerClient`), shared interception logic, and client wrapper subclasses.
 */
package dev.braxten.gamebridge;

import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Build;
import android.webkit.ServiceWorkerClient;
import android.webkit.ServiceWorkerController;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.Collections;
import java.util.HashMap;
import java.util.Map;
import java.util.WeakHashMap;

/**
 * In-app `WebView` and `ServiceWorkerClient` interception layer for Record and Offline Play modes.
 */
public final class OfflineWebView {
    private static final int MAX_REDIRECTS = 5;
    private static final Map<WebView, Boolean> ATTACHED_VIEWS =
            Collections.synchronizedMap(new WeakHashMap<WebView, Boolean>());

    /** Redirect target for `WebView.setWebViewClient(WebViewClient)`. */
    public static void setWebViewClient(WebView webView, WebViewClient client) {
        if (webView == null) {
            return;
        }
        if (!Offline.isActive()) {
            webView.setWebViewClient(client);
            return;
        }
        ATTACHED_VIEWS.put(webView, Boolean.TRUE);
        if (client instanceof OfflineWebViewClientWrapper) {
            webView.setWebViewClient(client);
        } else {
            webView.setWebViewClient(new OfflineWebViewClientWrapper(client));
        }
    }

    /** Redirect target for `WebView.loadUrl(String)`. */
    public static void loadUrl(WebView webView, String url) {
        ensureDefaultClient(webView);
        webView.loadUrl(url);
    }

    /** Redirect target for `WebView.loadUrl(String, Map)`. */
    public static void loadUrl(WebView webView, String url, Map<String, String> headers) {
        ensureDefaultClient(webView);
        webView.loadUrl(url, headers);
    }

    /** Redirect target for `WebView.loadDataWithBaseURL(...)`. */
    public static void loadDataWithBaseURL(
            WebView webView,
            String baseUrl,
            String data,
            String mimeType,
            String encoding,
            String historyUrl) {
        ensureDefaultClient(webView);
        webView.loadDataWithBaseURL(baseUrl, data, mimeType, encoding, historyUrl);
    }

    /** Redirect target for `ServiceWorkerController.setServiceWorkerClient(...)`. */
    public static void setServiceWorkerClient(ServiceWorkerController controller, ServiceWorkerClient client) {
        if (controller == null) {
            return;
        }
        if (!Offline.isActive() || Build.VERSION.SDK_INT < 24) {
            controller.setServiceWorkerClient(client);
            return;
        }
        controller.setServiceWorkerClient(new OfflineServiceWorkerWrapper(client));
    }

    private static void ensureDefaultClient(WebView webView) {
        if (webView == null || !Offline.isActive()) {
            return;
        }
        if (!Boolean.TRUE.equals(ATTACHED_VIEWS.get(webView))) {
            ATTACHED_VIEWS.put(webView, Boolean.TRUE);
            webView.setWebViewClient(new OfflineWebViewClientWrapper(null));
        }
    }

    static WebResourceResponse interceptRequest(String method, Uri uri, Map<String, String> requestHeaders) {
        if (uri == null || !Offline.isActive() || Offline.isInternal()) {
            return null;
        }
        String scheme = uri.getScheme();
        if (!OfflineHttpWire.isHttpScheme(scheme)) {
            return null;
        }
        String normalizedMethod = method == null || method.isEmpty() ? "GET" : method.toUpperCase();
        if (!"GET".equals(normalizedMethod) && !"HEAD".equals(normalizedMethod)) {
            Offline.recordDiagnostic(
                    "unsupported_webview_feature",
                    "webview:" + normalizedMethod + ":" + uri.toString(),
                    "Android WebView does not expose request bodies for " + normalizedMethod + " requests",
                    false);
            return null;
        }
        if (Offline.isOffline()) {
            return answerOffline(normalizedMethod, uri, requestHeaders);
        }
        return fetchAndRecord(normalizedMethod, uri, requestHeaders);
    }

    private static WebResourceResponse answerOffline(String method, Uri uri, Map<String, String> requestHeaders) {
        try {
            URL current = new URL(uri.toString());
            String[] flatHeaders = flattenSimpleHeaders(requestHeaders);
            for (int hop = 0; hop <= MAX_REDIRECTS; hop++) {
                byte[] raw = Offline.answer(
                        current.getProtocol(),
                        current.getHost(),
                        current.getPort(),
                        method,
                        OfflineHttpWire.requestTarget(current),
                        flatHeaders,
                        new byte[0]);
                if (raw == null) {
                    return null;
                }
                OfflineHttpWire.ParsedResponse parsed = OfflineHttpWire.parse(raw);
                if (OfflineHttpWire.isRedirectStatus(parsed.statusCode)) {
                    String location = parsed.firstHeader("Location");
                    if (location != null && !location.isEmpty()) {
                        Offline.recordDiagnostic(
                                "unsupported_webview_feature",
                                "webview:redirect:" + current.toString(),
                                "WebView resource redirected to " + location + " (followed internally offline)",
                                false);
                        current = new URL(current, location);
                        continue;
                    }
                }
                return toWebResourceResponse(parsed);
            }
        } catch (Throwable ignored) {
        }
        return null;
    }

    private static WebResourceResponse fetchAndRecord(String method, Uri uri, Map<String, String> requestHeaders) {
        Offline.enterInternal();
        HttpURLConnection connection = null;
        try {
            URL url = new URL(uri.toString());
            connection = (HttpURLConnection) url.openConnection();
            connection.setRequestMethod(method);
            connection.setInstanceFollowRedirects(true);
            if (requestHeaders != null) {
                for (Map.Entry<String, String> entry : requestHeaders.entrySet()) {
                    connection.setRequestProperty(entry.getKey(), entry.getValue());
                }
            }
            int status = connection.getResponseCode();
            String reason = connection.getResponseMessage();
            InputStream stream = status >= 400 ? connection.getErrorStream() : connection.getInputStream();
            byte[] body = stream != null ? OfflineHttpWire.readAll(stream) : new byte[0];
            if (stream != null) {
                stream.close();
            }
            String[] flatResponseHeaders = OfflineHttpWire.flattenHeaders(connection.getHeaderFields());
            String[] flatRequestHeaders = flattenSimpleHeaders(requestHeaders);
            URL finalUrl = connection.getURL() != null ? connection.getURL() : url;
            Offline.record(
                    finalUrl.getProtocol(),
                    finalUrl.getHost(),
                    finalUrl.getPort(),
                    method,
                    OfflineHttpWire.requestTarget(finalUrl),
                    flatRequestHeaders,
                    new byte[0],
                    status,
                    flatResponseHeaders,
                    body);
            if (!finalUrl.toString().equals(url.toString())) {
                Offline.record(
                        url.getProtocol(),
                        url.getHost(),
                        url.getPort(),
                        method,
                        OfflineHttpWire.requestTarget(url),
                        flatRequestHeaders,
                        new byte[0],
                        status,
                        flatResponseHeaders,
                        body);
            }
            String contentType = connection.getContentType();
            Map<String, String> responseHeaderMap = singleHeaderMap(flatResponseHeaders);
            return buildWebResponse(status, reason, contentType, responseHeaderMap, body);
        } catch (Throwable ignored) {
            return null;
        } finally {
            if (connection != null) {
                connection.disconnect();
            }
            Offline.leaveInternal();
        }
    }

    private static WebResourceResponse toWebResourceResponse(OfflineHttpWire.ParsedResponse parsed) {
        Map<String, String> headers = new HashMap<String, String>();
        for (int i = 0; i < parsed.headerNames.size(); i++) {
            headers.put(parsed.headerNames.get(i), parsed.headerValues.get(i));
        }
        return buildWebResponse(
                parsed.statusCode,
                parsed.statusMessage,
                parsed.firstHeader("Content-Type"),
                headers,
                parsed.body);
    }

    private static WebResourceResponse buildWebResponse(
            int status,
            String reason,
            String contentTypeHeader,
            Map<String, String> headers,
            byte[] body) {
        String mimeType = "application/octet-stream";
        String charset = "utf-8";
        if (contentTypeHeader != null && !contentTypeHeader.isEmpty()) {
            String[] parts = contentTypeHeader.split(";");
            mimeType = parts[0].trim();
            for (int i = 1; i < parts.length; i++) {
                String trimmed = parts[i].trim();
                if (trimmed.toLowerCase().startsWith("charset=")) {
                    charset = trimmed.substring(8).trim();
                }
            }
        }
        String safeReason = reason == null || reason.isEmpty() ? "OK" : reason;
        return new WebResourceResponse(
                mimeType,
                charset,
                status,
                safeReason,
                headers,
                new ByteArrayInputStream(body));
    }

    private static String[] flattenSimpleHeaders(Map<String, String> headers) {
        if (headers == null || headers.isEmpty()) {
            return new String[0];
        }
        String[] result = new String[headers.size()];
        int index = 0;
        for (Map.Entry<String, String> entry : headers.entrySet()) {
            result[index++] = entry.getKey() + ": " + entry.getValue();
        }
        return result;
    }

    private static Map<String, String> singleHeaderMap(String[] lines) {
        Map<String, String> map = new HashMap<String, String>();
        for (String line : lines) {
            int colon = line.indexOf(':');
            if (colon > 0) {
                map.put(line.substring(0, colon).trim(), line.substring(colon + 1).trim());
            }
        }
        return map;
    }

    private static final class OfflineWebViewClientWrapper extends WebViewClient {
        private final WebViewClient inner;

        OfflineWebViewClientWrapper(WebViewClient inner) {
            this.inner = inner;
        }

        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            if (inner != null) {
                WebResourceResponse custom = inner.shouldInterceptRequest(view, request);
                if (custom != null) {
                    return custom;
                }
            }
            if (request != null) {
                WebResourceResponse intercepted = interceptRequest(
                        request.getMethod(),
                        request.getUrl(),
                        request.getRequestHeaders());
                if (intercepted != null) {
                    return intercepted;
                }
            }
            return super.shouldInterceptRequest(view, request);
        }

        @Override
        @SuppressWarnings("deprecation")
        public WebResourceResponse shouldInterceptRequest(WebView view, String url) {
            if (inner != null) {
                WebResourceResponse custom = inner.shouldInterceptRequest(view, url);
                if (custom != null) {
                    return custom;
                }
            }
            if (url != null) {
                WebResourceResponse intercepted = interceptRequest("GET", Uri.parse(url), null);
                if (intercepted != null) {
                    return intercepted;
                }
            }
            return super.shouldInterceptRequest(view, url);
        }

        @Override
        public void onPageStarted(WebView view, String url, Bitmap favicon) {
            if (inner != null) {
                inner.onPageStarted(view, url, favicon);
            } else {
                super.onPageStarted(view, url, favicon);
            }
        }

        @Override
        public void onPageFinished(WebView view, String url) {
            if (inner != null) {
                inner.onPageFinished(view, url);
            } else {
                super.onPageFinished(view, url);
            }
        }

        @Override
        @SuppressWarnings("deprecation")
        public boolean shouldOverrideUrlLoading(WebView view, String url) {
            return inner != null ? inner.shouldOverrideUrlLoading(view, url) : super.shouldOverrideUrlLoading(view, url);
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            if (inner != null && Build.VERSION.SDK_INT >= 24) {
                return inner.shouldOverrideUrlLoading(view, request);
            }
            return super.shouldOverrideUrlLoading(view, request);
        }
    }

    private static final class OfflineServiceWorkerWrapper extends ServiceWorkerClient {
        private final ServiceWorkerClient inner;

        OfflineServiceWorkerWrapper(ServiceWorkerClient inner) {
            this.inner = inner;
        }

        @Override
        public WebResourceResponse shouldInterceptRequest(WebResourceRequest request) {
            if (inner != null) {
                WebResourceResponse custom = inner.shouldInterceptRequest(request);
                if (custom != null) {
                    return custom;
                }
            }
            if (request != null) {
                return interceptRequest(request.getMethod(), request.getUrl(), request.getRequestHeaders());
            }
            return null;
        }
    }

    private OfflineWebView() {
    }
}
