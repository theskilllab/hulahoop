import type { ReactNode } from "react";
import type { ScreenName } from "../devices";
import Icon from "../Icon";
import { navName } from "../railCount";
import Logo from "./Logo";
import RailBadge from "./RailBadge";

/** One screen in the rail, with its count and whether that count asks for attention. */
export type RailItem = { name: ScreenName; label: string; icon: string; count?: number; hot: boolean };

interface Props {
  collapsed: boolean;
  onToggle: () => void;
  items: RailItem[];
  viewName: string;
  onPick: (name: ScreenName) => void;
  /** The workspace footer at the rail's end. */
  footer: ReactNode;
}

/** The Mac's sidebar: the brand, one button per screen and the workspace footer. */
export default function Rail({ collapsed, onToggle, items, viewName, onPick, footer }: Props) {
  return (
    <aside className={collapsed ? "rail collapsed" : "rail"}>
      <div className="brand" data-drag>
        {collapsed ? null : <Logo />}
        {collapsed ? null : <span className="name">Hulahoop</span>}
        <button
          className="ghost small rail-toggle"
          onClick={onToggle}
          title={collapsed ? "Show the sidebar (⌥⌘S)" : "Hide the sidebar (⌥⌘S)"}
          aria-label={collapsed ? "Show the sidebar" : "Hide the sidebar"}
        >
          <Icon name="sidebar" size={15} />
        </button>
      </div>

      <nav>
        {items.map((item) => {
          // An open task is still the Tasks screen, with a panel over it.
          const current = viewName === item.name || (item.name === "tasks" && viewName === "issue");
          return (
            <button
              key={item.name}
              className={current ? "on" : ""}
              aria-current={current ? "page" : undefined}
              onClick={() => onPick(item.name)}
              title={collapsed ? item.label : undefined}
              aria-label={navName(item.label, item.count)}
            >
              <Icon name={item.icon} />
              {collapsed && item.hot ? <RailBadge count={item.count ?? 0} /> : null}
              {!collapsed ? <span className="label">{item.label}</span> : null}
              {!collapsed && item.count ? (
                <span className={item.hot && item.count > 0 ? "tally hot" : "tally"}>{item.count}</span>
              ) : null}
            </button>
          );
        })}
      </nav>

      {footer}
    </aside>
  );
}
