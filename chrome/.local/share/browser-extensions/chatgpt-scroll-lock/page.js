// Runs in the page's own JavaScript world. While the lock is on, the conversation only
// moves when you scroll it yourself:
// 1. ChatGPT's scroll calls (scrollTop, scrollTo, scrollIntoView, focus) are ignored.
// 2. Any other scroll you did not cause (browser scroll anchoring, caret or focus
//    scrolling, script calls captured before this ran) is put back where you left it.
(() => {
  const STORAGE_KEY = "chatgpt-scroll-lock";
  const CHANGE_EVENT = "chatgpt-scroll-lock-change";
  const JUMP_EVENT = "chatgpt-scroll-lock-jump";
  const LOCK_ATTRIBUTE = "data-chatgpt-scroll-lock";
  // ChatGPT scrolls to the bottom when a conversation opens; let that through.
  const NAVIGATION_GRACE_MS = 2000;
  // Wheel, touch and key scrolling keep producing scroll events briefly after the input.
  const USER_INPUT_MS = 600;
  // Smaller moves are layout nudges, not auto-scrolling.
  const MIN_REVERT_PX = 24;
  const SCROLL_KEYS = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "]);

  const nativeScrollTop = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTop");
  const savedTop = new WeakMap();
  let lastScroller = null;
  let locked = readLocked();
  let allowUntil = 0;
  let userUntil = 0;
  let pointerHeld = false;

  function readLocked() {
    try {
      return localStorage.getItem(STORAGE_KEY) === "on";
    } catch {
      return false;
    }
  }

  function setLocked(value) {
    locked = value;
    document.documentElement?.toggleAttribute(LOCK_ATTRIBUTE, value);
  }

  function allowFor(ms) {
    allowUntil = Math.max(allowUntil, performance.now() + ms);
  }

  function scrollAllowed() {
    const now = performance.now();
    return !locked || pointerHeld || now < allowUntil || now < userUntil;
  }

  // The conversation is the tall scroll area; this does not depend on ChatGPT's markup.
  function isConversationScroller(element) {
    return (
      element instanceof Element &&
      element.clientHeight >= window.innerHeight * 0.4 &&
      element.scrollHeight > element.clientHeight + 1 &&
      !element.isContentEditable &&
      !element.matches("textarea, input") &&
      !element.closest("nav")
    );
  }

  function conversationAncestor(element) {
    for (let node = element?.parentElement; node; node = node.parentElement) {
      if (isConversationScroller(node)) {
        return node;
      }
    }
    return isConversationScroller(document.scrollingElement) ? document.scrollingElement : null;
  }

  function isVerticalScroll(args) {
    const [first, second] = args;
    if (first !== null && typeof first === "object") {
      return first.top !== undefined;
    }
    return args.length >= 2 && second !== undefined;
  }

  function sidewaysOnly(args) {
    const [first] = args;
    if (first !== null && typeof first === "object") {
      return first.left === undefined ? null : { left: first.left, behavior: first.behavior };
    }
    return args.length >= 1 ? { left: first } : null;
  }

  function guardScrollMethod(owner, name, scroller) {
    const original = owner[name];
    if (typeof original !== "function") {
      return;
    }
    owner[name] = function (...args) {
      if (!scrollAllowed() && isVerticalScroll(args) && isConversationScroller(scroller(this))) {
        const sideways = sidewaysOnly(args);
        return sideways ? original.call(this, sideways) : undefined;
      }
      return original.apply(this, args);
    };
  }

  Object.defineProperty(Element.prototype, "scrollTop", {
    ...nativeScrollTop,
    set(value) {
      if (!scrollAllowed() && isConversationScroller(this)) {
        return;
      }
      nativeScrollTop.set.call(this, value);
    },
  });

  for (const name of ["scrollTo", "scroll", "scrollBy"]) {
    guardScrollMethod(Element.prototype, name, (element) => element);
    guardScrollMethod(window, name, () => document.scrollingElement);
  }

  for (const name of ["scrollIntoView", "scrollIntoViewIfNeeded"]) {
    const original = Element.prototype[name];
    if (typeof original !== "function") {
      continue;
    }
    Element.prototype[name] = function (...args) {
      if (!scrollAllowed() && conversationAncestor(this)) {
        return undefined;
      }
      return original.apply(this, args);
    };
  }

  const focus = HTMLElement.prototype.focus;
  HTMLElement.prototype.focus = function (options) {
    if (!scrollAllowed() && conversationAncestor(this)) {
      return focus.call(this, { ...options, preventScroll: true });
    }
    return focus.call(this, options);
  };

  document.addEventListener(
    "scroll",
    (event) => {
      const scroller = event.target === document ? document.scrollingElement : event.target;
      if (!isConversationScroller(scroller)) {
        return;
      }
      lastScroller = scroller;
      const top = nativeScrollTop.get.call(scroller);
      const saved = savedTop.get(scroller);
      if (scrollAllowed() || saved === undefined || Math.abs(top - saved) < MIN_REVERT_PX) {
        savedTop.set(scroller, top);
        return;
      }
      nativeScrollTop.set.call(scroller, saved);
    },
    { capture: true, passive: true },
  );

  function markUserScroll() {
    userUntil = performance.now() + USER_INPUT_MS;
  }
  const listen = (type, handler) => window.addEventListener(type, handler, { capture: true, passive: true });
  listen("wheel", markUserScroll);
  listen("touchstart", markUserScroll);
  listen("touchmove", markUserScroll);
  listen("keydown", (event) => {
    if (SCROLL_KEYS.has(event.key)) {
      markUserScroll();
    }
  });
  // Covers dragging the scrollbar.
  listen("pointerdown", () => {
    pointerHeld = true;
  });
  listen("pointerup", () => {
    pointerHeld = false;
    markUserScroll();
  });
  listen("pointercancel", () => {
    pointerHeld = false;
  });

  function findConversationScroller() {
    if (lastScroller?.isConnected && isConversationScroller(lastScroller)) {
      return lastScroller;
    }
    let best = null;
    for (const element of document.querySelectorAll("main, main *")) {
      if (isConversationScroller(element) && (!best || element.clientHeight > best.clientHeight)) {
        const { overflowY } = getComputedStyle(element);
        if (overflowY === "auto" || overflowY === "scroll") {
          best = element;
        }
      }
    }
    return best ?? document.scrollingElement;
  }

  window.addEventListener(JUMP_EVENT, () => {
    const scroller = findConversationScroller();
    allowFor(300);
    nativeScrollTop.set.call(scroller, scroller.scrollHeight);
  });

  const pushState = history.pushState;
  history.pushState = function (...args) {
    allowFor(NAVIGATION_GRACE_MS);
    return pushState.apply(this, args);
  };
  window.addEventListener("popstate", () => allowFor(NAVIGATION_GRACE_MS));
  window.addEventListener("load", () => allowFor(NAVIGATION_GRACE_MS));
  allowFor(NAVIGATION_GRACE_MS);

  window.addEventListener(CHANGE_EVENT, (event) => setLocked(event.detail === true));
  window.addEventListener("storage", (event) => {
    if (event.key === STORAGE_KEY) {
      setLocked(event.newValue === "on");
    }
  });
  setLocked(locked);
  // React may reset attributes on the root element; put the lock marker back.
  new MutationObserver(() => {
    if (document.documentElement.hasAttribute(LOCK_ATTRIBUTE) !== locked) {
      setLocked(locked);
    }
  }).observe(document.documentElement, { attributes: true, attributeFilter: [LOCK_ATTRIBUTE] });
})();
