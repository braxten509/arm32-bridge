// Page-world document-start script that captures request bodies and credentials modes when needed.
//
// Injected after `page_schemes.js` by `setup.rs` only on pages with own schemes or offline/record
// mode, and skipped on ordinary online pages. Uses private `window.__gbInit` (deleted by
// `page_media.js`) so the per-document staging secret is never visible to page scripts.
//
// Main parts: authenticated body staging transport with 32 MiB refusal, body serializers (async and
// sync), and stealth wrappers for `fetch`, `XMLHttpRequest`, `navigator.sendBeacon`, and `<form>`.
(() => {
  const initChannel = window.__gbInit;
  const bridge = initChannel ? initChannel.getBridge() : null;
  if (!initChannel || !bridge || !initChannel.claimBodies()) return;
  const { config, schemeSet, encoder, maskFunction, toVirtual, fromVirtual, resolveAbsolute, isVirtualUrl, isSameOrigin } =
    bridge;
  const host = window.gamebridgeHost;
  const documentSecret = initChannel.secret;
  const BODY_HEADER = "X-GameBridge-Body-Id";
  const MAX_STAGED_BYTES = 32 * 1024 * 1024;
  const LOCAL_ID_SHIFT = 1048576;

  const pageIsVirtual = () => isVirtualUrl(window.location.href);
  const needsBodyCapture = (resolvedUrl, method) => {
    const upper = String(method || "GET").toUpperCase();
    if (upper === "GET" || upper === "HEAD") return false;
    if (config.captureAll || isVirtualUrl(resolvedUrl) || pageIsVirtual()) return true;
    const colon = resolvedUrl.indexOf(":");
    return colon > 0 && schemeSet.has(resolvedUrl.slice(0, colon).toLowerCase());
  };
  const needsCredentialsHint = (resolvedUrl) => {
    if (!host) return false;
    if (config.captureAll) return /^https?:\/\//i.test(resolvedUrl);
    return pageIsVirtual() && /^https?:\/\//i.test(resolvedUrl) && !isVirtualUrl(resolvedUrl);
  };
  const postCredentials = (method, resolvedUrl, mode) => {
    if (!needsCredentialsHint(resolvedUrl)) return;
    host.postMessage("cred:" + documentSecret + ":" + JSON.stringify([method, resolvedUrl, mode || "same-origin"]));
  };

  // ----- Authenticated staged body transport over gamebridgeHost -----

  let nextLocalBodyId = 1;
  const bodyAcknowledgements = new Map();
  initChannel.setBodyAckHandler((payload) => {
    const parts = String(payload).split(":");
    const localKey = parts[0];
    const ok = parts[1] === "1";
    const serverId = Number(parts[2] || 0);
    const resolve = bodyAcknowledgements.get(localKey);
    if (resolve) {
      bodyAcknowledgements.delete(localKey);
      resolve({ ok, serverId });
    }
  });
  const uint8ToBase64 = (bytes) => {
    const chunkSize = 0x8000;
    let binary = "";
    for (let i = 0; i < bytes.length; i += chunkSize) {
      binary += String.fromCharCode.apply(null, bytes.subarray(i, i + chunkSize));
    }
    return btoa(binary);
  };
  const predictedServerId = (localId) => {
    const documentId = initChannel.getDocumentId();
    if (documentId > 0 && localId > 0 && localId < LOCAL_ID_SHIFT) {
      return documentId * LOCAL_ID_SHIFT + localId;
    }
    return 0;
  };
  const stageBytes = (method, resolvedUrl, contentType, bytes, waitAcknowledgement) => {
    if (!host) return { localId: 0, serverId: 0, promise: Promise.resolve({ ok: true, serverId: 0 }) };
    if (bytes.byteLength > MAX_STAGED_BYTES) {
      return { localId: 0, serverId: 0, promise: Promise.resolve({ ok: false, serverId: 0 }) };
    }
    const localId = nextLocalBodyId;
    nextLocalBodyId += 1;
    const localText = String(localId);
    const predicted = predictedServerId(localId);
    const promise = waitAcknowledgement
      ? new Promise((resolve) => bodyAcknowledgements.set(localText, resolve))
      : Promise.resolve({ ok: true, serverId: predicted });
    const header = JSON.stringify([localId, method.toUpperCase(), resolvedUrl, contentType || "", bytes.byteLength]);
    host.postMessage("bodyStart:" + documentSecret + ":" + header);
    const sliceSize = 196608;
    for (let offset = 0; offset < bytes.length; offset += sliceSize) {
      const slice = bytes.subarray(offset, offset + sliceSize);
      host.postMessage("bodyChunk:" + documentSecret + ":" + localText + ":" + uint8ToBase64(slice));
    }
    host.postMessage("bodyEnd:" + documentSecret + ":" + localText);
    return { localId, serverId: predicted, promise };
  };
  const dropStaged = (localId) => {
    if (!host || !localId) return;
    bodyAcknowledgements.delete(String(localId));
    host.postMessage("bodyDrop:" + documentSecret + ":" + localId);
  };

  // ----- Body serialization (all Fetch/XHR/Beacon/Form body kinds) -----

  const escapeQuoted = (text) => String(text).replace(/\r/g, "%0D").replace(/\n/g, "%0A").replace(/"/g, "%22");
  const concatBytes = (parts) => {
    let total = 0;
    for (const part of parts) total += part.byteLength;
    const out = new Uint8Array(total);
    let offset = 0;
    for (const part of parts) {
      out.set(part, offset);
      offset += part.byteLength;
    }
    return out;
  };
  const serializeFormData = async (formData) => {
    const boundary = "----GameBridgeFormBoundary" + Math.random().toString(36).slice(2) + Date.now().toString(36);
    const parts = [];
    for (const [name, value] of formData.entries()) {
      parts.push(encoder.encode(`--${boundary}\r\n`));
      if (typeof value === "string") {
        parts.push(encoder.encode(`Content-Disposition: form-data; name="${escapeQuoted(name)}"\r\n\r\n`));
        parts.push(encoder.encode(value));
        parts.push(encoder.encode("\r\n"));
      } else {
        const fileName = value && typeof value.name === "string" ? value.name : "blob";
        const mime = value && value.type ? value.type : "application/octet-stream";
        parts.push(
          encoder.encode(
            `Content-Disposition: form-data; name="${escapeQuoted(name)}"; filename="${escapeQuoted(fileName)}"\r\nContent-Type: ${mime}\r\n\r\n`
          )
        );
        parts.push(new Uint8Array(await value.arrayBuffer()));
        parts.push(encoder.encode("\r\n"));
      }
    }
    parts.push(encoder.encode(`--${boundary}--\r\n`));
    return { bytes: concatBytes(parts), contentType: `multipart/form-data; boundary=${boundary}` };
  };
  const serializeBodyAsync = async (body) => {
    if (body === null || body === undefined) return null;
    if (typeof body === "string") return { bytes: encoder.encode(body), contentType: "text/plain;charset=UTF-8" };
    if (body instanceof ArrayBuffer) return { bytes: new Uint8Array(body.slice(0)), contentType: "" };
    if (ArrayBuffer.isView(body)) {
      return {
        bytes: new Uint8Array(body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength)),
        contentType: "",
      };
    }
    if (typeof URLSearchParams !== "undefined" && body instanceof URLSearchParams) {
      return { bytes: encoder.encode(body.toString()), contentType: "application/x-www-form-urlencoded;charset=UTF-8" };
    }
    if (typeof FormData !== "undefined" && body instanceof FormData) return await serializeFormData(body);
    if (typeof Blob !== "undefined" && body instanceof Blob) {
      return { bytes: new Uint8Array(await body.arrayBuffer()), contentType: body.type || "" };
    }
    if (typeof ReadableStream !== "undefined" && body instanceof ReadableStream) {
      const reader = body.getReader();
      const chunks = [];
      let total = 0;
      while (true) {
        const step = await reader.read();
        if (step.done) break;
        let view = null;
        if (step.value instanceof Uint8Array) view = step.value;
        else if (ArrayBuffer.isView(step.value)) {
          view = new Uint8Array(step.value.buffer, step.value.byteOffset, step.value.byteLength);
        } else if (step.value instanceof ArrayBuffer) {
          view = new Uint8Array(step.value);
        }
        if (view) {
          total += view.byteLength;
          if (total > MAX_STAGED_BYTES) {
            try {
              await reader.cancel();
            } catch (_) {}
            throw new TypeError("Request body exceeds staging limit");
          }
          chunks.push(view);
        }
      }
      return { bytes: concatBytes(chunks), contentType: "" };
    }
    return { bytes: encoder.encode(String(body)), contentType: "text/plain;charset=UTF-8" };
  };

  const originalFetch = window.fetch ? window.fetch.bind(window) : null;
  const originalFetchFunction = window.fetch;
  const originalXhr = window.XMLHttpRequest;
  const originalXhrOpen = originalXhr ? originalXhr.prototype.open : null;
  const originalXhrSetHeader = originalXhr ? originalXhr.prototype.setRequestHeader : null;
  const originalXhrSend = originalXhr ? originalXhr.prototype.send : null;
  const originalXhrAbort = originalXhr ? originalXhr.prototype.abort : null;
  const originalResponseUrlDescriptor = originalXhr
    ? Object.getOwnPropertyDescriptor(originalXhr.prototype, "responseURL")
    : null;

  const serializeBodySync = (body) => {
    if (body === null || body === undefined) return null;
    if (typeof body === "string") return { bytes: encoder.encode(body), contentType: "text/plain;charset=UTF-8" };
    if (body instanceof ArrayBuffer) return { bytes: new Uint8Array(body.slice(0)), contentType: "" };
    if (ArrayBuffer.isView(body)) {
      return {
        bytes: new Uint8Array(body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength)),
        contentType: "",
      };
    }
    if (typeof URLSearchParams !== "undefined" && body instanceof URLSearchParams) {
      return { bytes: encoder.encode(body.toString()), contentType: "application/x-www-form-urlencoded;charset=UTF-8" };
    }
    if (typeof FormData !== "undefined" && body instanceof FormData) {
      const boundary = "----GameBridgeFormBoundary" + Math.random().toString(36).slice(2) + Date.now().toString(36);
      const parts = [];
      for (const [name, value] of body.entries()) {
        parts.push(encoder.encode(`--${boundary}\r\n`));
        if (typeof value === "string") {
          parts.push(encoder.encode(`Content-Disposition: form-data; name="${escapeQuoted(name)}"\r\n\r\n`));
          parts.push(encoder.encode(value));
          parts.push(encoder.encode("\r\n"));
        } else {
          const fileName = value && typeof value.name === "string" ? value.name : "blob";
          const mime = value && value.type ? value.type : "application/octet-stream";
          const blobBytes = serializeBodySync(value);
          parts.push(
            encoder.encode(
              `Content-Disposition: form-data; name="${escapeQuoted(name)}"; filename="${escapeQuoted(fileName)}"\r\nContent-Type: ${mime}\r\n\r\n`
            )
          );
          if (blobBytes && blobBytes.bytes) parts.push(blobBytes.bytes);
          parts.push(encoder.encode("\r\n"));
        }
      }
      parts.push(encoder.encode(`--${boundary}--\r\n`));
      return { bytes: concatBytes(parts), contentType: `multipart/form-data; boundary=${boundary}` };
    }
    if (typeof Document !== "undefined" && body instanceof Document) {
      return {
        bytes: encoder.encode(new XMLSerializer().serializeToString(body)),
        contentType: "application/xml;charset=UTF-8",
      };
    }
    if (typeof Blob !== "undefined" && body instanceof Blob) {
      try {
        const blobUrl = URL.createObjectURL(body);
        const reader = new originalXhr();
        originalXhrOpen.call(reader, "GET", blobUrl, false);
        reader.overrideMimeType("text/plain; charset=x-user-defined");
        originalXhrSend.call(reader, null);
        URL.revokeObjectURL(blobUrl);
        const text = reader.responseText || "";
        const bytes = new Uint8Array(text.length);
        for (let i = 0; i < text.length; i += 1) bytes[i] = text.charCodeAt(i) & 0xff;
        return { bytes, contentType: body.type || "" };
      } catch (_) {
        return { bytes: new Uint8Array(0), contentType: body.type || "" };
      }
    }
    return { bytes: encoder.encode(String(body)), contentType: "text/plain;charset=UTF-8" };
  };

  // ----- Wrap fetch, XMLHttpRequest, sendBeacon, and HTMLFormElement -----

  const translateResponseUrl = (response) => {
    if (response && response.url && isVirtualUrl(response.url)) {
      try {
        Object.defineProperty(response, "url", {
          value: fromVirtual(response.url),
          configurable: true,
        });
      } catch (_) {}
    }
    return response;
  };

  if (originalFetch && originalFetchFunction) {
    const wrappedFetch = function fetch(input, init) {
      const isRequest = typeof Request !== "undefined" && input instanceof Request;
      const rawUrl = isRequest ? input.url : input instanceof URL ? input.href : String(input);
      const rewritten = toVirtual(rawUrl);
      const resolved = resolveAbsolute(rawUrl);
      const method = (init && init.method ? String(init.method) : isRequest ? input.method : "GET").toUpperCase();
      const credentials = (init && init.credentials) || (isRequest ? input.credentials : "same-origin");
      const hasBody =
        (init && init.body !== undefined && init.body !== null) ||
        (isRequest && input.body !== null && (!init || init.body === undefined));
      const capture = hasBody && needsBodyCapture(resolved, method);
      const virtualOrigin = pageIsVirtual();
      const foreignFromVirtual = virtualOrigin && !isVirtualUrl(resolved) && /^https?:\/\//i.test(resolved);
      if (rewritten === rawUrl && !capture && !virtualOrigin && !needsCredentialsHint(resolved)) {
        return originalFetch(input, init);
      }
      const signal = (init && init.signal) || (isRequest ? input.signal : undefined);
      if (signal && signal.aborted) {
        return Promise.reject(new DOMException("The operation was aborted.", "AbortError"));
      }
      if (!capture && rewritten === rawUrl && !foreignFromVirtual) {
        postCredentials(method, resolved, credentials);
        return originalFetch(input, init).then(translateResponseUrl);
      }
      return (async () => {
        const headers = new Headers(isRequest ? input.headers : undefined);
        if (init && init.headers) new Headers(init.headers).forEach((value, key) => headers.set(key, value));
        let bodyToSend = init && init.body !== undefined ? init.body : undefined;
        let stagedLocalId = 0;
        if (capture) {
          let serialized;
          if (init && init.body !== undefined) {
            serialized = await serializeBodyAsync(init.body);
          } else if (isRequest) {
            const buffer = await input.clone().arrayBuffer();
            serialized = { bytes: new Uint8Array(buffer), contentType: headers.get("Content-Type") || "" };
          }
          if (signal && signal.aborted) throw new DOMException("The operation was aborted.", "AbortError");
          if (serialized) {
            const effectiveType = headers.get("Content-Type") || serialized.contentType;
            if (serialized.contentType && !headers.has("Content-Type")) {
              headers.set("Content-Type", serialized.contentType);
            }
            const staged = stageBytes(method, resolved, effectiveType, serialized.bytes, true);
            stagedLocalId = staged.localId;
            const ack = signal
              ? await Promise.race([
                  staged.promise,
                  new Promise((_, reject) => {
                    const onAbort = () => {
                      dropStaged(stagedLocalId);
                      reject(new DOMException("The operation was aborted.", "AbortError"));
                    };
                    if (signal.aborted) onAbort();
                    else signal.addEventListener("abort", onAbort, { once: true });
                  }),
                ])
              : await staged.promise;
            if (!ack || !ack.ok) {
              throw new TypeError("Request body exceeds staging limit");
            }
            if (ack.serverId > 0 && isSameOrigin(resolved) && isVirtualUrl(resolved)) {
              headers.set(BODY_HEADER, String(ack.serverId));
            }
            bodyToSend = serialized.bytes;
          }
        }
        postCredentials(method, resolved, credentials);
        const explicitPolicy = (init && init.referrerPolicy) || (isRequest ? input.referrerPolicy : "");
        const nextInit = {
          method,
          headers,
          mode: (init && init.mode) || (isRequest ? input.mode : undefined),
          credentials,
          cache: (init && init.cache) || (isRequest ? input.cache : undefined),
          redirect: (init && init.redirect) || (isRequest ? input.redirect : undefined),
          referrer: (init && init.referrer) || (isRequest ? input.referrer : undefined),
          referrerPolicy: explicitPolicy || (foreignFromVirtual ? "no-referrer" : undefined),
          integrity: (init && init.integrity) || (isRequest ? input.integrity : undefined),
          keepalive: init && init.keepalive !== undefined ? init.keepalive : isRequest ? input.keepalive : undefined,
          signal,
        };
        if (method !== "GET" && method !== "HEAD" && bodyToSend !== undefined) nextInit.body = bodyToSend;
        try {
          const response = await originalFetch(rewritten, nextInit);
          return translateResponseUrl(response);
        } catch (error) {
          dropStaged(stagedLocalId);
          throw error;
        }
      })();
    };
    window.fetch = maskFunction(wrappedFetch, originalFetchFunction, "fetch");
  }

  if (originalXhr && originalXhrOpen && originalXhrSend && originalXhrAbort && originalXhrSetHeader) {
    const xhrState = new WeakMap();
    const wrappedOpen = function open(method, url, asyncFlag, user, password) {
      const rawUrl = String(url);
      const rewritten = toVirtual(rawUrl);
      const resolved = resolveAbsolute(rawUrl);
      xhrState.set(this, {
        method: String(method || "GET").toUpperCase(),
        rawUrl,
        rewritten,
        resolved,
        asyncFlag: asyncFlag !== false,
        contentType: "",
        staging: false,
        aborted: false,
        stagedLocalId: 0,
      });
      if (arguments.length <= 2) return originalXhrOpen.call(this, method, rewritten);
      if (arguments.length === 3) return originalXhrOpen.call(this, method, rewritten, asyncFlag);
      if (arguments.length === 4) return originalXhrOpen.call(this, method, rewritten, asyncFlag, user);
      return originalXhrOpen.call(this, method, rewritten, asyncFlag, user, password);
    };
    const wrappedSetHeader = function setRequestHeader(name, value) {
      const state = xhrState.get(this);
      if (state && String(name).toLowerCase() === "content-type") state.contentType = String(value);
      return originalXhrSetHeader.call(this, name, value);
    };
    const wrappedAbort = function abort() {
      const state = xhrState.get(this);
      if (state && state.staging) {
        state.aborted = true;
        state.staging = false;
        dropStaged(state.stagedLocalId);
        state.stagedLocalId = 0;
        try {
          if (this.upload) {
            this.upload.dispatchEvent(new ProgressEvent("abort"));
            this.upload.dispatchEvent(new ProgressEvent("loadend"));
          }
          this.dispatchEvent(new ProgressEvent("abort"));
          this.dispatchEvent(new ProgressEvent("loadend"));
        } catch (_) {}
        return;
      }
      return originalXhrAbort.call(this);
    };
    const wrappedSend = function send(body) {
      const state = xhrState.get(this);
      if (!state) return originalXhrSend.call(this, body);
      const credentials = this.withCredentials ? "include" : "same-origin";
      if (body === null || body === undefined || !needsBodyCapture(state.resolved, state.method)) {
        postCredentials(state.method, state.resolved, credentials);
        return originalXhrSend.call(this, body);
      }
      const useHeader = isSameOrigin(state.resolved) && isVirtualUrl(state.resolved);
      if (!state.asyncFlag) {
        const serialized = serializeBodySync(body);
        if (serialized) {
          if (serialized.bytes.byteLength > MAX_STAGED_BYTES) {
            throw new DOMException("Request body exceeds staging limit", "NetworkError");
          }
          const effectiveType = state.contentType || serialized.contentType;
          if (serialized.contentType && !state.contentType) {
            try {
              originalXhrSetHeader.call(this, "Content-Type", serialized.contentType);
            } catch (_) {}
          }
          const staged = stageBytes(state.method, state.resolved, effectiveType, serialized.bytes, false);
          if (useHeader && staged.serverId > 0) {
            try {
              originalXhrSetHeader.call(this, BODY_HEADER, String(staged.serverId));
            } catch (_) {}
          }
          postCredentials(state.method, state.resolved, credentials);
          return originalXhrSend.call(this, serialized.bytes);
        }
        postCredentials(state.method, state.resolved, credentials);
        return originalXhrSend.call(this, body);
      }
      state.staging = true;
      state.aborted = false;
      serializeBodyAsync(body)
        .then(async (serialized) => {
          if (state.aborted) return;
          if (!serialized) {
            state.staging = false;
            postCredentials(state.method, state.resolved, credentials);
            originalXhrSend.call(this, body);
            return;
          }
          const effectiveType = state.contentType || serialized.contentType;
          if (serialized.contentType && !state.contentType) {
            try {
              originalXhrSetHeader.call(this, "Content-Type", serialized.contentType);
            } catch (_) {}
          }
          const staged = stageBytes(state.method, state.resolved, effectiveType, serialized.bytes, true);
          state.stagedLocalId = staged.localId;
          const ack = await staged.promise;
          if (state.aborted) {
            dropStaged(staged.localId);
            return;
          }
          state.staging = false;
          if (!ack || !ack.ok) {
            try {
              if (this.upload) {
                this.upload.dispatchEvent(new ProgressEvent("error"));
                this.upload.dispatchEvent(new ProgressEvent("loadend"));
              }
              this.dispatchEvent(new ProgressEvent("error"));
              this.dispatchEvent(new ProgressEvent("loadend"));
            } catch (_) {}
            return;
          }
          if (useHeader && ack.serverId > 0) {
            try {
              originalXhrSetHeader.call(this, BODY_HEADER, String(ack.serverId));
            } catch (_) {}
          }
          postCredentials(state.method, state.resolved, credentials);
          originalXhrSend.call(this, serialized.bytes);
        })
        .catch(() => {
          state.staging = false;
          try {
            this.dispatchEvent(new ProgressEvent("error"));
            this.dispatchEvent(new ProgressEvent("loadend"));
          } catch (_) {}
        });
    };
    originalXhr.prototype.open = maskFunction(wrappedOpen, originalXhrOpen, "open");
    originalXhr.prototype.setRequestHeader = maskFunction(wrappedSetHeader, originalXhrSetHeader, "setRequestHeader");
    originalXhr.prototype.abort = maskFunction(wrappedAbort, originalXhrAbort, "abort");
    originalXhr.prototype.send = maskFunction(wrappedSend, originalXhrSend, "send");
    if (originalResponseUrlDescriptor && originalResponseUrlDescriptor.get) {
      const originalGetter = originalResponseUrlDescriptor.get;
      Object.defineProperty(originalXhr.prototype, "responseURL", {
        configurable: true,
        enumerable: originalResponseUrlDescriptor.enumerable,
        get: maskFunction(
          function responseURL() {
            const actual = originalGetter.call(this);
            return actual && isVirtualUrl(actual) ? fromVirtual(actual) : actual;
          },
          originalGetter,
          "get responseURL"
        ),
      });
    }
  }

  initChannel.setBodyApi(
    Object.freeze({
      MAX_STAGED_BYTES,
      needsBodyCapture,
      postCredentials,
      stageBytes,
      serializeFormData,
      serializeBodyAsync,
    })
  );
})();
