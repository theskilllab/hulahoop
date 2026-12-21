import type { ReactNode } from "react";
import { SCREEN_INFO, TABLET_RAIL, type ScreenName } from "../devices";
import Icon from "../Icon";
import { navName } from "../railCount";
import Logo from "./Logo";
import RailBadge from "./RailBadge";
import "./TabletRail.css";

/** The counts the tablet's sidebar draws; the Mac rail's other tallies are left out. */
export type TabletRailCounts = { inbox: number; prs: number; lumi: number };

type RowProps = {
  name: ScreenName;
  open: boolean;
  current: boolean;
  count?: number;
  onPick: (name: ScreenName) => void;
};

/** One screen's row: its icon, and its label and count when the sidebar is open. */
function Row({ name, open, current, count, onPick }: RowProps) {
  const { label, icon } = SCREEN_INFO[name];
  return (
    <button
      type="button"
      className="tablet-rail-row"
      aria-current={current ? "page" : undefined}
      // Folded, the label is not drawn, so the row still needs its name.
      aria-label={navName(label, count) ?? (open ? undefined : label)}
      onClick={() => onPick(name)}
    >
      <Icon name={icon} size={22} />
      {open ? <span className="tablet-rail-label">{label}</span> : <RailBadge count={count ?? 0} />}
      {open && count ? <span className="tally hot">{count}</span> : null}
    </button>
  );
}

/**
 * The iPad's sidebar: the main screens, then the group named Workspace, then
 * the footer it is given. Open it names every row; folded it keeps icons and
 * corner badges. Only Inbox, Pull requests and Lumi carry counts.
 */
export default function TabletRail({ open, onToggle, current, counts, onPick, footer }: {
  open: boolean;
  onToggle: () => void;
  /** The screen marked as the page; none while no row is current. */
  current: string | null;
  counts: TabletRailCounts;
  onPick: (name: ScreenName) => void;
  /** The workspace button and its menu, at the sidebar's end. */
  footer: ReactNode;
}) {
  const countOf: Partial<Record<ScreenName, number>> = counts;
  const row = (name: ScreenName) => (
    <Row key={name} name={name} open={open} current={current === name} count={countOf[name]} onPick={onPick} />
  );

  return (
    <aside className="tablet-rail" data-folded={open ? undefined : "true"}>
      <div className="tablet-rail-head">
        {open ? <Logo /> : null}
        {open ? <span className="tablet-rail-name">Hulahoop</span> : null}
        <button
          type="button"
          className="ghost icon-btn tablet-rail-fold"
          aria-label={open ? "Fold sidebar" : "Unfold sidebar"}
          aria-expanded={open}
          onClick={onToggle}
        >
          <Icon name="sidebar" size={22} />
        </button>
      </div>
      <div className="tablet-rail-rows">
        <nav aria-label="Main">{TABLET_RAIL.main.map(row)}</nav>
        <div role="group" aria-label="Workspace">
          {open ? <div className="tablet-rail-group">Workspace</div> : null}
          {TABLET_RAIL.workspace.map(row)}
        </div>
      </div>
      {footer}
    </aside>
  );
}
