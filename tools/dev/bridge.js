(() => {
  const listeners = new Map();
  const inLab = window.parent !== window && window.parent.overlayLab;

  const fire = (event, payload) => {
    for (const handler of [...(listeners.get(event) ?? [])]) handler({ event, payload });
  };

  const invoke = async (cmd, args) => {
    if (cmd === "copy_text") {
      await navigator.clipboard?.writeText(args?.text ?? "").catch(() => {});
      return null;
    }
    const answer = await fetch("/ipc", { method: "POST", body: JSON.stringify({ cmd, args: args ?? {} }) });
    const body = await answer.json();
    if (!body.ok) throw body.error;
    return body.value;
  };

  const listen = async (event, handler) => {
    const list = listeners.get(event) ?? [];
    list.push(handler);
    listeners.set(event, list);
    return () => list.splice(list.indexOf(handler), 1);
  };

  const ignore = () => Promise.resolve();
  const currentWindow = {
    minimize: ignore,
    toggleMaximize: ignore,
    startDragging: ignore,
    close: ignore,
    isMaximized: () => Promise.resolve(false),
    onResized: () => ignore(),
  };

  window.__TAURI__ = { core: { invoke }, event: { listen }, window: { getCurrentWindow: () => currentWindow } };

  const swapStylesheets = () => {
    for (const link of document.querySelectorAll('link[rel="stylesheet"]')) {
      const next = link.cloneNode();
      const url = new URL(link.href);
      url.searchParams.set("dev", String(Date.now()));
      next.href = url.href;
      next.addEventListener("load", () => link.remove());
      link.after(next);
    }
  };

  let connected = false;
  const source = new EventSource("/events");
  source.addEventListener("open", () => {
    if (connected) location.reload();
    connected = true;
  });
  source.addEventListener("message", (message) => {
    const data = JSON.parse(message.data);
    if (data.event) fire(data.event, data.payload);
    else if (data.reload === "css") swapStylesheets();
    else if (data.reload) location.reload();
  });

  document.addEventListener("mousemove", (event) => fire("wayofexile:overlay-cursor", { x: event.clientX, y: event.clientY }));
  document.addEventListener("mouseleave", () => fire("wayofexile:overlay-cursor", null));

  if (inLab) {
    const lab = window.parent.overlayLab;
    const nativeSetTimeout = window.setTimeout.bind(window);
    window.setTimeout = (fn, ms, ...rest) => (lab.holdCards && ms >= lab.HOLD_FROM_MS ? 0 : nativeSetTimeout(fn, ms, ...rest));
  }
})();
