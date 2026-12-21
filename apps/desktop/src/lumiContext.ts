import { useState } from "react";

/**
 * What Lumi is told the person is looking at. On a tablet Lumi is a screen of
 * its own, and "Lumi" is not what the person asks about: while it is on
 * screen, the last screen before it is kept.
 */
export function useLookedAt(context: string, onLumi: boolean): string {
  const [last, setLast] = useState(context);
  // Adjusting state while rendering, as React documents, so Lumi never sees "lumi" for a render.
  if (!onLumi && context !== last) setLast(context);
  return onLumi ? last : context;
}
