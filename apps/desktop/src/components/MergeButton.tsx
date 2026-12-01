import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import type { MergeMethod } from "../api";
import Icon from "../Icon";

/** The merge button's label for each method. */
export const MERGE_LABEL: Record<MergeMethod, string> = {
  MERGE: "Merge",
  SQUASH: "Squash and merge",
  REBASE: "Rebase and merge",
};

const MERGE_HINT: Record<MergeMethod, string> = {
  MERGE: "Keep every commit, joined by a merge commit",
  SQUASH: "One commit on the base branch",
  REBASE: "Replay the commits onto the base branch",
};

/** Merge with the chosen method, or pick another from the menu beside it. */
export default function MergeButton({
  methods,
  chosen,
  onChoose,
  disabled,
  busy,
  title,
  onMerge,
}: {
  methods: MergeMethod[];
  chosen: MergeMethod | null;
  onChoose: (method: MergeMethod) => void;
  disabled: boolean;
  busy: boolean;
  /** Why merging is blocked, when it is. */
  title: string;
  onMerge: () => void;
}) {
  const [menu, setMenu] = useState(false);
  const wrap = useRef<HTMLSpanElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!menu) return;
    const close = (event: MouseEvent) => {
      if (!wrap.current?.contains(event.target as Node)) setMenu(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setMenu(false);
        toggle.current?.focus();
      }
    };
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", escape, true);
    wrap.current?.querySelector<HTMLButtonElement>('[role="menuitemradio"][aria-checked="true"]')?.focus();
    return () => {
      document.removeEventListener("mousedown", close);
      document.removeEventListener("keydown", escape, true);
    };
  }, [menu]);

  /** Arrow keys, Home and End move between the methods, as in any menu. */
  function moveInMenu(event: ReactKeyboardEvent<HTMLSpanElement>) {
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    const items = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]'));
    if (items.length === 0) return;
    event.preventDefault();
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    const next =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? items.length - 1
          : (at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[next].focus();
  }

  return (
    <span
      className="pr-merge"
      ref={wrap}
      onBlur={(event) => {
        // Tab out of the menu closes it. A click elsewhere is the mousedown listener's job.
        const to = event.relatedTarget as Node | null;
        if (menu && to && !wrap.current?.contains(to)) setMenu(false);
      }}
    >
      <button type="button" className="btn ok pr-merge-main" disabled={disabled} title={title || undefined} onClick={onMerge}>
        {busy ? "Merging…" : chosen ? MERGE_LABEL[chosen] : "Merge"}
      </button>
      {methods.length > 1 ? (
        <button
          ref={toggle}
          type="button"
          className="btn ok pr-merge-more"
          aria-label="Merge method"
          aria-haspopup="menu"
          aria-expanded={menu}
          disabled={disabled}
          title={title || undefined}
          onClick={() => setMenu((on) => !on)}
        >
          <Icon name="chevdown" size={12} />
        </button>
      ) : null}
      {menu ? (
        <span className="pr-merge-menu" role="menu" aria-label="Merge method" onKeyDown={moveInMenu}>
          {methods.map((method) => (
            <button
              key={method}
              type="button"
              role="menuitemradio"
              tabIndex={-1}
              aria-checked={method === chosen}
              onClick={() => {
                onChoose(method);
                setMenu(false);
                toggle.current?.focus();
              }}
            >
              <span className="pr-merge-check" aria-hidden="true">
                {method === chosen ? <Icon name="check" size={12} /> : null}
              </span>
              <span>
                <strong>{MERGE_LABEL[method]}</strong>
                <span className="muted small">{MERGE_HINT[method]}</span>
              </span>
            </button>
          ))}
        </span>
      ) : null}
    </span>
  );
}
