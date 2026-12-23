# ChatGPT Scroll Lock

Stops ChatGPT from scrolling the conversation by itself, for example to your live transcript while you talk in voice mode. You stay on whatever you are reading, such as a visualization, and scroll yourself.

## Use

Two round buttons sit in the bottom-right corner, above Better Copy:

- **Lock:** toggles the scroll lock. When it is highlighted, ChatGPT can no longer scroll the conversation. Your own wheel, keyboard, scrollbar and touch scrolling still work.
- **Arrow:** visible while the lock is on. Jumps to the bottom of the conversation.

The setting persists across reloads and applies to every ChatGPT tab. Opening another conversation still scrolls it to the bottom once.

## How it works

`page.js` runs in the page's JavaScript world and intercepts the scroll calls ChatGPT makes on the conversation (`scrollTop`, `scrollTo`, `scrollBy`, `scrollIntoView`, and scrolling caused by `focus`). `controls.js` runs in the extension's isolated world, where those methods are untouched, so its jump button still scrolls.

## Install

On NixOS, Home Manager loads this directory through Chromium's `--load-extension` flag. Restart the background browser after a rebuild to pick up changes.

Elsewhere, open `chrome://extensions`, enable Developer mode, choose **Load unpacked**, and select this directory.
