import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { anchoredScroll, clampZoom, stepZoom, wheelZoom, zoomKey, ZOOM_MAX, ZOOM_MIN } from "../diagramZoom";
import Icon from "../Icon";
import "./DiagramPane.css";

type Size = { width: number; height: number };
type Point = { x: number; y: number };

/** Safari's pinch event, which TypeScript's DOM types do not have. */
interface GestureEvent extends Event {
  scale: number;
  clientX: number;
  clientY: number;
}

/** Where the frame was scrolled, and the point to hold still, before a zoom. */
type Anchor = { from: number; left: number; top: number; x: number; y: number };

const ACTIVE = { passive: false } as const;

/**
 * Holds the zoom and changes it so that the point `at` (or the frame's centre)
 * stays where it is on screen.
 */
function useAnchoredZoom(frame: HTMLDivElement | null) {
  const [zoom, setZoom] = useState(1);
  const current = useRef(1);
  const anchor = useRef<Anchor | null>(null);

  const zoomTo = useCallback(
    (wanted: number, at?: Point) => {
      const next = clampZoom(wanted);
      if (next === current.current) return;
      if (frame) {
        const box = frame.getBoundingClientRect();
        anchor.current = {
          from: current.current,
          left: frame.scrollLeft,
          top: frame.scrollTop,
          x: at ? at.x - box.left : frame.clientWidth / 2,
          y: at ? at.y - box.top : frame.clientHeight / 2,
        };
      }
      current.current = next;
      setZoom(next);
    },
    [frame],
  );

  useLayoutEffect(() => {
    const held = anchor.current;
    if (!frame || !held) return;
    anchor.current = null;
    frame.scrollLeft = anchoredScroll(held.left, held.x, held.from, zoom);
    frame.scrollTop = anchoredScroll(held.top, held.y, held.from, zoom);
  }, [frame, zoom]);

  return { zoom, current, zoomTo };
}

/**
 * Cmd/Ctrl −, = and 0 zoom the diagram, also while the editor has the focus, and
 * are always swallowed so they never zoom the whole app on this screen.
 */
function useZoomShortcuts(current: { current: number }, zoomTo: (zoom: number) => void) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const action = zoomKey(event);
      if (!action) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (action === "reset") zoomTo(1);
      else zoomTo(stepZoom(current.current, action === "in" ? 1 : -1));
    };
    // Capture, so the editors see nothing of it.
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [current, zoomTo]);
}

/** A trackpad pinch over the frame zooms the diagram about the cursor. */
function usePinch(frame: HTMLDivElement | null, current: { current: number }, zoomTo: (zoom: number, at: Point) => void) {
  useEffect(() => {
    if (!frame) return;
    let start = 1;
    // React's onWheel is passive and could not stop the page from zooming.
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey) return;
      event.preventDefault();
      zoomTo(wheelZoom(current.current, event.deltaY), { x: event.clientX, y: event.clientY });
    };
    const onStart = (event: Event) => {
      event.preventDefault();
      start = current.current;
    };
    const onChange = (event: Event) => {
      event.preventDefault();
      const gesture = event as GestureEvent;
      zoomTo(start * gesture.scale, { x: gesture.clientX, y: gesture.clientY });
    };
    frame.addEventListener("wheel", onWheel, ACTIVE);
    frame.addEventListener("gesturestart", onStart, ACTIVE);
    frame.addEventListener("gesturechange", onChange, ACTIVE);
    return () => {
      frame.removeEventListener("wheel", onWheel);
      frame.removeEventListener("gesturestart", onStart);
      frame.removeEventListener("gesturechange", onChange);
    };
  }, [frame, current, zoomTo]);
}

/** The out / percentage / in buttons; the percentage resets to 100%. */
function ZoomControl({ zoom, zoomTo }: { zoom: number; zoomTo: (zoom: number) => void }) {
  const mod = document.documentElement.dataset.os === "mac" ? "⌘" : "Ctrl+";
  const percent = `${Math.round(zoom * 100)}%`;
  return (
    <div className="wf-zoom" role="group" aria-label="Diagram zoom">
      <button
        type="button"
        className="icon-btn"
        aria-label="Zoom out"
        title={`Zoom out (${mod}−)`}
        disabled={zoom <= ZOOM_MIN}
        onClick={() => zoomTo(stepZoom(zoom, -1))}
      >
        <Icon name="zout" size={14} />
      </button>
      <button
        type="button"
        className="wf-zpct"
        aria-label={`Reset zoom to 100%, now ${percent}`}
        title={`Reset to 100% (${mod}0)`}
        onClick={() => zoomTo(1)}
      >
        {percent}
      </button>
      <button
        type="button"
        className="icon-btn"
        aria-label="Zoom in"
        title={`Zoom in (${mod}+)`}
        disabled={zoom >= ZOOM_MAX}
        onClick={() => zoomTo(stepZoom(zoom, 1))}
      >
        <Icon name="zin" size={14} />
      </button>
    </div>
  );
}

/**
 * The workflow diagram's header and its frame. The zoom lives here, so a step
 * resizes the frame's content and draws neither the screen nor the diagram again.
 */
export default function DiagramPane(props: {
  /** The header's label, e.g. "State diagram". */
  label: string;
  /** Muted text right of the label, e.g. "5 statuses · 7 transitions". */
  meta: ReactNode;
  /** The diagram's size at 100%, or null when there is nothing to draw. */
  size: Size | null;
  /** The <svg> when size is set; otherwise what to show instead. */
  children: ReactNode;
}) {
  const { label, meta, size, children } = props;
  const [frame, setFrame] = useState<HTMLDivElement | null>(null);
  const { zoom, current, zoomTo } = useAnchoredZoom(frame);
  useZoomShortcuts(current, zoomTo);
  usePinch(frame, current, zoomTo);

  return (
    <>
      <div className="od-row">
        <span className="field-label od-fill">{label}</span>
        <span className="dim small">{meta}</span>
        {size ? <ZoomControl zoom={zoom} zoomTo={zoomTo} /> : null}
      </div>
      {size ? (
        <div className="wf-svgwrap" ref={setFrame} style={{ "--wf-base-h": `${size.height}px` } as CSSProperties}>
          <div
            className="wf-sizer"
            style={{ width: Math.round(size.width * zoom), height: Math.round(size.height * zoom) }}
          >
            {children}
          </div>
        </div>
      ) : (
        children
      )}
    </>
  );
}
