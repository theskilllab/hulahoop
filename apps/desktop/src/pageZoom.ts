import { isMobileShell } from "./shell";

// A trackpad pinch reaches the webview as a ctrl-wheel (Chromium, WebKitGTK) or as
// Safari's gesture events (WKWebView). Left alone, either zooms the whole window.
// On an iPhone or iPad a pinch is how a person zooms back out, so it is let through.
const GESTURES = ["gesturestart", "gesturechange", "gestureend"] as const;
const ACTIVE = { passive: false } as const;

function stopPinch(event: WheelEvent) {
  if (event.ctrlKey) event.preventDefault();
}

function stopGesture(event: Event) {
  if (!isMobileShell()) event.preventDefault();
}

/** Stops a trackpad pinch from zooming the whole app. Returns the function that removes the guard. */
export function installPageZoomGuard(): () => void {
  document.addEventListener("wheel", stopPinch, ACTIVE);
  for (const type of GESTURES) document.addEventListener(type, stopGesture, ACTIVE);
  return () => {
    document.removeEventListener("wheel", stopPinch);
    for (const type of GESTURES) document.removeEventListener(type, stopGesture);
  };
}
