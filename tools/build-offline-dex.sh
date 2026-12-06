#!/bin/bash
# Builds converter/assets/offline.dex: Game Bridge's offline network adapters and provider (offline/java).
#
# Generates tiny compile-only stub interfaces in a temporary directory for shaded Apache forks
# (`ch.boye.httpclientandroidlib`, `cz.msebera.android.httpclient`) and OkHttp 2/3/4 so the adapters
# compile with exact Dalvik method signatures without packing any third-party classes into offline.dex.
#
# Run after changing files under offline/java; the resulting dex is checked in. Uses javac and Android d8.
# Main parts, in order: create compile-only stubs, compile offline/java, build classes.dex with d8.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SDK=${ANDROID_HOME:-$HOME/Android/Sdk}
TOOLS=$SDK/build-tools/37.0.0
PLATFORM=$SDK/platforms/android-36
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

STUBS="$WORK/stubs-src"
STUB_CLASSES="$WORK/stubs-classes"
mkdir -p \
    "$STUBS/ch/boye/httpclientandroidlib/client/methods" \
    "$STUBS/ch/boye/httpclientandroidlib/protocol" \
    "$STUBS/cz/msebera/android/httpclient/client/methods" \
    "$STUBS/cz/msebera/android/httpclient/protocol" \
    "$STUBS/com/squareup/okhttp" \
    "$STUBS/okhttp3" \
    "$STUB_CLASSES" \
    "$WORK/classes"

cat >"$STUBS/ch/boye/httpclientandroidlib/HttpHost.java" <<'EOF'
package ch.boye.httpclientandroidlib;
public class HttpHost {}
EOF
cat >"$STUBS/ch/boye/httpclientandroidlib/HttpRequest.java" <<'EOF'
package ch.boye.httpclientandroidlib;
public interface HttpRequest {}
EOF
cat >"$STUBS/ch/boye/httpclientandroidlib/HttpResponse.java" <<'EOF'
package ch.boye.httpclientandroidlib;
public interface HttpResponse {}
EOF
cat >"$STUBS/ch/boye/httpclientandroidlib/protocol/HttpContext.java" <<'EOF'
package ch.boye.httpclientandroidlib.protocol;
public interface HttpContext {}
EOF
cat >"$STUBS/ch/boye/httpclientandroidlib/client/methods/HttpUriRequest.java" <<'EOF'
package ch.boye.httpclientandroidlib.client.methods;
import ch.boye.httpclientandroidlib.HttpRequest;
public interface HttpUriRequest extends HttpRequest {}
EOF
cat >"$STUBS/ch/boye/httpclientandroidlib/client/HttpClient.java" <<'EOF'
package ch.boye.httpclientandroidlib.client;
import ch.boye.httpclientandroidlib.*;
import ch.boye.httpclientandroidlib.client.methods.HttpUriRequest;
import ch.boye.httpclientandroidlib.protocol.HttpContext;
import java.io.IOException;
public interface HttpClient {
    HttpResponse execute(HttpUriRequest request) throws IOException;
    HttpResponse execute(HttpUriRequest request, HttpContext context) throws IOException;
    HttpResponse execute(HttpHost target, HttpRequest request) throws IOException;
    HttpResponse execute(HttpHost target, HttpRequest request, HttpContext context) throws IOException;
}
EOF

cat >"$STUBS/cz/msebera/android/httpclient/HttpHost.java" <<'EOF'
package cz.msebera.android.httpclient;
public class HttpHost {}
EOF
cat >"$STUBS/cz/msebera/android/httpclient/HttpRequest.java" <<'EOF'
package cz.msebera.android.httpclient;
public interface HttpRequest {}
EOF
cat >"$STUBS/cz/msebera/android/httpclient/HttpResponse.java" <<'EOF'
package cz.msebera.android.httpclient;
public interface HttpResponse {}
EOF
cat >"$STUBS/cz/msebera/android/httpclient/protocol/HttpContext.java" <<'EOF'
package cz.msebera.android.httpclient.protocol;
public interface HttpContext {}
EOF
cat >"$STUBS/cz/msebera/android/httpclient/client/methods/HttpUriRequest.java" <<'EOF'
package cz.msebera.android.httpclient.client.methods;
import cz.msebera.android.httpclient.HttpRequest;
public interface HttpUriRequest extends HttpRequest {}
EOF
cat >"$STUBS/cz/msebera/android/httpclient/client/HttpClient.java" <<'EOF'
package cz.msebera.android.httpclient.client;
import cz.msebera.android.httpclient.*;
import cz.msebera.android.httpclient.client.methods.HttpUriRequest;
import cz.msebera.android.httpclient.protocol.HttpContext;
import java.io.IOException;
public interface HttpClient {
    HttpResponse execute(HttpUriRequest request) throws IOException;
    HttpResponse execute(HttpUriRequest request, HttpContext context) throws IOException;
    HttpResponse execute(HttpHost target, HttpRequest request) throws IOException;
    HttpResponse execute(HttpHost target, HttpRequest request, HttpContext context) throws IOException;
}
EOF

cat >"$STUBS/com/squareup/okhttp/Protocol.java" <<'EOF'
package com.squareup.okhttp;
public enum Protocol { HTTP_1_1 }
EOF
cat >"$STUBS/com/squareup/okhttp/MediaType.java" <<'EOF'
package com.squareup.okhttp;
public final class MediaType { public static MediaType parse(String value) { return null; } }
EOF
cat >"$STUBS/com/squareup/okhttp/Headers.java" <<'EOF'
package com.squareup.okhttp;
public final class Headers {
    public int size() { return 0; }
    public String name(int index) { return null; }
    public String value(int index) { return null; }
}
EOF
cat >"$STUBS/com/squareup/okhttp/RequestBody.java" <<'EOF'
package com.squareup.okhttp;
public abstract class RequestBody {}
EOF
cat >"$STUBS/com/squareup/okhttp/Request.java" <<'EOF'
package com.squareup.okhttp;
import java.net.URL;
public final class Request {
    public URL url() { return null; }
    public String method() { return null; }
    public Headers headers() { return null; }
    public RequestBody body() { return null; }
}
EOF
cat >"$STUBS/com/squareup/okhttp/ResponseBody.java" <<'EOF'
package com.squareup.okhttp;
import java.io.IOException;
public abstract class ResponseBody {
    public abstract MediaType contentType();
    public byte[] bytes() throws IOException { return null; }
    public static ResponseBody create(MediaType type, byte[] content) { return null; }
}
EOF
cat >"$STUBS/com/squareup/okhttp/Response.java" <<'EOF'
package com.squareup.okhttp;
public final class Response {
    public int code() { return 0; }
    public Headers headers() { return null; }
    public ResponseBody body() { return null; }
    public Builder newBuilder() { return null; }
    public static class Builder {
        public Builder request(Request request) { return this; }
        public Builder protocol(Protocol protocol) { return this; }
        public Builder code(int code) { return this; }
        public Builder message(String message) { return this; }
        public Builder addHeader(String name, String value) { return this; }
        public Builder body(ResponseBody body) { return this; }
        public Response build() { return null; }
    }
}
EOF
cat >"$STUBS/com/squareup/okhttp/Call.java" <<'EOF'
package com.squareup.okhttp;
public class Call {}
EOF
cat >"$STUBS/com/squareup/okhttp/Interceptor.java" <<'EOF'
package com.squareup.okhttp;
import java.io.IOException;
public interface Interceptor {
    Response intercept(Chain chain) throws IOException;
    interface Chain {
        Request request();
        Response proceed(Request request) throws IOException;
    }
}
EOF
cat >"$STUBS/com/squareup/okhttp/OkHttpClient.java" <<'EOF'
package com.squareup.okhttp;
import java.util.List;
public class OkHttpClient {
    public List<Interceptor> interceptors() { return null; }
    public Call newCall(Request request) { return null; }
}
EOF

cat >"$STUBS/okhttp3/Protocol.java" <<'EOF'
package okhttp3;
public enum Protocol { HTTP_1_1 }
EOF
cat >"$STUBS/okhttp3/MediaType.java" <<'EOF'
package okhttp3;
public final class MediaType { public static MediaType parse(String value) { return null; } }
EOF
cat >"$STUBS/okhttp3/HttpUrl.java" <<'EOF'
package okhttp3;
import java.net.URL;
public final class HttpUrl { public URL url() { return null; } }
EOF
cat >"$STUBS/okhttp3/Headers.java" <<'EOF'
package okhttp3;
public final class Headers {
    public int size() { return 0; }
    public String name(int index) { return null; }
    public String value(int index) { return null; }
}
EOF
cat >"$STUBS/okhttp3/RequestBody.java" <<'EOF'
package okhttp3;
public abstract class RequestBody {}
EOF
cat >"$STUBS/okhttp3/Request.java" <<'EOF'
package okhttp3;
public final class Request {
    public HttpUrl url() { return null; }
    public String method() { return null; }
    public Headers headers() { return null; }
    public RequestBody body() { return null; }
}
EOF
cat >"$STUBS/okhttp3/ResponseBody.java" <<'EOF'
package okhttp3;
import java.io.IOException;
public abstract class ResponseBody {
    public abstract MediaType contentType();
    public byte[] bytes() throws IOException { return null; }
    public static ResponseBody create(MediaType type, byte[] content) { return null; }
}
EOF
cat >"$STUBS/okhttp3/Response.java" <<'EOF'
package okhttp3;
public final class Response {
    public int code() { return 0; }
    public Headers headers() { return null; }
    public ResponseBody body() { return null; }
    public Builder newBuilder() { return null; }
    public static class Builder {
        public Builder request(Request request) { return this; }
        public Builder protocol(Protocol protocol) { return this; }
        public Builder code(int code) { return this; }
        public Builder message(String message) { return this; }
        public Builder addHeader(String name, String value) { return this; }
        public Builder body(ResponseBody body) { return this; }
        public Response build() { return null; }
    }
}
EOF
cat >"$STUBS/okhttp3/Call.java" <<'EOF'
package okhttp3;
public interface Call {}
EOF
cat >"$STUBS/okhttp3/Interceptor.java" <<'EOF'
package okhttp3;
import java.io.IOException;
public interface Interceptor {
    Response intercept(Chain chain) throws IOException;
    interface Chain {
        Request request();
        Response proceed(Request request) throws IOException;
    }
}
EOF
cat >"$STUBS/okhttp3/OkHttpClient.java" <<'EOF'
package okhttp3;
import java.util.List;
public class OkHttpClient {
    public List<Interceptor> interceptors() { return null; }
    public Builder newBuilder() { return null; }
    public Call newCall(Request request) { return null; }
    public static class Builder {
        public List<Interceptor> interceptors() { return null; }
        public Builder addInterceptor(Interceptor interceptor) { return this; }
        public OkHttpClient build() { return null; }
    }
}
EOF

mapfile -t stub_sources < <(find "$STUBS" -name '*.java')
javac --release 8 -nowarn -d "$STUB_CLASSES" "${stub_sources[@]}"

CP="$PLATFORM/android.jar:$PLATFORM/optional/org.apache.http.legacy.jar:$STUB_CLASSES"
mapfile -t sources < <(find "$ROOT/offline/java" -name '*.java')
javac --release 8 -nowarn -cp "$CP" -d "$WORK/classes" "${sources[@]}"
mapfile -t class_files < <(find "$WORK/classes" -name '*.class')
"$TOOLS/d8" --release --min-api 21 \
    --lib "$PLATFORM/android.jar" \
    --classpath "$PLATFORM/optional/org.apache.http.legacy.jar" \
    --classpath "$STUB_CLASSES" \
    --output "$WORK" "${class_files[@]}"
cp "$WORK/classes.dex" "$ROOT/converter/assets/offline.dex"
ls -la "$ROOT/converter/assets/offline.dex"
