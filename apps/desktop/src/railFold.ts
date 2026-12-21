import { useEffect, useState } from "react";
import { RAIL_OPEN_FROM } from "./devices";

const wideEnough = () => window.innerWidth >= RAIL_OPEN_FROM;

/**
 * Whether the tablet's sidebar is open. It follows the window's width until
 * the person presses the fold button; from then on their choice holds until
 * the app restarts. Nothing is stored, so the next start follows the width.
 */
export function useRailFold(): { open: boolean; toggle: () => void } {
  const [wide, setWide] = useState(wideEnough);
  const [chosen, setChosen] = useState<boolean | null>(null);

  useEffect(() => {
    const onResize = () => setWide(wideEnough());
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const open = chosen ?? wide;
  return { open, toggle: () => setChosen(!open) };
}
