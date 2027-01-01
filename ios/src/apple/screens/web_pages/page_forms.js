// Page-world document-start script for `navigator.sendBeacon` and `<form>` submission body staging.
//
// Injected after `page_bodies.js` by `setup.rs` only on pages with own schemes or offline/record
// mode. Uses private `window.__gbInit` helpers from `page_schemes.js` and `page_bodies.js` and
// preserves the real submitter (`formaction`, `formmethod`, name/value) via `requestSubmit`.
//
// Main parts: `navigator.sendBeacon` wrapper and `<form>` submitter-preserving staging hooks.
(() => {
  const initChannel = window.__gbInit;
  const bridge = initChannel ? initChannel.getBridge() : null;
  const bodyApi = initChannel ? initChannel.getBodyApi() : null;
  if (!initChannel || !bridge || !bodyApi || !initChannel.claimForms()) return;

  const { encoder, maskFunction, toVirtual, resolveAbsolute } = bridge;
  const { MAX_STAGED_BYTES, needsBodyCapture, postCredentials, stageBytes, serializeFormData, serializeBodyAsync } =
    bodyApi;

  if (navigator && typeof navigator.sendBeacon === "function") {
    const originalBeacon = navigator.sendBeacon;
    const wrappedBeacon = function sendBeacon(url, data) {
      const rawUrl = String(url);
      const rewritten = toVirtual(rawUrl);
      const resolved = resolveAbsolute(rawUrl);
      if (rewritten === rawUrl && (data === null || data === undefined || !needsBodyCapture(resolved, "POST"))) {
        return originalBeacon.call(this, url, data);
      }
      if (data === null || data === undefined) return originalBeacon.call(this, rewritten);
      if (typeof data === "string" && data.length > MAX_STAGED_BYTES) return false;
      if (data instanceof ArrayBuffer && data.byteLength > MAX_STAGED_BYTES) return false;
      if (ArrayBuffer.isView(data) && data.byteLength > MAX_STAGED_BYTES) return false;
      if (typeof Blob !== "undefined" && data instanceof Blob && data.size > MAX_STAGED_BYTES) return false;
      serializeBodyAsync(data)
        .then(async (serialized) => {
          if (!serialized) {
            originalBeacon.call(navigator, rewritten);
            return;
          }
          const staged = stageBytes("POST", resolved, serialized.contentType, serialized.bytes, true);
          const ack = await staged.promise;
          if (!ack || !ack.ok) return;
          postCredentials("POST", resolved, "include");
          const blob = new Blob([serialized.bytes], { type: serialized.contentType || "application/octet-stream" });
          originalBeacon.call(navigator, rewritten, blob);
        })
        .catch(() => {});
      return true;
    };
    navigator.sendBeacon = maskFunction(wrappedBeacon, originalBeacon, "sendBeacon");
  }

  if (typeof HTMLFormElement !== "undefined") {
    const originalSubmit = HTMLFormElement.prototype.submit;
    const originalRequestSubmit = HTMLFormElement.prototype.requestSubmit;
    const bypassedForms = new WeakSet();

    // Capture-phase listener prevents double-firing page submit listeners when we re-trigger
    // requestSubmit(submitter), while leaving defaultPrevented false so the real submitter goes through.
    window.addEventListener(
      "submit",
      (event) => {
        const form = event.target;
        if (form instanceof HTMLFormElement && bypassedForms.has(form)) {
          bypassedForms.delete(form);
          event.stopImmediatePropagation();
        }
      },
      true
    );

    const submitPreservingSubmitter = (form, submitter, rewrittenAction) => {
      let restoreAction = null;
      if (rewrittenAction !== null) {
        if (submitter && submitter.hasAttribute && submitter.hasAttribute("formaction")) {
          const previous = submitter.getAttribute("formaction");
          submitter.setAttribute("formaction", rewrittenAction);
          restoreAction = () => {
            if (previous === null) submitter.removeAttribute("formaction");
            else submitter.setAttribute("formaction", previous);
          };
        } else {
          const previous = form.getAttribute("action");
          form.setAttribute("action", rewrittenAction);
          restoreAction = () => {
            if (previous === null) form.removeAttribute("action");
            else form.setAttribute("action", previous);
          };
        }
      }
      try {
        if (submitter && typeof originalRequestSubmit === "function") {
          bypassedForms.add(form);
          originalRequestSubmit.call(form, submitter);
        } else {
          originalSubmit.call(form);
        }
      } finally {
        if (restoreAction) Promise.resolve().then(restoreAction);
      }
    };

    const stageFormAndSubmit = (form, submitter) => {
      const actionValue =
        (submitter && submitter.getAttribute && submitter.getAttribute("formaction")) ||
        form.getAttribute("action") ||
        window.location.href;
      const methodValue = (
        (submitter && submitter.getAttribute && submitter.getAttribute("formmethod")) ||
        form.getAttribute("method") ||
        "GET"
      ).toUpperCase();
      const rewritten = toVirtual(actionValue);
      const resolved = resolveAbsolute(actionValue);
      const actionOverride = rewritten !== actionValue ? rewritten : null;
      if (methodValue !== "POST" || !needsBodyCapture(resolved, "POST")) {
        submitPreservingSubmitter(form, submitter, actionOverride);
        return;
      }
      const formData = submitter ? new FormData(form, submitter) : new FormData(form);
      const encoding = (
        (submitter && submitter.getAttribute && submitter.getAttribute("formenctype")) ||
        form.enctype ||
        ""
      ).toLowerCase();
      const serialize =
        encoding === "multipart/form-data"
          ? serializeFormData(formData)
          : Promise.resolve().then(() => {
              const params = new URLSearchParams();
              for (const [key, value] of formData.entries()) {
                params.append(key, typeof value === "string" ? value : value.name || "");
              }
              return { bytes: encoder.encode(params.toString()), contentType: "application/x-www-form-urlencoded" };
            });
      serialize
        .then(async (serialized) => {
          const staged = stageBytes("POST", resolved, serialized.contentType, serialized.bytes, true);
          const ack = await staged.promise;
          if (!ack || !ack.ok) return;
          postCredentials("POST", resolved, "include");
          submitPreservingSubmitter(form, submitter, actionOverride);
        })
        .catch(() => {});
    };

    const wrappedSubmit = function submit() {
      const actionValue = this.getAttribute("action") || window.location.href;
      const methodValue = (this.getAttribute("method") || "GET").toUpperCase();
      const rewritten = toVirtual(actionValue);
      const resolved = resolveAbsolute(actionValue);
      if (rewritten === actionValue && (methodValue !== "POST" || !needsBodyCapture(resolved, "POST"))) {
        return originalSubmit.call(this);
      }
      stageFormAndSubmit(this, null);
    };
    HTMLFormElement.prototype.submit = maskFunction(wrappedSubmit, originalSubmit, "submit");

    window.addEventListener(
      "submit",
      (event) => {
        if (event.defaultPrevented) return;
        const form = event.target;
        if (!(form instanceof HTMLFormElement)) return;
        const submitter = event.submitter || null;
        const actionValue =
          (submitter && submitter.getAttribute && submitter.getAttribute("formaction")) ||
          form.getAttribute("action") ||
          window.location.href;
        const methodValue = (
          (submitter && submitter.getAttribute && submitter.getAttribute("formmethod")) ||
          form.getAttribute("method") ||
          "GET"
        ).toUpperCase();
        const rewritten = toVirtual(actionValue);
        const resolved = resolveAbsolute(actionValue);
        if (rewritten !== actionValue || (methodValue === "POST" && needsBodyCapture(resolved, "POST"))) {
          event.preventDefault();
          stageFormAndSubmit(form, submitter);
        }
      },
      false
    );
  }
})();
