// Runs first in each page and content world, and joins it with the app.
//
// It gives the page `webkit.messageHandlers` for the app's handler names, and a name of its own (`gamebridgePage`), by
// which the phone app knows which page a script's late answer waits for.
//
// Put in by `set_up` in mod.rs, which fills in the handlers' names. The phone app adds the host object (IosWebPage.kt).
// A message is "message", its number, ":" and its name and body; an answer starts with the same number and ":", as the
// app may answer in any order.
(() => {
  const host = window.gamebridgeHost;
  if (!host || window.gamebridgePage) return;
  const page = Date.now().toString(36) + Math.random().toString(36);
  Object.defineProperty(window, "gamebridgePage", { value: page });
  const waiting = new Map();
  let newest = 0;
  host.onmessage = (event) => {
    const mark = event.data.indexOf(":");
    const number = Number(event.data.slice(0, mark));
    const next = waiting.get(number);
    if (!next) return;
    waiting.delete(number);
    const text = event.data.slice(mark + 1);
    const answer = text ? JSON.parse(text) : {};
    if ("error" in answer) next.reject(new Error(answer.error));
    else next.resolve(answer.reply === null ? undefined : answer.reply);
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
  for (const name of NAMES) handlers[name] = handlerOf(name);
  const kit = window.webkit || {};
  kit.messageHandlers = handlers;
  window.webkit = kit;
  Object.defineProperty(window, "gamebridgeNames", {
    value: (names) => {
      for (const name of Object.keys(handlers)) if (!names.includes(name)) delete handlers[name];
      for (const name of names) if (!handlers[name]) handlers[name] = handlerOf(name);
    },
  });
  if (window.top === window) host.postMessage("hello" + page);
})();
