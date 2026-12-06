/*
 * OfflineNetwork: DEX call redirect targets for `java.net.URL.openConnection` and `openStream`.
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs`. Stays
 * completely dormant in `MODE_OFF`, returns `OfflineHttpsUrlConnection` for `https://` URLs and
 * `OfflineUrlConnection` for `http://` URLs, and leaves local schemes (`file`, `jar`, `content`)
 * untouched.
 *
 * Main parts, in order: `openConnection(URL)`, `openConnection(URL, Proxy)`, and `openStream(URL)`.
 */
package dev.braxten.gamebridge;

import java.io.IOException;
import java.io.InputStream;
import java.net.Proxy;
import java.net.URL;
import java.net.URLConnection;
import java.util.Locale;

/**
 * Static redirect targets replacing `URL.openConnection` and `URL.openStream` in game DEX code.
 */
public final class OfflineNetwork {
    /** Redirect target for `URL.openConnection()`. */
    public static URLConnection openConnection(URL url) throws IOException {
        return openConnectionInternal(url, null);
    }

    /** Redirect target for `URL.openConnection(Proxy)`. */
    public static URLConnection openConnection(URL url, Proxy proxy) throws IOException {
        return openConnectionInternal(url, proxy);
    }

    /** Redirect target for `URL.openStream()`. */
    public static InputStream openStream(URL url) throws IOException {
        return openConnection(url).getInputStream();
    }

    private static URLConnection openConnectionInternal(URL url, Proxy proxy) throws IOException {
        if (url == null) {
            throw new NullPointerException("url == null");
        }
        if (!Offline.isActive() || Offline.isInternal() || !OfflineHttpWire.isHttpScheme(url.getProtocol())) {
            return proxy == null ? url.openConnection() : url.openConnection(proxy);
        }
        String protocol = url.getProtocol().toLowerCase(Locale.US);
        if ("https".equals(protocol)) {
            return new OfflineHttpsUrlConnection(url, proxy);
        }
        return new OfflineUrlConnection(url, proxy);
    }

    private OfflineNetwork() {
    }
}
