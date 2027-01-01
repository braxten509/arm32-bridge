// Runs first in every frame and content world, joining that frame with the app.
//
// Gives each frame `webkit.messageHandlers` for the app's handler names, creates an unguessable
// per-document secret shared privately with our own document-start scripts (removed before any
// page script runs), and announces the frame via "hello" so Android binds it to its real origin.
//
// Put in by `setup.rs`, which fills in the handler list and page-world flag. The phone app adds `gamebridgeHost`.
(() => {
  const host = window.gamebridgeHost;
  if (!host || window.gamebridgePage) return;
  const randomHex = (byteCount) => {
    try {
      if (window.crypto && typeof window.crypto.getRandomValues === "function") {
        const bytes = new Uint8Array(byteCount);
        window.crypto.getRandomValues(bytes);
        let text = "";
        for (let i = 0; i < bytes.length; i += 1) text += bytes[i].toString(16).padStart(2, "0");
        return text;
      }
    } catch (_) {}
    let fallback = "";
    for (let i = 0; i < byteCount; i += 1) {
      fallback += Math.floor(Math.random() * 256)
        .toString(16)
        .padStart(2, "0");
    }
    return fallback;
  };
  const page = Date.now().toString(36) + "-" + randomHex(8);
  const documentSecret = randomHex(16);
  let documentId = 0;
  let bodyAckHandler = null;
  let mediaHandler = null;
  let privateBridge = null;
  let privateBodyApi = null;
  let bodiesClaimed = false;
  let formsClaimed = false;

  Object.defineProperty(window, "gamebridgePage", { value: page });

  if (IS_PAGE_WORLD) {
    Object.defineProperty(window, "__gbInit", {
      configurable: true,
      value: {
        secret: documentSecret,
        getDocumentId: () => documentId,
        setBodyAckHandler: (callback) => {
          bodyAckHandler = callback;
        },
        setMediaHandler: (callback) => {
          mediaHandler = callback;
        },
        setBridge: (bridgeObject) => {
          privateBridge = bridgeObject;
        },
        getBridge: () => privateBridge,
        claimBodies: () => {
          if (bodiesClaimed) return false;
          bodiesClaimed = true;
          return true;
        },
        setBodyApi: (apiObject) => {
          privateBodyApi = apiObject;
        },
        getBodyApi: () => privateBodyApi,
        claimForms: () => {
          if (formsClaimed) return false;
          formsClaimed = true;
          return true;
        },
      },
    });
  }

  const waiting = new Map();
  let newest = 0;
  const previousOnMessage = host.onmessage;
  host.onmessage = (event) => {
    const data = event.data;
    if (typeof data === "string") {
      if (data.startsWith("doc:")) {
        const parsed = Number(data.slice(4));
        if (Number.isSafeInteger(parsed) && parsed > 0) documentId = parsed;
        return;
      }
      if (data.startsWith("bodyAck:")) {
        if (typeof bodyAckHandler === "function") bodyAckHandler(data.slice(8));
        return;
      }
      if (data.startsWith("media:")) {
        const rest = data.slice(6);
        const colon = rest.indexOf(":");
        const requestId = colon > 0 ? rest.slice(0, colon) : "0";
        const action = colon > 0 ? rest.slice(colon + 1) : rest;
        const state = typeof mediaHandler === "function" ? Number(mediaHandler(action) || 0) : 0;
        if (requestId !== "0") host.postMessage("mediaState:" + documentSecret + ":" + requestId + ":" + state);
        return;
      }
      const mark = data.indexOf(":");
      if (mark > 0) {
        const number = Number(data.slice(0, mark));
        const next = waiting.get(number);
        if (next) {
          waiting.delete(number);
          const text = data.slice(mark + 1);
          const answer = text ? JSON.parse(text) : {};
          if ("error" in answer) next.reject(new Error(answer.error));
          else next.resolve(answer.reply === null ? undefined : answer.reply);
          return;
        }
      }
    }
    if (typeof previousOnMessage === "function") previousOnMessage(event);
  };
  const handlerOf = (name) =>
    Object.freeze({
      postMessage(body) {
        const text = JSON.stringify([name, body === undefined ? null : body]);
        return new Promise((resolve, reject) => {
          newest += 1;
          waiting.set(newest, { resolve, reject });
          host.postMessage("message" + newest + ":" + text);
        });
      },
    });
  const handlers = {};
  const ensureWebkitHandlers = () => {
    const kit = window.webkit || {};
    kit.messageHandlers = handlers;
    window.webkit = kit;
  };
  if (NAMES.length > 0) {
    for (const name of NAMES) handlers[name] = handlerOf(name);
    ensureWebkitHandlers();
  }
  Object.defineProperty(window, "gamebridgeNames", {
    value: (names) => {
      for (const name of Object.keys(handlers)) if (!names.includes(name)) delete handlers[name];
      for (const name of names) if (!handlers[name]) handlers[name] = handlerOf(name);
      if (names.length > 0) ensureWebkitHandlers();
    },
  });
  const href = String(window.location && window.location.href ? window.location.href : "");
  host.postMessage("hello" + documentSecret + "\n" + page + "\n" + href);
})();
