import { useEffect, useRef } from "react";

interface Entry {
  press: () => void;
}

// Newest last: the control drawn most recently is the one on top.
const shownControls: Entry[] = [];

/**
 * Registers `onBack` as a back control on screen while `shown`. The newest
 * registered is the one a swipe presses. A new `onBack` each render keeps the
 * control's place: only `shown` turning on moves it to the top.
 */
export function useBackControl(onBack: () => void, shown = true): void {
  const latest = useRef(onBack);
  useEffect(() => {
    latest.current = onBack;
  });
  useEffect(() => {
    if (!shown) return undefined;
    const entry: Entry = { press: () => latest.current() };
    shownControls.push(entry);
    return () => {
      const at = shownControls.indexOf(entry);
      if (at >= 0) shownControls.splice(at, 1);
    };
  }, [shown]);
}

/** Presses the newest back control on screen. False when none shows. */
export function pressBack(): boolean {
  const top = shownControls.at(-1);
  top?.press();
  return Boolean(top);
}
