import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import Icon from "../Icon";
import { useDevice } from "../useDevice";

export interface SelectOption {
  value: string;
  label: string;
  /** Options with the same group sit under one small heading. */
  group?: string;
  disabled?: boolean;
  /** Muted text on the right of the row: a price, or why the option is disabled. */
  detail?: string;
}

const MIN_WIDTH = 200;
const GAP = 4;

/**
 * The shared dropdown: a rounded field that opens a `.sel-pop` listbox under it. It
 * has a search row only when `searchable` is set; without one, typing a letter jumps
 * to the next option starting with it. Inside a `<dialog>` the list renders inside
 * that dialog, so it stays above the modal backdrop.
 */
export default function Select({
  label,
  value,
  options,
  onChange,
  prefix,
  id,
  disabled,
  title,
  searchable,
}: {
  label: string;
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  /** Shown before the current choice on the trigger, e.g. a colour dot. */
  prefix?: ReactNode;
  id?: string;
  /** A disabled dropdown cannot open; `title` says why. */
  disabled?: boolean;
  title?: string;
  /** Show a search row; off by default, for long lists a screen opts in. */
  searchable?: boolean;
}) {
  const current = options.find((option) => option.value === value);
  return (
    <Dropdown label={label} id={id} disabled={disabled} title={title} prefix={prefix} text={current?.label ?? ""}>
      {(trigger, close) => (
        <Popover
          trigger={trigger}
          label={label}
          selected={[value]}
          options={options}
          searchable={searchable ?? false}
          multi={false}
          onChoose={(next) => {
            if (next !== value) onChange(next);
            close(true);
          }}
          onClose={close}
        />
      )}
    </Dropdown>
  );
}

/**
 * The multi-choice form of the dropdown: same trigger, a listbox that always has a
 * search row, an `allLabel` row that clears the choice, and rows that toggle while
 * the list stays open. An empty `values` means everything.
 */
export function MultiSelect({
  label,
  values,
  options,
  onChange,
  allLabel,
  noun,
  id,
  pill,
}: {
  label: string;
  values: string[];
  options: SelectOption[];
  onChange: (values: string[]) => void;
  /** Trigger text when nothing is chosen, and the first row of the list. */
  allLabel: string;
  /** Plural shown with the count when several are chosen, e.g. "projects". */
  noun: string;
  id?: string;
  /** Draws the trigger as the phone's filter pill, pressed while something is chosen. */
  pill?: boolean;
}) {
  const text =
    values.length === 0
      ? allLabel
      : values.length === 1
        ? (options.find((option) => option.value === values[0])?.label ?? "")
        : `${values.length} ${noun}`;

  const toggle = (value: string) => {
    if (value === ALL) return onChange([]);
    const next = values.includes(value) ? values.filter((entry) => entry !== value) : [...values, value];
    onChange(options.map((option) => option.value).filter((entry) => next.includes(entry)));
  };

  return (
    <Dropdown label={label} id={id} text={text} pressed={pill ? values.length > 0 : undefined}>
      {(trigger, close) => (
        <Popover
          trigger={trigger}
          label={label}
          selected={values}
          options={options}
          searchable
          multi
          allLabel={allLabel}
          onChoose={toggle}
          onClose={close}
        />
      )}
    </Dropdown>
  );
}

/** The value of the synthetic "All" row a multi-select list starts with. */
const ALL = "";

/** The trigger button shared by both forms; `children` renders the open popover. */
function Dropdown({
  label,
  id,
  disabled,
  title,
  prefix,
  text,
  pressed,
  children,
}: {
  label: string;
  id?: string;
  disabled?: boolean;
  title?: string;
  prefix?: ReactNode;
  text: string;
  /** Set for a filter pill trigger: whether its filter is on. */
  pressed?: boolean;
  children: (trigger: HTMLButtonElement, close: (refocus: boolean) => void) => ReactNode;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) trigger.current?.focus();
  };

  return (
    <span className="sel" onKeyDown={(event) => !open && openOnArrow(event, () => setOpen(true))}>
      <button
        ref={trigger}
        id={id}
        type="button"
        disabled={disabled}
        className={pressed === undefined ? "pill sel-btn" : "fpill sel-pill"}
        aria-label={label}
        aria-pressed={pressed}
        aria-haspopup="listbox"
        aria-expanded={open}
        title={title}
        onClick={() => setOpen((was) => !was)}
      >
        {pressed === undefined ? prefix : <Icon name="folder" size={14} />}
        <span className="sel-value">{text}</span>
        <Icon name="chevdown" size={12} />
      </button>
      {open ? children(trigger.current as HTMLButtonElement, close) : null}
    </span>
  );
}

function openOnArrow(event: KeyboardEvent, open: () => void) {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  event.preventDefault();
  open();
}

function Popover({
  trigger,
  label,
  selected,
  options,
  searchable,
  multi,
  allLabel,
  onChoose,
  onClose,
}: {
  trigger: HTMLButtonElement;
  label: string;
  selected: string[];
  options: SelectOption[];
  searchable: boolean;
  /** Rows toggle and the list stays open; an `allLabel` row comes first. */
  multi: boolean;
  allLabel?: string;
  onChoose: (value: string) => void;
  onClose: (refocus: boolean) => void;
}) {
  const pop = useRef<HTMLDivElement>(null);
  const searchBox = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (needle) return options.filter((option) => `${option.label} ${option.group ?? ""}`.toLowerCase().includes(needle));
    return multi && allLabel !== undefined ? [{ value: ALL, label: allLabel }, ...options] : options;
  }, [options, query, multi, allLabel]);
  const isSelected = (value: string) => (multi && value === ALL ? selected.length === 0 : selected.includes(value));
  const [active, setActive] = useState(() => (multi ? 0 : Math.max(0, options.findIndex((option) => isSelected(option.value) && !option.disabled))));
  const [place, setPlace] = useState<{ left: number; top: number; minWidth: number }>(() => anchor(trigger));
  const host = trigger.closest("dialog") ?? document.body;
  // On a phone the list is a sheet from the bottom; an inline position would beat the sheet's.
  const sheet = useDevice() === "phone";

  useLayoutEffect(() => {
    setPlace(fit(trigger, pop.current));
  }, [trigger, shown.length]);

  useEffect(() => {
    (searchBox.current ?? pop.current)?.focus();
    const outside = (event: MouseEvent) => {
      const target = event.target as Node;
      if (!pop.current?.contains(target) && !trigger.contains(target)) onClose(false);
    };
    document.addEventListener("mousedown", outside);
    return () => document.removeEventListener("mousedown", outside);
  }, [trigger, onClose]);

  useEffect(() => {
    pop.current?.querySelector(".active")?.scrollIntoView?.({ block: "nearest" });
  }, [active, shown]);

  const step = (delta: number) => {
    const enabled = shown.map((option, index) => (option.disabled ? -1 : index)).filter((index) => index >= 0);
    if (!enabled.length) return;
    const at = enabled.indexOf(active);
    setActive(enabled[Math.min(Math.max(at + delta, 0), enabled.length - 1)]);
  };

  const jumpTo = (letter: string) => {
    const lower = letter.toLowerCase();
    for (let offset = 1; offset <= shown.length; offset += 1) {
      const index = (active + offset) % shown.length;
      if (!shown[index].disabled && shown[index].label.toLowerCase().startsWith(lower)) return setActive(index);
    }
  };

  function onKeyDown(event: KeyboardEvent) {
    const handled = ["ArrowDown", "ArrowUp", "Enter", "Escape"].includes(event.key);
    const spaceToggles = multi && event.key === " " && event.target !== searchBox.current;
    const typeAhead = !searchable && event.key.length === 1 && event.key !== " " && !event.metaKey && !event.ctrlKey;
    if (event.key === "Tab") return onClose(false);
    if (event.key === "ArrowDown") step(1);
    else if (event.key === "ArrowUp") step(-1);
    else if (event.key === "Escape") {
      event.stopPropagation();
      onClose(true);
    } else if (event.key === "Enter" || spaceToggles) {
      const option = shown[active];
      if (option && !option.disabled) onChoose(option.value);
    } else if (typeAhead) jumpTo(event.key);
    if (handled || typeAhead || spaceToggles || (event.key === " " && !searchable)) event.preventDefault();
  }

  let lastGroup: string | undefined;
  const rows = shown.map((option, index) => {
    const chosen = isSelected(option.value);
    const heading = option.group && option.group !== lastGroup ? <div className="sp-group" key={`g-${option.group}`}>{option.group}</div> : null;
    lastGroup = option.group;
    return [
      heading,
      <div
        key={option.value}
        role="option"
        aria-selected={chosen}
        aria-disabled={option.disabled || undefined}
        className={`sp-opt${index === active ? " active" : ""}${chosen ? " cur" : ""}${option.disabled ? " dis" : ""}`}
        onMouseMove={() => !option.disabled && setActive(index)}
        onClick={() => !option.disabled && onChoose(option.value)}
      >
        <span className="sp-label">{option.label}</span>
        {option.detail ? <span className="sp-detail">{option.detail}</span> : null}
        {chosen ? <Icon name="check" size={14} /> : null}
      </div>,
    ];
  });

  return createPortal(
    <>
      {sheet ? <div className="sel-scrim" /> : null}
      <div ref={pop} className={sheet ? "sel-pop sheet" : "sel-pop"} style={sheet ? undefined : place} tabIndex={-1} onKeyDown={onKeyDown}>
        {searchable ? (
          <div className="sp-search">
            <input
              ref={searchBox}
              type="text"
              placeholder="Search…"
              aria-label={`Search ${label}`}
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setActive(0);
              }}
            />
          </div>
        ) : null}
        <div role="listbox" aria-label={label} aria-multiselectable={multi || undefined} className="sp-list">
          {rows}
          {shown.length === 0 ? <div className="sp-empty">No matches</div> : null}
        </div>
      </div>
    </>,
    host,
  );
}

function anchor(trigger: HTMLElement) {
  const box = trigger.getBoundingClientRect();
  return { left: box.left, top: box.bottom + GAP, minWidth: Math.max(MIN_WIDTH, box.width) };
}

/** Below the control; above it when the window ends first; shifted left when it would overflow. */
function fit(trigger: HTMLElement, pop: HTMLElement | null) {
  const place = anchor(trigger);
  if (!pop) return place;
  const box = trigger.getBoundingClientRect();
  const size = pop.getBoundingClientRect();
  if (place.top + size.height > window.innerHeight && box.top - GAP - size.height >= 0) place.top = box.top - GAP - size.height;
  if (place.left + size.width > window.innerWidth) place.left = Math.max(GAP, window.innerWidth - size.width - GAP);
  return place;
}
