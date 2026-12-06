/*
 * OfflineUrlConnection: full `HttpURLConnection` adapter for Record and Offline Play modes.
 *
 * Created by `OfflineNetwork.openConnection()` for `http://` URLs and delegated to by
 * `OfflineHttpsUrlConnection` for `https://` URLs. Captures above TLS in Record mode (preserving
 * real server certificates and redirects) and serves from the offline engine with zero sockets in
 * Offline Play mode.
 *
 * Main parts, in order: state fields, connection/send lifecycle (`connect`, `executeRecord`,
 * `executeOffline`), stream and header accessors, and cancellation (`disconnect`).
 */
package dev.braxten.gamebridge;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.Proxy;
import java.net.URL;
import java.net.UnknownHostException;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import javax.net.ssl.HostnameVerifier;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLSocketFactory;

/**
 * Full `HttpURLConnection` implementation supporting lazy sending, request uploads, error streams,
 * HTTP redirects, cancellation, and accurate `Content-Encoding` fidelity.
 */
public class OfflineUrlConnection extends HttpURLConnection {
    private static final int MAX_REDIRECTS = 10;

    private final Proxy proxy;
    private final Map<String, List<String>> requestHeaders = new LinkedHashMap<String, List<String>>();
    private ByteArrayOutputStream uploadBuffer;
    private OfflineHttpWire.ParsedResponse parsedResponse;
    private HttpURLConnection liveDelegate;
    private SSLSocketFactory customSocketFactory;
    private HostnameVerifier customHostnameVerifier;
    private volatile boolean disconnected;

    public OfflineUrlConnection(URL url, Proxy proxy) {
        super(url);
        this.proxy = proxy;
    }

    void setTlsOptions(SSLSocketFactory factory, HostnameVerifier verifier) {
        this.customSocketFactory = factory;
        this.customHostnameVerifier = verifier;
    }

    @Override
    public void setRequestProperty(String field, String newValue) {
        if (connected) {
            throw new IllegalStateException("Already connected");
        }
        if (field == null) {
            return;
        }
        List<String> list = new ArrayList<String>();
        list.add(newValue);
        requestHeaders.put(field, list);
        super.setRequestProperty(field, newValue);
    }

    @Override
    public void addRequestProperty(String field, String value) {
        if (connected) {
            throw new IllegalStateException("Already connected");
        }
        if (field == null) {
            return;
        }
        List<String> list = requestHeaders.get(field);
        if (list == null) {
            list = new ArrayList<String>();
            requestHeaders.put(field, list);
        }
        list.add(value);
        super.addRequestProperty(field, value);
    }

    @Override
    public String getRequestProperty(String field) {
        if (field == null) {
            return null;
        }
        List<String> values = requestHeaders.get(field);
        if (values != null && !values.isEmpty()) {
            return values.get(values.size() - 1);
        }
        return super.getRequestProperty(field);
    }

    @Override
    public Map<String, List<String>> getRequestProperties() {
        return requestHeaders;
    }

    @Override
    public OutputStream getOutputStream() throws IOException {
        if (connected) {
            throw new IOException("Cannot write output after connecting");
        }
        if (!doOutput) {
            doOutput = true;
        }
        if ("GET".equals(method)) {
            method = "POST";
        }
        if (uploadBuffer == null) {
            uploadBuffer = new ByteArrayOutputStream();
        }
        return uploadBuffer;
    }

    @Override
    public void connect() throws IOException {
        ensureExecuted();
    }

    @Override
    public int getResponseCode() throws IOException {
        ensureExecuted();
        return parsedResponse.statusCode;
    }

    @Override
    public String getResponseMessage() throws IOException {
        ensureExecuted();
        return parsedResponse.statusMessage;
    }

    @Override
    public InputStream getInputStream() throws IOException {
        ensureExecuted();
        if (parsedResponse.statusCode >= 400) {
            throw new FileNotFoundException(url.toString());
        }
        return new ByteArrayInputStream(parsedResponse.body);
    }

    @Override
    public InputStream getErrorStream() {
        if (parsedResponse == null || parsedResponse.statusCode < 400) {
            return null;
        }
        return new ByteArrayInputStream(parsedResponse.body);
    }

    @Override
    public String getHeaderField(String name) {
        try {
            ensureExecuted();
        } catch (IOException ignored) {
            return null;
        }
        if (name == null) {
            return parsedResponse.statusLine;
        }
        return parsedResponse.firstHeader(name);
    }

    @Override
    public String getHeaderField(int position) {
        try {
            ensureExecuted();
        } catch (IOException ignored) {
            return null;
        }
        if (position == 0) {
            return parsedResponse.statusLine;
        }
        int index = position - 1;
        if (index < 0 || index >= parsedResponse.headerValues.size()) {
            return null;
        }
        return parsedResponse.headerValues.get(index);
    }

    @Override
    public String getHeaderFieldKey(int position) {
        try {
            ensureExecuted();
        } catch (IOException ignored) {
            return null;
        }
        if (position == 0) {
            return null;
        }
        int index = position - 1;
        if (index < 0 || index >= parsedResponse.headerNames.size()) {
            return null;
        }
        return parsedResponse.headerNames.get(index);
    }

    @Override
    public Map<String, List<String>> getHeaderFields() {
        try {
            ensureExecuted();
        } catch (IOException ignored) {
            return new LinkedHashMap<String, List<String>>();
        }
        return parsedResponse.headerMap();
    }

    @Override
    public void disconnect() {
        disconnected = true;
        HttpURLConnection active = liveDelegate;
        if (active != null) {
            try {
                active.disconnect();
            } catch (Throwable ignored) {
            }
        }
    }

    @Override
    public boolean usingProxy() {
        return proxy != null && proxy.type() != Proxy.Type.DIRECT;
    }

    private synchronized void ensureExecuted() throws IOException {
        if (parsedResponse != null) {
            return;
        }
        if (disconnected) {
            throw new IOException("connection disconnected");
        }
        connected = true;
        if (Offline.isOffline()) {
            executeOffline();
        } else {
            executeLiveAndRecord();
        }
        responseCode = parsedResponse.statusCode;
        responseMessage = parsedResponse.statusMessage;
    }

    private void executeOffline() throws IOException {
        URL currentUrl = this.url;
        String currentMethod = this.method;
        byte[] requestBody = uploadBuffer == null ? new byte[0] : uploadBuffer.toByteArray();
        String[] headers = OfflineHttpWire.flattenHeaders(requestHeaders);

        for (int redirectCount = 0; redirectCount <= MAX_REDIRECTS; redirectCount++) {
            if (disconnected) {
                throw new IOException("connection disconnected");
            }
            byte[] raw = Offline.answer(
                    currentUrl.getProtocol(),
                    currentUrl.getHost(),
                    currentUrl.getPort(),
                    currentMethod,
                    OfflineHttpWire.requestTarget(currentUrl),
                    headers,
                    requestBody);
            if (raw == null) {
                throw new UnknownHostException(currentUrl.getHost());
            }
            OfflineHttpWire.ParsedResponse candidate = OfflineHttpWire.parse(raw);
            if (getInstanceFollowRedirects() && OfflineHttpWire.isRedirectStatus(candidate.statusCode)) {
                String location = candidate.firstHeader("Location");
                if (location != null && !location.isEmpty()) {
                    currentUrl = new URL(currentUrl, location);
                    this.url = currentUrl;
                    if (candidate.statusCode == 303 || (candidate.statusCode == 302 && "POST".equals(currentMethod))) {
                        currentMethod = "GET";
                        requestBody = new byte[0];
                    }
                    continue;
                }
            }
            parsedResponse = candidate;
            return;
        }
        throw new IOException("too many offline redirects");
    }

    private void executeLiveAndRecord() throws IOException {
        byte[] requestBody = uploadBuffer == null ? new byte[0] : uploadBuffer.toByteArray();
        String[] flatRequestHeaders = OfflineHttpWire.flattenHeaders(requestHeaders);
        Offline.enterInternal();
        try {
            HttpURLConnection real = (HttpURLConnection) (proxy == null ? url.openConnection() : url.openConnection(proxy));
            liveDelegate = real;
            if (real instanceof HttpsURLConnection) {
                HttpsURLConnection secure = (HttpsURLConnection) real;
                if (customSocketFactory != null) {
                    secure.setSSLSocketFactory(customSocketFactory);
                }
                if (customHostnameVerifier != null) {
                    secure.setHostnameVerifier(customHostnameVerifier);
                }
            }
            real.setRequestMethod(method);
            real.setConnectTimeout(getConnectTimeout());
            real.setReadTimeout(getReadTimeout());
            real.setUseCaches(getUseCaches());
            real.setInstanceFollowRedirects(getInstanceFollowRedirects());
            for (Map.Entry<String, List<String>> entry : requestHeaders.entrySet()) {
                for (String value : entry.getValue()) {
                    real.addRequestProperty(entry.getKey(), value);
                }
            }
            if (doOutput && requestBody.length > 0) {
                real.setDoOutput(true);
                OutputStream output = real.getOutputStream();
                output.write(requestBody);
                output.flush();
                output.close();
            }
            int status = real.getResponseCode();
            String message = real.getResponseMessage();
            InputStream stream = status >= 400 ? real.getErrorStream() : real.getInputStream();
            byte[] body = stream != null ? OfflineHttpWire.readAll(stream) : new byte[0];
            if (stream != null) {
                stream.close();
            }

            List<String> names = new ArrayList<String>();
            List<String> values = new ArrayList<String>();
            String statusLine = "HTTP/1.1 " + status + " " + (message == null ? "" : message);
            Map<String, List<String>> headerFields = real.getHeaderFields();
            if (headerFields != null) {
                for (Map.Entry<String, List<String>> entry : headerFields.entrySet()) {
                    String key = entry.getKey();
                    List<String> list = entry.getValue();
                    if (list == null) {
                        continue;
                    }
                    if (key == null) {
                        if (!list.isEmpty()) {
                            statusLine = list.get(0);
                        }
                        continue;
                    }
                    // Strip stale Content-Encoding when Android transparently decoded gzip.
                    if (key.equalsIgnoreCase("Content-Encoding") && !looksGzip(body)) {
                        continue;
                    }
                    for (String value : list) {
                        names.add(key);
                        values.add(value);
                    }
                }
            }

            // Record both final URL and original URL when redirects happened cleanly.
            URL finalUrl = real.getURL() != null ? real.getURL() : url;
            String[] flatResponseHeaders = new String[names.size()];
            for (int i = 0; i < names.size(); i++) {
                flatResponseHeaders[i] = names.get(i) + ": " + values.get(i);
            }
            if (Offline.isRecording()) {
                Offline.record(
                        finalUrl.getProtocol(),
                        finalUrl.getHost(),
                        finalUrl.getPort(),
                        method,
                        OfflineHttpWire.requestTarget(finalUrl),
                        flatRequestHeaders,
                        requestBody,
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
                            requestBody,
                            status,
                            flatResponseHeaders,
                            body);
                }
            }
            this.url = finalUrl;
            parsedResponse = new OfflineHttpWire.ParsedResponse(
                    status,
                    message == null ? "" : message,
                    statusLine,
                    names,
                    values,
                    body);
        } finally {
            liveDelegate = null;
            Offline.leaveInternal();
        }
    }

    private static boolean looksGzip(byte[] bytes) {
        return bytes != null && bytes.length >= 2 && (bytes[0] & 0xFF) == 0x1F && (bytes[1] & 0xFF) == 0x8B;
    }
}
