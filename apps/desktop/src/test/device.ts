/**
 * Puts the jsdom window at a width, as a person resizing the window would, so
 * a test can render the phone layout (`useDevice` reads `window.innerWidth` and
 * listens for `resize`). jsdom starts at 1024, the Mac layout.
 */
export function atWidth(width: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  window.dispatchEvent(new Event("resize"));
}

/** The width of an iPhone in the prototype. */
export const PHONE_WIDTH = 390;
/** jsdom's own width, which every existing test renders at. */
export const MAC_WIDTH = 1024;

/** A phone-wide window. */
export const atPhoneWidth = () => atWidth(PHONE_WIDTH);

/** Back to jsdom's width, and no device left on `<html>` for the next test. */
export function resetWidth() {
  atWidth(MAC_WIDTH);
  delete document.documentElement.dataset.device;
}

/** An iPad in portrait, under the fold-open width: the sidebar starts folded. */
export const TABLET_WIDTH = 820;
/** An iPad in landscape, over the fold-open width: the sidebar starts open. */
export const TABLET_WIDE = 1180;

/** A tablet-wide window (the mobile shell must be installed for the page to be a tablet). */
export const atTabletWidth = () => atWidth(TABLET_WIDTH);
