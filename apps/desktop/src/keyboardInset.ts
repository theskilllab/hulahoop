// iOS does not shrink the layout viewport for the keyboard; it scrolls the page
// to the focused field instead, which slides the page under the status bar. The
// page stays put and everything fixed to the bottom ends at `--keyboard-h`.

/** Taller than this, the difference is the keyboard and not a toolbar. */
const KEYBOARD_OVER = 120;
const EVENTS = ["resize", "scroll"] as const;

function follow() {
  const viewport = window.visualViewport;
  if (!viewport) return;
  const root = document.documentElement;
  const covered = Math.max(0, Math.round(window.innerHeight - viewport.height));
  root.style.setProperty("--keyboard-h", `${covered}px`);
  if (covered > KEYBOARD_OVER) root.dataset.keyboard = "";
  else delete root.dataset.keyboard;
  window.scrollTo(0, 0);
}

/** Keeps `--keyboard-h` and `data-keyboard` on `<html>` in step with the keyboard. Returns the function that stops it. */
export function installKeyboardInset(): () => void {
  const viewport = window.visualViewport;
  if (!viewport) return () => {};
  for (const type of EVENTS) viewport.addEventListener(type, follow);
  return () => {
    for (const type of EVENTS) viewport.removeEventListener(type, follow);
  };
}
