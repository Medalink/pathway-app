const INTERACTIVE = "select, button, input, a, textarea, label, [data-no-drag]";

export function initTitlebar() {
  const win = window.__TAURI__?.window?.getCurrentWindow?.();
  const bar = document.getElementById("titlebar");
  const minBtn = document.getElementById("win-min");
  const maxBtn = document.getElementById("win-max");
  const closeBtn = document.getElementById("win-close");
  if (!win || !bar) return;

  bar.addEventListener("mousedown", (event) => {
    if (event.button !== 0 || event.target.closest(INTERACTIVE)) return;
    if (event.detail === 2) win.toggleMaximize().catch(() => {});
    else win.startDragging().catch(() => {});
  });

  minBtn?.addEventListener("click", () => win.minimize().catch(() => {}));
  maxBtn?.addEventListener("click", () => win.toggleMaximize().catch(() => {}));
  closeBtn?.addEventListener("click", () => win.close().catch(() => {}));

  const syncMaximized = async () => {
    try {
      const max = await win.isMaximized();
      document.documentElement.classList.toggle("maximized", max);
      if (maxBtn) {
        const label = max ? "Restore" : "Maximize";
        maxBtn.title = label;
        maxBtn.setAttribute("aria-label", label);
      }
    } catch {}
  };

  win.onResized?.(syncMaximized);
  syncMaximized();
}
