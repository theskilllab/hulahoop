import { useSyncExternalStore } from "react";
import { deviceFor, type Device } from "./devices";
import { isMobileShell } from "./shell";

function subscribe(onChange: () => void) {
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

const snapshot = (): Device => deviceFor(window.innerWidth, isMobileShell());

/** The device the window is laid out for now; changes as the window is resized. */
export function useDevice(): Device {
  return useSyncExternalStore(subscribe, snapshot);
}
