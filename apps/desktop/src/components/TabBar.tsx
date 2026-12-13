import Icon from "../Icon";
import { navName } from "../railCount";
import RailBadge from "./RailBadge";
import "./TabBar.css";

/** One tab: the view it opens, how it is named and drawn, and its count. */
export interface Tab {
  name: string;
  label: string;
  icon: string;
  count?: number;
}

/**
 * The phone's floating navigation: icon-only tabs named by their label and
 * count, the current one marked as the page, a pip on a count above 0.
 */
export default function TabBar({ tabs, current, onPick }: { tabs: Tab[]; current: string | null; onPick: (name: string) => void }) {
  return (
    <nav className="tab-bar" aria-label="Tabs">
      {tabs.map((tab) => (
        <button
          key={tab.name}
          type="button"
          className="tab-bar-tab"
          aria-label={navName(tab.label, tab.count) ?? tab.label}
          aria-current={tab.name === current ? "page" : undefined}
          onClick={() => onPick(tab.name)}
        >
          <Icon name={tab.icon} size={26} />
          <RailBadge count={tab.count ?? 0} />
        </button>
      ))}
    </nav>
  );
}
