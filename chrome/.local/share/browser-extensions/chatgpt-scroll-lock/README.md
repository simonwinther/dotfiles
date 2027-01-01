# ChatGPT Scroll Lock

Stops ChatGPT from scrolling the conversation by itself, for example to your live transcript while you talk in voice mode. You stay on whatever you are reading, such as a visualization, and scroll yourself.

## Use

Two round buttons sit in the bottom-right corner, above Better Copy:

- **Lock:** toggles the scroll lock. When it is highlighted, ChatGPT can no longer scroll the conversation. Your own wheel, keyboard, scrollbar and touch scrolling still work.
- **Arrow:** visible while the lock is on. Jumps to the bottom of the conversation.

The setting persists across reloads and applies to every ChatGPT tab. Opening another conversation still scrolls it to the bottom once.

## How it works

`page.js` runs in the page's JavaScript world. While the lock is on:

1. It ignores ChatGPT's scroll calls on the conversation (`scrollTop`, `scrollTo`, `scrollBy`, `scrollIntoView`, and scrolling caused by `focus`).
2. It puts back any other conversation scroll you did not cause with the wheel, touch, scroll keys or scrollbar. This covers scrolling that never goes through those calls, such as browser scroll anchoring and caret or focus scrolling.
3. `lock.css` turns off scroll anchoring, which can pin the view to new content at the bottom.

The conversation is recognized as the tall scroll area on the page, not by ChatGPT's markup. `controls.js` draws the buttons in the extension's isolated world and asks `page.js` to jump to the bottom.

## Install

On NixOS, Home Manager loads this directory through Chromium's `--load-extension` flag. Restart the background browser after a rebuild to pick up changes.

Elsewhere, open `chrome://extensions`, enable Developer mode, choose **Load unpacked**, and select this directory.
