// Runs in the extension's isolated world. Scroll calls made here use the browser's
// original methods, not the page-world versions that page.js guards, so the
// jump button still works while the lock is on.
(() => {
  const STORAGE_KEY = "chatgpt-scroll-lock";
  const CHANGE_EVENT = "chatgpt-scroll-lock-change";
  const MESSAGE_SELECTOR =
    "[data-message-author-role], [data-message-id], [data-turn-id], [data-testid^='conversation-turn']";

  const ICONS = {
    locked: `<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/></svg>`,
    unlocked: `<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 7.5-2"/></svg>`,
    bottom: `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4v13M6 11l6 6 6-6M6 20h12"/></svg>`,
  };

  function readLocked() {
    try {
      return localStorage.getItem(STORAGE_KEY) === "on";
    } catch {
      return false;
    }
  }

  function writeLocked(value) {
    try {
      localStorage.setItem(STORAGE_KEY, value ? "on" : "off");
    } catch {
      // The page world still receives the change event below.
    }
    window.dispatchEvent(new CustomEvent(CHANGE_EVENT, { detail: value }));
  }

  function isScrollable(element) {
    const { overflowY } = getComputedStyle(element);
    return (overflowY === "auto" || overflowY === "scroll") && element.scrollHeight > element.clientHeight;
  }

  function conversationScroller() {
    const messages = document.querySelectorAll(MESSAGE_SELECTOR);
    let node = messages[messages.length - 1]?.parentElement;
    while (node && node !== document.body) {
      if (isScrollable(node)) {
        return node;
      }
      node = node.parentElement;
    }
    return document.scrollingElement;
  }

  function jumpToBottom() {
    const scroller = conversationScroller();
    scroller?.scrollTo({ top: scroller.scrollHeight, behavior: "smooth" });
  }

  function mount() {
    if (document.getElementById("chatgpt-scroll-lock")) {
      return;
    }
    const host = document.createElement("div");
    host.id = "chatgpt-scroll-lock";
    host.setAttribute("data-copy-ignore", "true");
    const root = host.attachShadow({ mode: "open" });
    root.innerHTML = `
      <style>
        :host {
          all: initial;
          --surface: #ffffff;
          --text: #27272a;
          --border: #e4e4e7;
          --hover: #f4f4f5;
          --active: #ecfdf5;
          --accent: #047857;
          position: fixed;
          /* Sits above Better Copy's launcher in the same corner. */
          right: max(20px, env(safe-area-inset-right));
          bottom: calc(max(20px, env(safe-area-inset-bottom)) + 46px);
          z-index: 2147483646;
          display: flex;
          flex-direction: column;
          gap: 8px;
          color: var(--text);
        }
        :host-context(html.dark) {
          --surface: #242426;
          --text: #f4f4f5;
          --border: #3f3f46;
          --hover: #303034;
          --active: #163b32;
          --accent: #6ee7b7;
        }
        button {
          display: grid;
          place-items: center;
          width: 36px;
          height: 36px;
          padding: 0;
          border: 1px solid var(--border);
          border-radius: 50%;
          background: var(--surface);
          color: inherit;
          box-shadow: 0 3px 14px #0002;
          cursor: pointer;
          transition: background 160ms ease, transform 160ms ease;
        }
        button:hover { background: var(--hover); transform: translateY(-2px); }
        button:focus-visible { outline: 2px solid var(--accent); outline-offset: 4px; }
        button[aria-pressed="true"] { background: var(--active); color: var(--accent); border-color: var(--accent); }
        button[hidden] { display: none; }
        svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
      </style>
      <button id="bottom" type="button" title="Jump to the bottom" aria-label="Jump to the bottom">${ICONS.bottom}</button>
      <button id="lock" type="button"></button>
    `;
    const lock = root.getElementById("lock");
    const bottom = root.getElementById("bottom");

    function render(value) {
      const label = value ? "Auto-scroll is off. Click to let ChatGPT scroll again." : "Stop ChatGPT from scrolling by itself";
      lock.innerHTML = value ? ICONS.locked : ICONS.unlocked;
      lock.setAttribute("aria-pressed", String(value));
      lock.title = label;
      lock.setAttribute("aria-label", label);
      bottom.hidden = !value;
    }

    lock.addEventListener("click", () => {
      const value = lock.getAttribute("aria-pressed") !== "true";
      writeLocked(value);
      render(value);
    });
    bottom.addEventListener("click", jumpToBottom);
    window.addEventListener("storage", (event) => {
      if (event.key === STORAGE_KEY) {
        render(event.newValue === "on");
      }
    });

    render(readLocked());
    document.body.append(host);
  }

  if (document.body) {
    mount();
  } else {
    document.addEventListener("DOMContentLoaded", mount, { once: true });
  }
  // React can replace the body's children; put the control back if it disappears.
  new MutationObserver(() => {
    if (document.body && !document.getElementById("chatgpt-scroll-lock")) {
      mount();
    }
  }).observe(document.documentElement, { childList: true, subtree: true });
})();
