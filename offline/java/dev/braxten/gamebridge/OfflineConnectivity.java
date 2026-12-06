/*
 * OfflineConnectivity: scoped offline network-status shims for games that pre-check connectivity.
 *
 * Called by converted game bytecode rewritten by `converter/src/dex_offline_shims.rs`. Completely
 * transparent in `MODE_OFF` and `MODE_RECORD`; only active during `MODE_OFFLINE` so games with
 * GrapheneOS's Network switch turned OFF see a connected Wi-Fi link while zero packets leave.
 *
 * Main parts, in order: `ConnectivityManager` shims, `NetworkInfo` shims, `NetworkCapabilities`
 * shims, `WifiManager` shim, and synthetic connected Wi-Fi info builders.
 */
package dev.braxten.gamebridge;

import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkInfo;
import android.net.wifi.WifiManager;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;

/**
 * Answers Android connectivity/Wi-Fi checks as connected Wi-Fi exclusively in Offline Play mode.
 */
public final class OfflineConnectivity {
    private static volatile NetworkInfo cachedWifiInfo;
    private static volatile Network cachedNetwork;
    private static volatile NetworkCapabilities cachedCapabilities;

    public static NetworkInfo getActiveNetworkInfo(ConnectivityManager manager) {
        if (!Offline.isOffline()) {
            return manager != null ? manager.getActiveNetworkInfo() : null;
        }
        NetworkInfo real = safeGetActiveInfo(manager);
        return real != null ? real : syntheticWifiInfo();
    }

    public static NetworkInfo getNetworkInfo(ConnectivityManager manager, int networkType) {
        if (!Offline.isOffline()) {
            return manager != null ? manager.getNetworkInfo(networkType) : null;
        }
        NetworkInfo real = safeGetNetworkInfo(manager, networkType);
        if (real != null) {
            return real;
        }
        return networkType == ConnectivityManager.TYPE_WIFI ? syntheticWifiInfo() : null;
    }

    public static NetworkInfo getNetworkInfo(ConnectivityManager manager, Network network) {
        if (!Offline.isOffline()) {
            return manager != null ? manager.getNetworkInfo(network) : null;
        }
        NetworkInfo real = null;
        if (manager != null && network != null) {
            try {
                real = manager.getNetworkInfo(network);
            } catch (Throwable ignored) {
            }
        }
        return real != null ? real : syntheticWifiInfo();
    }

    public static Network getActiveNetwork(ConnectivityManager manager) {
        if (!Offline.isOffline()) {
            return manager != null ? manager.getActiveNetwork() : null;
        }
        Network real = null;
        if (manager != null) {
            try {
                real = manager.getActiveNetwork();
            } catch (Throwable ignored) {
            }
        }
        return real != null ? real : syntheticNetwork();
    }

    public static NetworkCapabilities getNetworkCapabilities(ConnectivityManager manager, Network network) {
        if (!Offline.isOffline()) {
            return manager != null ? manager.getNetworkCapabilities(network) : null;
        }
        NetworkCapabilities real = null;
        if (manager != null && network != null) {
            try {
                real = manager.getNetworkCapabilities(network);
            } catch (Throwable ignored) {
            }
        }
        return real != null ? real : syntheticCapabilities();
    }

    public static boolean isConnected(NetworkInfo info) {
        if (Offline.isOffline()) {
            return true;
        }
        return info != null && info.isConnected();
    }

    public static boolean isConnectedOrConnecting(NetworkInfo info) {
        if (Offline.isOffline()) {
            return true;
        }
        return info != null && info.isConnectedOrConnecting();
    }

    public static boolean isAvailable(NetworkInfo info) {
        if (Offline.isOffline()) {
            return true;
        }
        return info != null && info.isAvailable();
    }

    public static boolean hasCapability(NetworkCapabilities capabilities, int capability) {
        if (Offline.isOffline()) {
            if (capability == NetworkCapabilities.NET_CAPABILITY_INTERNET
                    || capability == NetworkCapabilities.NET_CAPABILITY_VALIDATED
                    || capability == NetworkCapabilities.NET_CAPABILITY_NOT_METERED
                    || capability == NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED) {
                return true;
            }
        }
        return capabilities != null && capabilities.hasCapability(capability);
    }

    public static boolean hasTransport(NetworkCapabilities capabilities, int transport) {
        if (Offline.isOffline() && transport == NetworkCapabilities.TRANSPORT_WIFI) {
            return true;
        }
        return capabilities != null && capabilities.hasTransport(transport);
    }

    public static boolean isWifiEnabled(WifiManager manager) {
        if (Offline.isOffline()) {
            return true;
        }
        return manager != null && manager.isWifiEnabled();
    }

    private static NetworkInfo safeGetActiveInfo(ConnectivityManager manager) {
        if (manager == null) {
            return null;
        }
        try {
            return manager.getActiveNetworkInfo();
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static NetworkInfo safeGetNetworkInfo(ConnectivityManager manager, int networkType) {
        if (manager == null) {
            return null;
        }
        try {
            return manager.getNetworkInfo(networkType);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static NetworkInfo syntheticWifiInfo() {
        NetworkInfo existing = cachedWifiInfo;
        if (existing != null) {
            return existing;
        }
        try {
            Constructor<NetworkInfo> ctor = NetworkInfo.class.getDeclaredConstructor(
                    int.class, int.class, String.class, String.class);
            ctor.setAccessible(true);
            NetworkInfo info = ctor.newInstance(ConnectivityManager.TYPE_WIFI, 0, "WIFI", "");
            Method setDetailed = NetworkInfo.class.getDeclaredMethod(
                    "setDetailedState", NetworkInfo.DetailedState.class, String.class, String.class);
            setDetailed.setAccessible(true);
            setDetailed.invoke(info, NetworkInfo.DetailedState.CONNECTED, null, "\"OfflineWiFi\"");
            Method setAvailable = NetworkInfo.class.getDeclaredMethod("setIsAvailable", boolean.class);
            setAvailable.setAccessible(true);
            setAvailable.invoke(info, true);
            cachedWifiInfo = info;
            return info;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Network syntheticNetwork() {
        Network existing = cachedNetwork;
        if (existing != null) {
            return existing;
        }
        try {
            Constructor<Network> ctor = Network.class.getDeclaredConstructor(int.class);
            ctor.setAccessible(true);
            Network network = ctor.newInstance(100);
            cachedNetwork = network;
            return network;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static NetworkCapabilities syntheticCapabilities() {
        NetworkCapabilities existing = cachedCapabilities;
        if (existing != null) {
            return existing;
        }
        try {
            Constructor<NetworkCapabilities> ctor = NetworkCapabilities.class.getDeclaredConstructor();
            ctor.setAccessible(true);
            NetworkCapabilities capabilities = ctor.newInstance();
            cachedCapabilities = capabilities;
            return capabilities;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private OfflineConnectivity() {
    }
}
