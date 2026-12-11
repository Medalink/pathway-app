(() => {
  const lab = window.parent.overlayLab;
  const nativeSetTimeout = window.setTimeout.bind(window);
  window.setTimeout = (fn, ms, ...rest) => (lab.holdCards && ms >= lab.HOLD_FROM_MS ? 0 : nativeSetTimeout(fn, ms, ...rest));
  window.__TAURI__ = {
    core: { invoke: (cmd, args) => lab.invoke(cmd, args ?? {}) },
    event: { listen: async (event, handler) => lab.listen(window, event, handler) },
  };
  const cursor = (payload) => lab.emitTo(window, "wayofexile:overlay-cursor", payload);
  document.addEventListener("mousemove", (event) => cursor({ x: event.clientX, y: event.clientY }));
  document.addEventListener("mouseleave", () => cursor(null));
})();
