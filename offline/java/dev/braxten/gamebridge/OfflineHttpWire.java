/*
 * OfflineHttpWire: shared HTTP/1.1 wire parser and header utilities for all Java offline adapters.
 *
 * Used by `OfflineUrlConnection`, `OfflineApache`, `OfflineOkHttp2`, `OfflineOkHttp3`,
 * `OfflineWebView`, `OfflineDownloadManager`, and `OfflineDirector`. Parses raw HTTP/1.1 bytes
 * returned by `Offline.answer()` while preserving ordered headers, status line, and body bytes.
 *
 * Main parts, in order: `ParsedResponse` data class, `parse()`, header lookup helpers, and stream
 * copy utility (`readAll`).
 */
package dev.braxten.gamebridge;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * Parsed HTTP/1.1 response decoded from the native offline engine's byte array.
 */
public final class OfflineHttpWire {
    private static final int COPY_BUFFER_SIZE = 16384;
    private static final int MAX_STREAM_READ_BYTES = 64 * 1024 * 1024;

    /** Immutable HTTP response parsed from `Offline.answer()` bytes. */
    public static final class ParsedResponse {
        public final int statusCode;
        public final String statusMessage;
        public final String statusLine;
        public final List<String> headerNames;
        public final List<String> headerValues;
        public final byte[] body;

        ParsedResponse(
                int statusCode,
                String statusMessage,
                String statusLine,
                List<String> headerNames,
                List<String> headerValues,
                byte[] body) {
            this.statusCode = statusCode;
            this.statusMessage = statusMessage;
            this.statusLine = statusLine;
            this.headerNames = headerNames;
            this.headerValues = headerValues;
            this.body = body;
        }

        /** Returns the first header value matching `name` case-insensitively, or null. */
        public String firstHeader(String name) {
            if (name == null) {
                return null;
            }
            for (int i = 0; i < headerNames.size(); i++) {
                if (headerNames.get(i).equalsIgnoreCase(name)) {
                    return headerValues.get(i);
                }
            }
            return null;
        }

        /** Builds an unmodifiable `HttpURLConnection`-style header map preserving header order. */
        public Map<String, List<String>> headerMap() {
            Map<String, List<String>> map = new LinkedHashMap<String, List<String>>();
            map.put(null, Collections.singletonList(statusLine));
            for (int i = 0; i < headerNames.size(); i++) {
                String name = headerNames.get(i);
                String value = headerValues.get(i);
                List<String> existing = map.get(name);
                if (existing == null) {
                    existing = new ArrayList<String>();
                    map.put(name, existing);
                }
                existing.add(value);
            }
            return Collections.unmodifiableMap(map);
        }

        /** Returns a flat `Name: Value` header array for re-encoding or recording. */
        public String[] flatHeaders() {
            String[] result = new String[headerNames.size()];
            for (int i = 0; i < headerNames.size(); i++) {
                result[i] = headerNames.get(i) + ": " + headerValues.get(i);
            }
            return result;
        }
    }

    /** Parses `HTTP/1.1 <status> <reason>\r\nName: Value\r\n...\r\n\r\n<body>`. */
    public static ParsedResponse parse(byte[] raw) throws IOException {
        if (raw == null || raw.length < 12) {
            throw new IOException("empty offline HTTP answer");
        }
        int headerEnd = -1;
        for (int i = 0; i + 3 < raw.length; i++) {
            if (raw[i] == '\r' && raw[i + 1] == '\n' && raw[i + 2] == '\r' && raw[i + 3] == '\n') {
                headerEnd = i;
                break;
            }
        }
        if (headerEnd < 0) {
            throw new IOException("offline HTTP answer missing header terminator");
        }
        String head = new String(raw, 0, headerEnd, StandardCharsets.ISO_8859_1);
        String[] lines = head.split("\r\n");
        if (lines.length == 0) {
            throw new IOException("offline HTTP answer missing status line");
        }
        String statusLine = lines[0];
        String[] statusParts = statusLine.split(" ", 3);
        int statusCode = statusParts.length >= 2 ? Integer.parseInt(statusParts[1]) : 200;
        String statusMessage = statusParts.length >= 3 ? statusParts[2] : "";
        List<String> names = new ArrayList<String>();
        List<String> values = new ArrayList<String>();
        for (int i = 1; i < lines.length; i++) {
            int colon = lines[i].indexOf(':');
            if (colon > 0) {
                names.add(lines[i].substring(0, colon).trim());
                values.add(lines[i].substring(colon + 1).trim());
            }
        }
        int bodyLength = raw.length - headerEnd - 4;
        byte[] body = new byte[Math.max(0, bodyLength)];
        if (bodyLength > 0) {
            System.arraycopy(raw, headerEnd + 4, body, 0, bodyLength);
        }
        return new ParsedResponse(statusCode, statusMessage, statusLine, names, values, body);
    }

    /** Returns path + optional `?query` for a `URL`, defaulting to `/`. */
    public static String requestTarget(URL url) {
        String file = url.getFile();
        if (file == null || file.isEmpty()) {
            return "/";
        }
        return file.startsWith("/") ? file : "/" + file;
    }

    /** Returns true when `status` is an HTTP redirect (`301`, `302`, `303`, `307`, `308`). */
    public static boolean isRedirectStatus(int status) {
        return status == 301 || status == 302 || status == 303 || status == 307 || status == 308;
    }

    /** Flattens a `Map<String, List<String>>` header table into `Name: Value` lines. */
    public static String[] flattenHeaders(Map<String, List<String>> map) {
        if (map == null || map.isEmpty()) {
            return new String[0];
        }
        List<String> lines = new ArrayList<String>();
        for (Map.Entry<String, List<String>> entry : map.entrySet()) {
            String key = entry.getKey();
            List<String> values = entry.getValue();
            if (key == null || values == null) {
                continue;
            }
            for (String value : values) {
                if (value != null) {
                    lines.add(key + ": " + value);
                }
            }
        }
        return lines.toArray(new String[0]);
    }

    /** Reads all bytes from `stream` up to the safety cap without leaking memory. */
    public static byte[] readAll(InputStream stream) throws IOException {
        if (stream == null) {
            return new byte[0];
        }
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        byte[] chunk = new byte[COPY_BUFFER_SIZE];
        int total = 0;
        int read;
        while ((read = stream.read(chunk)) != -1) {
            total += read;
            if (total > MAX_STREAM_READ_BYTES) {
                throw new IOException("HTTP stream exceeded maximum buffered size");
            }
            output.write(chunk, 0, read);
        }
        return output.toByteArray();
    }

    /** Returns true when `scheme` is `http` or `https`. */
    public static boolean isHttpScheme(String scheme) {
        if (scheme == null) {
            return false;
        }
        String lower = scheme.toLowerCase(Locale.US);
        return "http".equals(lower) || "https".equals(lower);
    }

    private OfflineHttpWire() {
    }
}
