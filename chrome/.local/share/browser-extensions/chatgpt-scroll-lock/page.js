// Runs in the page's own JavaScript world so it can intercept ChatGPT's scroll calls.
// User scrolling (wheel, keyboard, scrollbar, touch) is native and never passes through
// these methods, so it keeps working while the lock is on.
(() => {
  const STORAGE_KEY = "chatgpt-scroll-lock";
  const CHANGE_EVENT = "chatgpt-scroll-lock-change";
  const MESSAGE_SELECTOR =
    "[data-message-author-role], [data-message-id], [data-turn-id], [data-testid^='conversation-turn']";
  // ChatGPT scrolls to the bottom when a conversation opens; let that through.
  const NAVIGATION_GRACE_MS = 2000;

  let locked = readLocked();
  let allowUntil = 0;

  function readLocked() {
    try {
      return localStorage.getItem(STORAGE_KEY) === "on";
    } catch {
      return false;
    }
  }

  function allowBriefly() {
    allowUntil = performance.now() + NAVIGATION_GRACE_MS;
  }

  function containsConversation(element) {
    return element instanceof Element && element.querySelector(MESSAGE_SELECTOR) !== null;
  }

  function isInsideConversation(element) {
    return element instanceof Element && element.closest("main") !== null && document.querySelector(MESSAGE_SELECTOR) !== null;
  }

  function blocking() {
    return locked && performance.now() > allowUntil;
  }

  function verticalTarget(args) {
    const [first, second] = args;
    if (first !== null && typeof first === "object") {
      return first.top;
    }
    return args.length >= 2 ? second : undefined;
  }

  function horizontalOnly(args) {
    const [first] = args;
    if (first !== null && typeof first === "object") {
      return { left: first.left, behavior: first.behavior };
    }
    return args.length >= 1 ? { left: first } : null;
  }

  function guardScrollMethod(owner, name, isConversation) {
    const original = owner[name];
    if (typeof original !== "function") {
      return;
    }
    owner[name] = function (...args) {
      if (blocking() && verticalTarget(args) !== undefined && isConversation(this)) {
        const sideways = horizontalOnly(args);
        if (sideways?.left !== undefined) {
          return original.call(this, sideways);
        }
        return undefined;
      }
      return original.apply(this, args);
    };
  }

  const scrollTop = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTop");
  Object.defineProperty(Element.prototype, "scrollTop", {
    ...scrollTop,
    set(value) {
      if (blocking() && containsConversation(this)) {
        return;
      }
      scrollTop.set.call(this, value);
    },
  });

  for (const name of ["scrollTo", "scroll", "scrollBy"]) {
    guardScrollMethod(Element.prototype, name, containsConversation);
    guardScrollMethod(window, name, () => containsConversation(document.scrollingElement));
  }

  for (const name of ["scrollIntoView", "scrollIntoViewIfNeeded"]) {
    const original = Element.prototype[name];
    if (typeof original !== "function") {
      continue;
    }
    Element.prototype[name] = function (...args) {
      if (blocking() && isInsideConversation(this)) {
        return undefined;
      }
      return original.apply(this, args);
    };
  }

  // Focusing an element scrolls it into view unless told otherwise.
  const focus = HTMLElement.prototype.focus;
  HTMLElement.prototype.focus = function (options) {
    if (blocking() && isInsideConversation(this)) {
      return focus.call(this, { ...options, preventScroll: true });
    }
    return focus.call(this, options);
  };

  const pushState = history.pushState;
  history.pushState = function (...args) {
    allowBriefly();
    return pushState.apply(this, args);
  };
  window.addEventListener("popstate", allowBriefly);
  window.addEventListener("load", allowBriefly);
  allowBriefly();

  window.addEventListener(CHANGE_EVENT, (event) => {
    locked = event.detail === true;
  });
  window.addEventListener("storage", (event) => {
    if (event.key === STORAGE_KEY) {
      locked = event.newValue === "on";
    }
  });
})();
