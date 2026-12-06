/*
 * OfflineHttpsUrlConnection: `HttpsURLConnection` wrapper for `https://` game web requests.
 *
 * Created by `OfflineNetwork.openConnection()` whenever a game opens an `https://` URL so callers
 * casting to `HttpsURLConnection` or configuring custom `SSLSocketFactory` / `HostnameVerifier`
 * work identically in Record and Offline Play modes. Delegates HTTP execution to
 * `OfflineUrlConnection`.
 *
 * Main parts, in order: TLS delegate fields, `HttpsURLConnection` abstract methods, and forwarding
 * of all `HttpURLConnection` methods to the internal `OfflineUrlConnection`.
 */
package dev.braxten.gamebridge;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.ProtocolException;
import java.net.Proxy;
import java.net.URL;
import java.security.cert.Certificate;
import java.util.List;
import java.util.Map;
import javax.net.ssl.HostnameVerifier;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLPeerUnverifiedException;
import javax.net.ssl.SSLSocketFactory;

/**
 * `HttpsURLConnection` adapter capturing above TLS in Record mode and serving offline without sockets.
 */
public final class OfflineHttpsUrlConnection extends HttpsURLConnection {
    private final OfflineUrlConnection delegate;

    public OfflineHttpsUrlConnection(URL url, Proxy proxy) {
        super(url);
        this.delegate = new OfflineUrlConnection(url, proxy);
    }

    @Override
    public String getCipherSuite() {
        return "TLS_AES_128_GCM_SHA256";
    }

    @Override
    public Certificate[] getLocalCertificates() {
        return null;
    }

    @Override
    public Certificate[] getServerCertificates() throws SSLPeerUnverifiedException {
        return new Certificate[0];
    }

    @Override
    public void setSSLSocketFactory(SSLSocketFactory factory) {
        super.setSSLSocketFactory(factory);
        delegate.setTlsOptions(factory, getHostnameVerifier());
    }

    @Override
    public void setHostnameVerifier(HostnameVerifier verifier) {
        super.setHostnameVerifier(verifier);
        delegate.setTlsOptions(getSSLSocketFactory(), verifier);
    }

    @Override
    public void setRequestMethod(String method) throws ProtocolException {
        super.setRequestMethod(method);
        delegate.setRequestMethod(method);
    }

    @Override
    public void setConnectTimeout(int timeout) {
        super.setConnectTimeout(timeout);
        delegate.setConnectTimeout(timeout);
    }

    @Override
    public void setReadTimeout(int timeout) {
        super.setReadTimeout(timeout);
        delegate.setReadTimeout(timeout);
    }

    @Override
    public void setDoInput(boolean flag) {
        super.setDoInput(flag);
        delegate.setDoInput(flag);
    }

    @Override
    public void setDoOutput(boolean flag) {
        super.setDoOutput(flag);
        delegate.setDoOutput(flag);
    }

    @Override
    public void setUseCaches(boolean flag) {
        super.setUseCaches(flag);
        delegate.setUseCaches(flag);
    }

    @Override
    public void setInstanceFollowRedirects(boolean follow) {
        super.setInstanceFollowRedirects(follow);
        delegate.setInstanceFollowRedirects(follow);
    }

    @Override
    public void setRequestProperty(String field, String value) {
        delegate.setRequestProperty(field, value);
    }

    @Override
    public void addRequestProperty(String field, String value) {
        delegate.addRequestProperty(field, value);
    }

    @Override
    public String getRequestProperty(String field) {
        return delegate.getRequestProperty(field);
    }

    @Override
    public Map<String, List<String>> getRequestProperties() {
        return delegate.getRequestProperties();
    }

    @Override
    public OutputStream getOutputStream() throws IOException {
        return delegate.getOutputStream();
    }

    @Override
    public void connect() throws IOException {
        delegate.connect();
    }

    @Override
    public int getResponseCode() throws IOException {
        return delegate.getResponseCode();
    }

    @Override
    public String getResponseMessage() throws IOException {
        return delegate.getResponseMessage();
    }

    @Override
    public InputStream getInputStream() throws IOException {
        return delegate.getInputStream();
    }

    @Override
    public InputStream getErrorStream() {
        return delegate.getErrorStream();
    }

    @Override
    public String getHeaderField(String name) {
        return delegate.getHeaderField(name);
    }

    @Override
    public String getHeaderField(int position) {
        return delegate.getHeaderField(position);
    }

    @Override
    public String getHeaderFieldKey(int position) {
        return delegate.getHeaderFieldKey(position);
    }

    @Override
    public Map<String, List<String>> getHeaderFields() {
        return delegate.getHeaderFields();
    }

    @Override
    public void disconnect() {
        delegate.disconnect();
    }

    @Override
    public boolean usingProxy() {
        return delegate.usingProxy();
    }
}
