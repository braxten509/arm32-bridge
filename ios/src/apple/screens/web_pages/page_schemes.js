// Page-world document-start script for own-scheme URL translation, function stealth, and DOM/CSS rewriting.
//
// Injected by `setup.rs` only when own schemes or offline/record mode are active, and exits early
// on ordinary online http(s) pages without patching `Function.prototype.toString` or DOM APIs.
// Passes private helpers to `page_bodies.js` through `window.__gbInit` (deleted by `page_media.js`).
//
// Main parts: early exit for normal online pages, stealth function masking, lossless own-scheme <->
// virtual HTTPS mapping, document.referrer translation, and DOM/CSS own-scheme URL rewriting.
(() => {
  const initChannel = window.__gbInit;
  if (!initChannel || initChannel.getBridge()) return;
  const config = BRIDGE_CONFIG;
  const schemes = Array.isArray(config.schemes) ? config.schemes.map((item) => String(item).toLowerCase()) : [];
  const schemeSet = new Set(schemes);
  const VIRTUAL_SUFFIX = ".gamebridge.invalid";

  const isVirtualUrl = (url) => {
    try {
      return new URL(url).hostname.toLowerCase().endsWith(VIRTUAL_SUFFIX);
    } catch (_) {
      return false;
    }
  };
  const currentHref = String(window.location && window.location.href ? window.location.href : "");
  const currentProtocol = String(window.location && window.location.protocol ? window.location.protocol : "");
  const onVirtualPage = isVirtualUrl(currentHref);
  // Skip every prototype wrapper on ordinary online pages (for example, OAuth/sign-in pages).
  if (!onVirtualPage && !config.captureAll && currentProtocol !== "file:") {
    return;
  }

  // ----- Function stealth (preserve toString, name, length) -----

  const nativeStrings = new WeakMap();
  const originalFunctionToString = Function.prototype.toString;
  const maskFunction = (wrapped, original, fallbackName) => {
    const label = original && original.name ? original.name : fallbackName || "";
    const text = original ? originalFunctionToString.call(original) : `function ${label}() { [native code] }`;
    nativeStrings.set(wrapped, text);
    try {
      Object.defineProperty(wrapped, "name", { value: label, configurable: true });
      if (original && typeof original.length === "number") {
        Object.defineProperty(wrapped, "length", { value: original.length, configurable: true });
      }
    } catch (_) {}
    return wrapped;
  };
  const wrappedToString = function toString() {
    if (nativeStrings.has(this)) return nativeStrings.get(this);
    return originalFunctionToString.call(this);
  };
  maskFunction(wrappedToString, originalFunctionToString, "toString");
  try {
    Function.prototype.toString = wrappedToString;
  } catch (_) {}

  // ----- Own-scheme <-> virtual HTTPS translation (mirrors schemes.rs) -----

  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const hexEncode = (bytes) => {
    let out = "";
    for (let i = 0; i < bytes.length; i += 1) {
      out += bytes[i].toString(16).padStart(2, "0");
    }
    return out;
  };
  const hexDecode = (text) => {
    if (text.length % 2 !== 0) return null;
    const out = new Uint8Array(text.length / 2);
    for (let i = 0; i < out.length; i += 1) {
      const value = parseInt(text.slice(i * 2, i * 2 + 2), 16);
      if (Number.isNaN(value)) return null;
      out[i] = value;
    }
    return out;
  };
  const encodeScheme = (scheme) => {
    if (/^[a-z0-9]{1,63}$/.test(scheme) && !scheme.startsWith("z0-")) return scheme;
    return "z0-" + hexEncode(encoder.encode(scheme));
  };
  const decodeScheme = (label) => {
    const lower = label.toLowerCase();
    if (lower.startsWith("z0-")) {
      const bytes = hexDecode(lower.slice(3));
      return bytes ? decoder.decode(bytes) : null;
    }
    return /^[a-z0-9]+$/.test(lower) ? lower : null;
  };
  const isPlainHost = (hostText) => {
    if (!hostText || hostText.length > 180) return false;
    return hostText.split(".").every((label) => {
      return (
        label.length >= 1 &&
        label.length <= 63 &&
        !label.startsWith("-") &&
        !label.endsWith("-") &&
        /^[a-z0-9-]+$/.test(label)
      );
    });
  };
  const splitHostPort = (authority) => {
    if (authority.startsWith("[")) {
      const close = authority.indexOf("]");
      if (close >= 0) {
        const rest = authority.slice(close + 1);
        const port = rest.startsWith(":") ? Number(rest.slice(1)) : 0;
        return [authority.slice(0, close + 1), Number.isInteger(port) && port > 0 && port <= 65535 ? port : 0];
      }
      return [authority, 0];
    }
    const colon = authority.lastIndexOf(":");
    if (colon >= 0) {
      const digits = authority.slice(colon + 1);
      if (/^\d+$/.test(digits)) {
        const port = Number(digits);
        if (port > 0 && port <= 65535) return [authority.slice(0, colon), port];
      }
    }
    return [authority, 0];
  };
  const toVirtual = (rawUrl) => {
    if (typeof rawUrl !== "string" || schemeSet.size === 0) return rawUrl;
    const colon = rawUrl.indexOf(":");
    if (colon <= 0) return rawUrl;
    const scheme = rawUrl.slice(0, colon).toLowerCase();
    if (!schemeSet.has(scheme)) return rawUrl;
    const afterColon = rawUrl.slice(colon + 1);
    const schemeLabel = encodeScheme(scheme);
    if (!afterColon.startsWith("//")) {
      const hadSlash = afterColon.startsWith("/");
      const rest = hadSlash ? afterColon.slice(1) : afterColon;
      return `https://none.${hadSlash ? "o1" : "o0"}.${schemeLabel}${VIRTUAL_SUFFIX}/${rest}`;
    }
    const afterSlashes = afterColon.slice(2);
    let end = afterSlashes.length;
    for (const mark of ["/", "?", "#"]) {
      const position = afterSlashes.indexOf(mark);
      if (position >= 0 && position < end) end = position;
    }
    const authority = afterSlashes.slice(0, end);
    const tail = afterSlashes.slice(end);
    const [hostPart, port] = splitHostPort(authority);
    let hostSection = "none";
    let mode = "e";
    if (hostPart) {
      if (isPlainHost(hostPart)) {
        hostSection = hostPart;
        mode = "h";
      } else {
        const hex = hexEncode(encoder.encode(hostPart));
        const chunks = [];
        for (let i = 0; i < hex.length; i += 60) chunks.push(hex.slice(i, i + 60));
        hostSection = chunks.join(".");
        mode = "x";
      }
    }
    return `https://${hostSection}.${mode}${port}.${schemeLabel}${VIRTUAL_SUFFIX}${tail}`;
  };
  const fromVirtual = (rawUrl) => {
    if (typeof rawUrl !== "string" || !/^https:\/\//i.test(rawUrl)) return rawUrl;
    const afterScheme = rawUrl.slice(8);
    let end = afterScheme.length;
    for (const mark of ["/", "?", "#"]) {
      const position = afterScheme.indexOf(mark);
      if (position >= 0 && position < end) end = position;
    }
    const authority = afterScheme.slice(0, end).toLowerCase();
    const tail = afterScheme.slice(end);
    if (!authority.endsWith(VIRTUAL_SUFFIX)) return rawUrl;
    const core = authority.slice(0, -VIRTUAL_SUFFIX.length);
    const lastDot = core.lastIndexOf(".");
    if (lastDot <= 0) return rawUrl;
    const scheme = decodeScheme(core.slice(lastDot + 1));
    if (!scheme) return rawUrl;
    const beforeScheme = core.slice(0, lastDot);
    const metaDot = beforeScheme.lastIndexOf(".");
    if (metaDot <= 0) return rawUrl;
    const hostSection = beforeScheme.slice(0, metaDot);
    const meta = beforeScheme.slice(metaDot + 1);
    const mode = meta[0];
    const port = Number(meta.slice(1));
    if (!Number.isInteger(port) || port < 0 || port > 65535) return rawUrl;
    if (mode === "o") {
      const trimmed = tail.startsWith("/") ? tail.slice(1) : tail;
      return `${scheme}:${port === 1 ? "/" : ""}${trimmed}`;
    }
    let hostPart = "";
    if (mode === "h") hostPart = hostSection;
    else if (mode === "x") {
      const bytes = hexDecode(hostSection.replace(/\./g, ""));
      if (!bytes) return rawUrl;
      hostPart = decoder.decode(bytes);
    } else if (mode !== "e") {
      return rawUrl;
    }
    return `${scheme}://${hostPart}${port > 0 ? ":" + port : ""}${tail}`;
  };
  const resolveAbsolute = (rawUrl) => {
    try {
      const mapped = toVirtual(String(rawUrl));
      return new URL(mapped, document.baseURI || window.location.href).href;
    } catch (_) {
      return toVirtual(String(rawUrl));
    }
  };
  const isSameOrigin = (resolvedUrl) => {
    try {
      return new URL(resolvedUrl).origin === window.location.origin;
    } catch (_) {
      return false;
    }
  };

  initChannel.setBridge(
    Object.freeze({
      config,
      schemeSet,
      encoder,
      maskFunction,
      toVirtual,
      fromVirtual,
      resolveAbsolute,
      isVirtualUrl,
      isSameOrigin,
    })
  );

  // Translate document.referrer if it holds our private virtual HTTPS host.
  if (onVirtualPage && typeof Document !== "undefined") {
    const referrerDescriptor = Object.getOwnPropertyDescriptor(Document.prototype, "referrer");
    if (referrerDescriptor && referrerDescriptor.get && referrerDescriptor.configurable) {
      const originalReferrerGet = referrerDescriptor.get;
      Object.defineProperty(Document.prototype, "referrer", {
        configurable: true,
        enumerable: referrerDescriptor.enumerable,
        get: maskFunction(
          function referrer() {
            const actual = originalReferrerGet.call(this);
            return actual && isVirtualUrl(actual) ? fromVirtual(actual) : actual;
          },
          originalReferrerGet,
          "get referrer"
        ),
      });
    }
  }

  // ----- Rewrite absolute own-scheme URLs created dynamically in DOM and inline CSS -----

  if (schemeSet.size > 0) {
    const rewriteCssText = (text) => {
      if (!text || !text.includes("://")) return text;
      return text.replace(/url\(\s*(['"]?)([^)'"]+)\1\s*\)/gi, (whole, quote, inner) => {
        const mapped = toVirtual(inner.trim());
        return mapped === inner.trim() ? whole : `url(${quote}${mapped}${quote})`;
      });
    };
    const rewriteSrcset = (value) =>
      value
        .split(",")
        .map((part) => {
          const trimmed = part.trim();
          const space = trimmed.search(/\s/);
          return space < 0 ? toVirtual(trimmed) : toVirtual(trimmed.slice(0, space)) + trimmed.slice(space);
        })
        .join(", ");
    const rewriteAttribute = (element, attributeName) => {
      const value = element.getAttribute(attributeName);
      if (!value) return;
      const mapped =
        attributeName === "style"
          ? rewriteCssText(value)
          : attributeName === "srcset"
            ? rewriteSrcset(value)
            : toVirtual(value);
      if (mapped !== value) element.setAttribute(attributeName, mapped);
    };
    const URL_ATTRIBUTES = ["src", "href", "poster", "data", "srcset", "style", "action", "formaction"];
    const scanNode = (node) => {
      if (!node || node.nodeType !== 1) return;
      if (node.tagName === "STYLE" && node.textContent && node.textContent.includes("://")) {
        const mapped = rewriteCssText(node.textContent);
        if (mapped !== node.textContent) node.textContent = mapped;
      }
      for (const attributeName of URL_ATTRIBUTES) {
        if (node.hasAttribute(attributeName)) rewriteAttribute(node, attributeName);
      }
      if (node.querySelectorAll) {
        for (const child of node.querySelectorAll(
          "[src],[href],[poster],[data],[srcset],[style],[action],[formaction],style"
        )) {
          scanNode(child);
        }
      }
    };
    const observer = new MutationObserver((records) => {
      for (const record of records) {
        if (record.type === "attributes" && record.attributeName) {
          rewriteAttribute(record.target, record.attributeName);
        } else if (record.type === "childList") {
          for (const added of record.addedNodes) scanNode(added);
        }
      }
    });
    const startObserver = () => {
      if (document.documentElement) {
        scanNode(document.documentElement);
        observer.observe(document.documentElement, {
          subtree: true,
          childList: true,
          attributes: true,
          attributeFilter: URL_ATTRIBUTES,
        });
      }
    };
    if (document.documentElement) startObserver();
    else document.addEventListener("DOMContentLoaded", startObserver, { once: true });

    const originalSetAttribute = Element.prototype.setAttribute;
    if (originalSetAttribute) {
      const wrappedSetAttribute = function setAttribute(name, value) {
        const lower = String(name).toLowerCase();
        let next = value;
        if (typeof value === "string") {
          if (lower === "style") next = rewriteCssText(value);
          else if (lower === "srcset") next = rewriteSrcset(value);
          else if (URL_ATTRIBUTES.includes(lower)) next = toVirtual(value);
        }
        return originalSetAttribute.call(this, name, next);
      };
      Element.prototype.setAttribute = maskFunction(wrappedSetAttribute, originalSetAttribute, "setAttribute");
    }
    const wrapUrlProperty = (constructorObject, propertyName) => {
      if (!constructorObject || !constructorObject.prototype) return;
      const descriptor = Object.getOwnPropertyDescriptor(constructorObject.prototype, propertyName);
      if (!descriptor || !descriptor.set || !descriptor.configurable) return;
      const originalSet = descriptor.set;
      Object.defineProperty(constructorObject.prototype, propertyName, {
        configurable: true,
        enumerable: descriptor.enumerable,
        get: descriptor.get,
        set: maskFunction(
          function setUrl(value) {
            return originalSet.call(this, typeof value === "string" ? toVirtual(value) : value);
          },
          originalSet,
          "set " + propertyName
        ),
      });
    };
    for (const [constructorObject, propertyName] of [
      [window.HTMLImageElement, "src"],
      [window.HTMLScriptElement, "src"],
      [window.HTMLMediaElement, "src"],
      [window.HTMLSourceElement, "src"],
      [window.HTMLIFrameElement, "src"],
      [window.HTMLEmbedElement, "src"],
      [window.HTMLLinkElement, "href"],
      [window.HTMLAnchorElement, "href"],
      [window.HTMLAreaElement, "href"],
      [window.HTMLFormElement, "action"],
      [window.HTMLButtonElement, "formAction"],
      [window.HTMLInputElement, "formAction"],
      [window.HTMLVideoElement, "poster"],
      [window.HTMLObjectElement, "data"],
    ]) {
      wrapUrlProperty(constructorObject, propertyName);
    }
    if (window.CSSStyleDeclaration && CSSStyleDeclaration.prototype.setProperty) {
      const originalSetProperty = CSSStyleDeclaration.prototype.setProperty;
      const wrappedSetProperty = function setProperty(name, value, priority) {
        const next = typeof value === "string" ? rewriteCssText(value) : value;
        return originalSetProperty.call(this, name, next, priority);
      };
      CSSStyleDeclaration.prototype.setProperty = maskFunction(
        wrappedSetProperty,
        originalSetProperty,
        "setProperty"
      );
    }

    // Rewrite absolute own-scheme URLs passed to Web Workers so they share the page's virtual origin.
    const wrapWorkerConstructor = (name) => {
      const Original = window[name];
      if (typeof Original !== "function") return;
      const Wrapped = function Worker(scriptUrl, options) {
        const mapped =
          scriptUrl instanceof URL
            ? toVirtual(scriptUrl.href)
            : typeof scriptUrl === "string"
              ? toVirtual(scriptUrl)
              : scriptUrl;
        return arguments.length <= 1 ? new Original(mapped) : new Original(mapped, options);
      };
      Wrapped.prototype = Original.prototype;
      Object.setPrototypeOf(Wrapped, Original);
      window[name] = maskFunction(Wrapped, Original, name);
    };
    wrapWorkerConstructor("Worker");
    wrapWorkerConstructor("SharedWorker");

    // Translate absolute own-scheme URLs passed to History.pushState / replaceState.
    if (window.History && History.prototype) {
      for (const methodName of ["pushState", "replaceState"]) {
        const originalHistoryMethod = History.prototype[methodName];
        if (typeof originalHistoryMethod !== "function") continue;
        const wrappedHistoryMethod = function historyState(state, unused, url) {
          if (arguments.length >= 3 && url !== undefined && url !== null) {
            const mapped =
              url instanceof URL ? toVirtual(url.href) : typeof url === "string" ? toVirtual(url) : url;
            return originalHistoryMethod.call(this, state, unused, mapped);
          }
          return originalHistoryMethod.apply(this, arguments);
        };
        History.prototype[methodName] = maskFunction(wrappedHistoryMethod, originalHistoryMethod, methodName);
      }
    }
  }
})();
