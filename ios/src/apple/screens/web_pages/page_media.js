// Page-world document-start script for media autoplay policies, inline video, media control, and audio resume.
//
// Injected last at document start in every frame of the page world by `setup.rs` with the page's
// media configuration filled in. Reads and deletes the private `window.__gbInit` handoff so no
// internal secrets remain accessible to page scripts, avoids prototype patches on ordinary online
// pages, and retries failed audio resumption on subsequent real user touches.
//
// Main parts: authenticated subframe focus reporting, split audio/video gesture gating, inline video
// fullscreen fallback, `AudioContext` tracking with pending retry, and private media control dispatch.
(() => {
  const initChannel = window.__gbInit;
  if (!initChannel) return;
  const bridge = initChannel.getBridge();
  const documentSecret = initChannel.secret || "";
  // Remove the private handoff before any page script executes.
  try {
    delete window.__gbInit;
  } catch (_) {}

  const config = MEDIA_CONFIG;
  const maskFunction = bridge ? bridge.maskFunction : (wrapped) => wrapped;
  const host = window.gamebridgeHost;

  // Report authenticated subframe clicks/submits so subframe navigation checks can identify the frame.
  if (window.top !== window && host && documentSecret) {
    const notifyFrame = () => {
      host.postMessage("frameFocus:" + documentSecret);
    };
    window.addEventListener("click", notifyFrame, { capture: true, passive: true });
    window.addEventListener("submit", notifyFrame, { capture: true, passive: true });
  }

  const mediaMask = Number(config.mediaMask || 0);
  const inlineMedia = Boolean(config.inlineMedia);
  let hasGesture = false;
  let mediaSuspended = false;
  const suspendedElements = new Set();
  const suspendedContexts = new Set();
  const pausedByLeaveElements = new Set();
  const pausedByLeaveContexts = new Set();
  const pendingResumeElements = new Set();
  const pendingResumeContexts = new Set();
  const trackedContexts = new Set();

  const tryResumePending = () => {
    if (mediaSuspended) return;
    for (const context of Array.from(pendingResumeContexts)) {
      if (!context || context.state === "closed" || context.state === "running") {
        pendingResumeContexts.delete(context);
        continue;
      }
      try {
        const result = context.resume();
        if (result && typeof result.then === "function") {
          result
            .then(() => {
              if (context.state === "running") pendingResumeContexts.delete(context);
            })
            .catch(() => {});
        }
      } catch (_) {}
    }
    for (const element of Array.from(pendingResumeElements)) {
      if (!element || !element.isConnected || element.ended || !element.paused) {
        pendingResumeElements.delete(element);
        continue;
      }
      try {
        const result = element.play();
        if (result && typeof result.then === "function") {
          result
            .then(() => {
              if (!element.paused) pendingResumeElements.delete(element);
            })
            .catch(() => {});
        }
      } catch (_) {}
    }
  };

  const onRealGesture = (event) => {
    if (event && event.isTrusted === false) return;
    hasGesture = true;
    if (pendingResumeContexts.size > 0 || pendingResumeElements.size > 0) {
      tryResumePending();
    }
  };
  for (const eventName of ["pointerdown", "touchstart", "mousedown", "click", "keydown"]) {
    window.addEventListener(eventName, onRealGesture, { capture: true, passive: true });
  }
  const hasUserActivation = () =>
    hasGesture || Boolean(navigator.userActivation && navigator.userActivation.hasBeenActive);

  const wrapAudioContext = (name) => {
    const Original = window[name];
    if (typeof Original !== "function") return;
    const Wrapped = function AudioContext() {
      const instance = new Original(...arguments);
      trackedContexts.add(typeof WeakRef === "function" ? new WeakRef(instance) : instance);
      return instance;
    };
    Wrapped.prototype = Original.prototype;
    Object.setPrototypeOf(Wrapped, Original);
    window[name] = maskFunction(Wrapped, Original, name);
    if (Original.prototype && typeof Original.prototype.resume === "function") {
      const originalResume = Original.prototype.resume;
      const wrappedResume = function resume() {
        if (mediaSuspended) return Promise.resolve();
        if ((mediaMask & 1) !== 0 && (mediaMask & 3) !== 3 && !hasUserActivation()) {
          return Promise.reject(new DOMException("The request is not allowed by the user agent.", "NotAllowedError"));
        }
        return originalResume.call(this);
      };
      Original.prototype.resume = maskFunction(wrappedResume, originalResume, "resume");
    }
    if (Original.prototype && typeof Original.prototype.suspend === "function") {
      const originalSuspend = Original.prototype.suspend;
      const wrappedSuspend = function suspend() {
        pendingResumeContexts.delete(this);
        return originalSuspend.call(this);
      };
      Original.prototype.suspend = maskFunction(wrappedSuspend, originalSuspend, "suspend");
    }
  };
  // Only wrap media prototypes when our stealth bridge is active or single-kind gesture gating is requested,
  // leaving AudioContext and HTMLMediaElement completely untouched native functions on ordinary online pages.
  const shouldPatchPrototypes = Boolean(bridge) || mediaMask === 1 || mediaMask === 2;
  if (shouldPatchPrototypes) {
    wrapAudioContext("AudioContext");
    wrapAudioContext("webkitAudioContext");
  }

  const liveContexts = () => {
    const list = [];
    for (const reference of Array.from(trackedContexts)) {
      const context = typeof WeakRef === "function" && reference instanceof WeakRef ? reference.deref() : reference;
      if (!context || context.state === "closed") trackedContexts.delete(reference);
      else list.push(context);
    }
    return list;
  };
  const allMediaElements = () => {
    const found = [];
    const visit = (root) => {
      if (!root || !root.querySelectorAll) return;
      for (const element of root.querySelectorAll("audio,video")) found.push(element);
      for (const element of root.querySelectorAll("*")) {
        if (element.shadowRoot) visit(element.shadowRoot);
      }
    };
    visit(document);
    return found;
  };

  if (shouldPatchPrototypes && typeof HTMLMediaElement !== "undefined" && typeof HTMLMediaElement.prototype.play === "function") {
    const originalPlay = HTMLMediaElement.prototype.play;
    const wrappedPlay = function play() {
      if (mediaSuspended) {
        return Promise.reject(new DOMException("Media playback is suspended.", "NotAllowedError"));
      }
      if ((mediaMask === 1 || mediaMask === 2) && !hasUserActivation()) {
        const isVideo = this.tagName === "VIDEO";
        const needsTap = isVideo
          ? (mediaMask & 2) !== 0 || (!this.muted && (mediaMask & 1) !== 0)
          : (mediaMask & 1) !== 0;
        if (needsTap) {
          return Promise.reject(
            new DOMException(
              "The request is not allowed by the user agent or the platform in the current context.",
              "NotAllowedError"
            )
          );
        }
      }
      return originalPlay.call(this);
    };
    HTMLMediaElement.prototype.play = maskFunction(wrappedPlay, originalPlay, "play");
  }
  if (shouldPatchPrototypes && typeof HTMLMediaElement !== "undefined" && typeof HTMLMediaElement.prototype.pause === "function") {
    const originalPause = HTMLMediaElement.prototype.pause;
    const wrappedPause = function pause() {
      pendingResumeElements.delete(this);
      return originalPause.call(this);
    };
    HTMLMediaElement.prototype.pause = maskFunction(wrappedPause, originalPause, "pause");
  }

  if (!inlineMedia && typeof HTMLVideoElement !== "undefined") {
    document.addEventListener(
      "play",
      (event) => {
        const target = event.target;
        if (!(target instanceof HTMLVideoElement)) return;
        if (document.fullscreenElement === target) return;
        if (typeof target.requestFullscreen === "function") target.requestFullscreen().catch(() => {});
      },
      true
    );
  } else if (Boolean(bridge) && typeof HTMLVideoElement !== "undefined" && !HTMLVideoElement.prototype.webkitEnterFullscreen) {
    HTMLVideoElement.prototype.webkitEnterFullscreen = function webkitEnterFullscreen() {
      if (typeof this.requestFullscreen === "function") this.requestFullscreen().catch(() => {});
    };
  }

  initChannel.setMediaHandler((action) => {
      const elements = allMediaElements();
      const contexts = liveContexts();
      if (action === "pause") {
        pendingResumeElements.clear();
        pendingResumeContexts.clear();
        for (const element of elements) {
          try {
            element.pause();
          } catch (_) {}
        }
        for (const context of contexts) {
          if (context.state === "running") context.suspend().catch(() => {});
        }
        return 0;
      }
      if (action === "suspend") {
        mediaSuspended = true;
        pendingResumeElements.clear();
        pendingResumeContexts.clear();
        for (const element of elements) {
          if (!element.paused && !element.ended) {
            suspendedElements.add(element);
            try {
              element.pause();
            } catch (_) {}
          }
        }
        for (const context of contexts) {
          if (context.state === "running") {
            suspendedContexts.add(context);
            context.suspend().catch(() => {});
          }
        }
        return 0;
      }
      if (action === "resume") {
        mediaSuspended = false;
        for (const element of Array.from(suspendedElements)) {
          suspendedElements.delete(element);
          pendingResumeElements.add(element);
        }
        for (const context of Array.from(suspendedContexts)) {
          suspendedContexts.delete(context);
          pendingResumeContexts.add(context);
        }
        tryResumePending();
        return 0;
      }
      if (action === "close") {
        try {
          if (document.fullscreenElement && document.exitFullscreen) document.exitFullscreen().catch(() => {});
          if (document.pictureInPictureElement && document.exitPictureInPicture) {
            document.exitPictureInPicture().catch(() => {});
          }
        } catch (_) {}
        return 0;
      }
      if (action === "appPause") {
        pausedByLeaveElements.clear();
        pausedByLeaveContexts.clear();
        for (const element of elements) {
          if (!element.paused && !element.ended) pausedByLeaveElements.add(element);
        }
        for (const context of contexts) {
          if (context.state === "running") pausedByLeaveContexts.add(context);
        }
        return 0;
      }
      if (action === "appResume") {
        if (!mediaSuspended) {
          for (const context of Array.from(pausedByLeaveContexts)) {
            pausedByLeaveContexts.delete(context);
            if (context.state === "suspended" || context.state === "interrupted") {
              pendingResumeContexts.add(context);
            }
          }
          for (const context of contexts) {
            if (context.state === "interrupted") pendingResumeContexts.add(context);
          }
          for (const element of Array.from(pausedByLeaveElements)) {
            pausedByLeaveElements.delete(element);
            if (element.paused && !element.ended) pendingResumeElements.add(element);
          }
          tryResumePending();
        }
        return 0;
      }
      if (action === "state") {
        const hasMedia = elements.length > 0 || contexts.length > 0;
        if (mediaSuspended && hasMedia) return 3;
        for (const element of elements) {
          if (!element.paused && !element.ended) return 1;
        }
        for (const context of contexts) {
          if (context.state === "running") return 1;
        }
        for (const element of elements) {
          if (element.readyState > 0 || element.currentSrc || element.src) return 2;
        }
        if (contexts.length > 0) return 2;
        return 0;
      }
      return 0;
  });
})();
