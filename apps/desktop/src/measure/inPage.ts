/**
 * What the measuring check reads inside the page, installed as
 * `window.__measure.read` by boot.ts. Every answer is plain data, so it crosses
 * WebDriver unchanged.
 */

/** A box in CSS pixels from the frame's top left, rounded to a tenth. */
export interface Box {
  top: number;
  left: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

/** Rows the plan names as scrolling sideways on purpose; any other element that scrolls sideways counts too. */
const SIDEWAYS = ".fpill-row, .task-board, .cost-scroll, .page-tools";

const round = (value: number) => Math.round(value * 10) / 10;

function boxOf(element: Element): Box {
  const rect = element.getBoundingClientRect();
  return {
    top: round(rect.top),
    left: round(rect.left),
    right: round(rect.right),
    bottom: round(rect.bottom),
    width: round(rect.width),
    height: round(rect.height),
  };
}

function visible(element: Element): boolean {
  if (element.getClientRects().length === 0) return false;
  const style = getComputedStyle(element);
  return style.visibility !== "hidden" && style.display !== "none";
}

/** `tag.class "text"`, enough to find an element in a failure message. */
function named(element: Element): string {
  const classes = typeof element.className === "string" && element.className ? `.${element.className.trim().split(/\s+/).join(".")}` : "";
  const text = (element.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 40);
  return `${element.tagName.toLowerCase()}${classes}${text ? ` "${text}"` : ""}`;
}

/** True inside an element that scrolls sideways: what is past the edge there is reached by scrolling. */
function insideSidewaysScroller(element: Element): boolean {
  for (let parent = element.parentElement; parent; parent = parent.parentElement) {
    if (parent === document.body) return false;
    const overflow = getComputedStyle(parent).overflowX;
    if (overflow === "auto" || overflow === "scroll") return true;
  }
  return false;
}

function ownText(element: Element): boolean {
  return [...element.childNodes].some((node) => node.nodeType === Node.TEXT_NODE && (node.textContent ?? "").trim() !== "");
}

function all(selector: string): Element[] {
  return [...document.querySelectorAll(selector)].filter(visible);
}

/** What a person would call the element: its label, or its text. */
function nameOf(element: Element): string {
  return element.getAttribute("aria-label") ?? (element.textContent ?? "").trim();
}

/** The first visible match of `selector` whose name starts with `text`. */
function first(selector: string, text = ""): Element | undefined {
  return all(selector).find((element) => nameOf(element).startsWith(text));
}

function scrollsVertically(element: Element): boolean {
  const overflow = getComputedStyle(element).overflowY;
  return (overflow === "auto" || overflow === "scroll") && element.scrollHeight > element.clientHeight + 1;
}

/** The readings the check's tests ask for. */
export const read = {
  /** The box of the first visible match whose name starts with `text`, or null. */
  box(selector: string, text = ""): Box | null {
    const found = first(selector, text);
    return found ? boxOf(found) : null;
  },
  /** Every visible match's box. */
  boxes(selector: string): Box[] {
    return all(selector).map(boxOf);
  },
  /** How large the document is, and where it is after being asked to scroll. */
  page(): { scrollWidth: number; scrollHeight: number; scrollX: number; scrollY: number } {
    window.scrollTo(50, 50);
    const reading = {
      scrollWidth: document.documentElement.scrollWidth,
      scrollHeight: document.documentElement.scrollHeight,
      scrollX: window.scrollX,
      scrollY: window.scrollY,
    };
    window.scrollTo(0, 0);
    return reading;
  },
  /** Elements whose box is past the left or right edge, outside the sideways rows. */
  outside(width: number): string[] {
    return all("body *")
      .filter((element) => !element.matches(`${SIDEWAYS} *`) && !insideSidewaysScroller(element))
      .filter((element) => {
        const rect = element.getBoundingClientRect();
        return rect.width > 0 && (rect.right > width + 0.5 || rect.left < -0.5);
      })
      .map((element) => `${named(element)} ${JSON.stringify(boxOf(element))}`);
  },
  /** Elements with text of their own under the point. */
  textAt(x: number, y: number): string[] {
    return document.elementsFromPoint(x, y).filter(ownText).map(named);
  },
  /** Elements that scroll vertically now; `inside` says whether each is within `scope`. */
  scrollers(scope = ""): { name: string; inside: boolean }[] {
    return all("body *")
      .filter(scrollsVertically)
      .map((element) => ({ name: named(element), inside: scope !== "" && !!element.closest(scope) }));
  },
  /** For each vertical scroller, the bottom of the lowest thing in it. */
  contentEnds(): { name: string; bottom: number }[] {
    return all("body *")
      .filter(scrollsVertically)
      .map((element) => ({
        name: named(element),
        bottom: round(Math.max(...[...element.querySelectorAll("*")].filter(visible).map((child) => child.getBoundingClientRect().bottom))),
      }));
  },
  /** Each element that scrolls vertically now, and its box. */
  scrollerBoxes(): { name: string; box: Box }[] {
    return all("body *")
      .filter(scrollsVertically)
      .map((element) => ({ name: named(element), box: boxOf(element) }));
  },
  /** True once a screen's title or Settings' title starts with `prefix`. */
  titled(prefix: string): boolean {
    return [...document.querySelectorAll(".page-head h1, #settings-title")].some((heading) => (heading.textContent ?? "").startsWith(prefix));
  },
  /** Scrolls every vertical scroller to its end. */
  scrollToEnd(): void {
    for (const element of all("body *").filter(scrollsVertically)) element.scrollTop = element.scrollHeight;
  },
  /** One computed style property of the first visible match. */
  style(selector: string, property: string, text = ""): string | null {
    const found = first(selector, text);
    return found ? getComputedStyle(found).getPropertyValue(property) : null;
  },
  /** True when the element under (x, y) is the first visible match of `selector` (named `text`) or inside it. */
  hits(selector: string, x: number, y: number, text = ""): boolean {
    const target = first(selector, text);
    const hit = document.elementFromPoint(x, y);
    return !!target && !!hit && target.contains(hit);
  },
  /** Every visible text field and its computed font size in px. */
  fieldSizes(): { field: string; size: number }[] {
    const fields = all('input:not([type="checkbox"]):not([type="radio"]):not([type="hidden"]), textarea, select, [contenteditable="true"]');
    return fields.map((field) => ({ field: named(field), size: parseFloat(getComputedStyle(field).fontSize) }));
  },
  /** How the first visible match scrolls sideways. */
  sideways(selector: string): { overflowX: string; scrollWidth: number; clientWidth: number } | null {
    const found = first(selector);
    if (!found) return null;
    return { overflowX: getComputedStyle(found).overflowX, scrollWidth: found.scrollWidth, clientWidth: found.clientWidth };
  },
  /** For every visible match, the widest of its four computed borders in px. */
  borderWidths(selector: string): number[] {
    return all(selector).map((element) => {
      const style = getComputedStyle(element);
      return Math.max(...["top", "right", "bottom", "left"].map((side) => parseFloat(style.getPropertyValue(`border-${side}-width`)) || 0));
    });
  },
  /** The names of every visible match. */
  names(selector: string): string[] {
    return all(selector).map(nameOf);
  },
  /** Scrolls the first visible match sideways to `left` and answers where it ended up, or null. */
  scrollSideways(selector: string, left: number): number | null {
    const found = first(selector);
    if (!found) return null;
    found.scrollLeft = left;
    return found.scrollLeft;
  },
  /** How far the first visible match is scrolled sideways, or null. */
  scrollLeft(selector: string): number | null {
    const found = first(selector);
    return found ? found.scrollLeft : null;
  },
  /** The computed colour a background of `var(token)` paints, read from a probe in the body. */
  tokenColour(token: string): string {
    const probe = document.createElement("div");
    probe.style.background = `var(${token})`;
    document.body.append(probe);
    const colour = getComputedStyle(probe).backgroundColor;
    probe.remove();
    return colour;
  },
  /** Clicks the first visible element matching `selector` whose text or label starts with `text`. */
  click(selector: string, text = ""): boolean {
    const target = first(selector, text);
    if (!(target instanceof HTMLElement)) return false;
    target.click();
    return true;
  },
};
