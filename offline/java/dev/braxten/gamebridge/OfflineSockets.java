/*
 * OfflineSockets: DEX call redirect targets for plain Java `InetAddress`, `Socket`, and `SocketFactory`.
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs` when a game
 * builds its own plain HTTP client over raw Java TCP sockets. Guarded by `Offline.isInternal()` so
 * traffic already captured by `HttpURLConnection`, Apache, or OkHttp is never double-recorded.
 *
 * In Offline Play mode, maps hostnames to synthetic `198.18.x.y` addresses and routes plain HTTP
 * socket connections to an in-process loopback HTTP/1.1 responder backed by `Offline.answer()`.
 * Raw custom Java TLS (`SSLSocket`) is logged honestly to `diagnostics.json` as an unsupported
 * encrypted stack rather than silently faking certificates.
 *
 * Main parts, in order: synthetic IP tables, DNS shims, `Socket.connect()` and `SocketFactory`
 * redirects, and the lazy loopback HTTP/1.1 responder server.
 */
package dev.braxten.gamebridge;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketAddress;
import java.net.UnknownHostException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicInteger;
import javax.net.SocketFactory;
import javax.net.ssl.SSLSocket;

/**
 * Plain Java TCP socket and DNS catch-all adapter with per-thread double-recording protection.
 */
public final class OfflineSockets {
    private static final int MAX_HEADER_BYTES = 65536;

    private static final AtomicInteger NEXT_SYNTHETIC_HOST = new AtomicInteger(1);
    private static final Map<String, byte[]> HOST_TO_IP = new ConcurrentHashMap<String, byte[]>();
    private static final Map<String, String> IP_TO_HOST = new ConcurrentHashMap<String, String>();
    private static volatile int loopbackPort = -1;

    /** Redirect target for `InetAddress.getByName(String)`. */
    public static InetAddress getByName(String host) throws UnknownHostException {
        if (!Offline.isOffline() || Offline.isInternal() || host == null || host.isEmpty()) {
            return InetAddress.getByName(host);
        }
        if ("localhost".equalsIgnoreCase(host) || "127.0.0.1".equals(host)) {
            return InetAddress.getByName(host);
        }
        byte[] synthetic = syntheticAddressFor(host);
        return InetAddress.getByAddress(host, synthetic);
    }

    /** Redirect target for `InetAddress.getAllByName(String)`. */
    public static InetAddress[] getAllByName(String host) throws UnknownHostException {
        if (!Offline.isOffline() || Offline.isInternal() || host == null || host.isEmpty()) {
            return InetAddress.getAllByName(host);
        }
        return new InetAddress[] {getByName(host)};
    }

    /** Redirect target for `Socket.connect(SocketAddress)`. */
    public static void connect(Socket socket, SocketAddress endpoint) throws IOException {
        connect(socket, endpoint, 0);
    }

    /** Redirect target for `Socket.connect(SocketAddress, int)`. */
    public static void connect(Socket socket, SocketAddress endpoint, int timeout) throws IOException {
        if (!Offline.isOffline() || Offline.isInternal() || !(endpoint instanceof InetSocketAddress)) {
            socket.connect(endpoint, timeout);
            return;
        }
        InetSocketAddress target = (InetSocketAddress) endpoint;
        String host = resolveHostName(target);
        if (socket instanceof SSLSocket) {
            Offline.recordDiagnostic(
                    "locked_encrypted_connection",
                    "java-ssl:" + host + ":" + target.getPort(),
                    "Game opened a raw Java SSLSocket directly to " + host + ":" + target.getPort(),
                    true);
            throw new UnknownHostException(host);
        }
        int port = ensureLoopbackResponder();
        socket.connect(new InetSocketAddress(InetAddress.getLoopbackAddress(), port), timeout);
    }

    /** Redirect target for plain `SocketFactory.createSocket(String, int)`. */
    public static Socket createSocket(SocketFactory factory, String host, int port) throws IOException {
        if (!Offline.isOffline() || Offline.isInternal()) {
            return factory.createSocket(host, port);
        }
        syntheticAddressFor(host);
        int localPort = ensureLoopbackResponder();
        return factory.createSocket(InetAddress.getLoopbackAddress(), localPort);
    }

    private static byte[] syntheticAddressFor(String host) {
        String lower = host.trim().toLowerCase(Locale.US);
        byte[] existing = HOST_TO_IP.get(lower);
        if (existing != null) {
            return existing;
        }
        int sequence = NEXT_SYNTHETIC_HOST.getAndIncrement();
        byte[] address = new byte[] {
            (byte) 198,
            (byte) (18 + ((sequence >> 16) & 1)),
            (byte) ((sequence >> 8) & 0xFF),
            (byte) Math.max(1, sequence & 0xFF),
        };
        HOST_TO_IP.put(lower, address);
        IP_TO_HOST.put(ipKey(address), lower);
        return address;
    }

    private static String resolveHostName(InetSocketAddress target) {
        InetAddress address = target.getAddress();
        if (address != null) {
            String mapped = IP_TO_HOST.get(ipKey(address.getAddress()));
            if (mapped != null) {
                return mapped;
            }
        }
        String hostName = target.getHostString();
        return hostName != null ? hostName : "";
    }

    private static String ipKey(byte[] address) {
        if (address == null || address.length != 4) {
            return "";
        }
        return (address[0] & 0xFF)
                + "."
                + (address[1] & 0xFF)
                + "."
                + (address[2] & 0xFF)
                + "."
                + (address[3] & 0xFF);
    }

    private static synchronized int ensureLoopbackResponder() throws IOException {
        if (loopbackPort > 0) {
            return loopbackPort;
        }
        final ServerSocket server = new ServerSocket(0, 16, InetAddress.getLoopbackAddress());
        loopbackPort = server.getLocalPort();
        Thread acceptThread = new Thread(new Runnable() {
            @Override
            public void run() {
                while (!server.isClosed()) {
                    try {
                        final Socket client = server.accept();
                        Thread worker = new Thread(new Runnable() {
                            @Override
                            public void run() {
                                serveClient(client);
                            }
                        }, "gb-offline-socket-worker");
                        worker.setDaemon(true);
                        worker.start();
                    } catch (Throwable ignored) {
                    }
                }
            }
        }, "gb-offline-socket-accept");
        acceptThread.setDaemon(true);
        acceptThread.start();
        return loopbackPort;
    }

    private static void serveClient(Socket client) {
        try {
            InputStream input = client.getInputStream();
            OutputStream output = client.getOutputStream();
            ByteArrayOutputStream headerBuffer = new ByteArrayOutputStream();
            int matched = 0;
            while (headerBuffer.size() < MAX_HEADER_BYTES) {
                int next = input.read();
                if (next == -1) {
                    return;
                }
                headerBuffer.write(next);
                if ((matched == 0 && next == '\r')
                        || (matched == 1 && next == '\n')
                        || (matched == 2 && next == '\r')
                        || (matched == 3 && next == '\n')) {
                    matched++;
                    if (matched == 4) {
                        break;
                    }
                } else {
                    matched = next == '\r' ? 1 : 0;
                }
            }
            String head = new String(headerBuffer.toByteArray(), StandardCharsets.ISO_8859_1);
            String[] lines = head.split("\r\n");
            if (lines.length == 0) {
                return;
            }
            String[] parts = lines[0].split(" ");
            if (parts.length < 2) {
                return;
            }
            String method = parts[0];
            String uri = parts[1];
            String host = "";
            int port = 80;
            int contentLength = 0;
            List<String> headers = new ArrayList<String>();
            for (int i = 1; i < lines.length; i++) {
                int colon = lines[i].indexOf(':');
                if (colon <= 0) {
                    continue;
                }
                String name = lines[i].substring(0, colon).trim();
                String value = lines[i].substring(colon + 1).trim();
                headers.add(name + ": " + value);
                if (name.equalsIgnoreCase("Host")) {
                    int portColon = value.lastIndexOf(':');
                    if (portColon > 0) {
                        host = value.substring(0, portColon);
                        try {
                            port = Integer.parseInt(value.substring(portColon + 1));
                        } catch (NumberFormatException ignored) {
                        }
                    } else {
                        host = value;
                    }
                } else if (name.equalsIgnoreCase("Content-Length")) {
                    try {
                        contentLength = Integer.parseInt(value);
                    } catch (NumberFormatException ignored) {
                    }
                }
            }
            byte[] body = new byte[Math.max(0, contentLength)];
            int offset = 0;
            while (offset < body.length) {
                int read = input.read(body, offset, body.length - offset);
                if (read <= 0) {
                    break;
                }
                offset += read;
            }
            byte[] reply = Offline.answer(
                    port == 443 ? "https" : "http",
                    host,
                    port,
                    method,
                    uri,
                    headers.toArray(new String[0]),
                    body);
            if (reply != null) {
                output.write(reply);
                output.flush();
            }
        } catch (Throwable ignored) {
        } finally {
            try {
                client.close();
            } catch (Throwable ignored) {
            }
        }
    }

    private OfflineSockets() {
    }
}
