import type { Workspace } from "../api";
import Icon from "../Icon";
import WorkspaceMenu from "./WorkspaceMenu";

interface Props {
  workspace: Workspace;
  workspaces: Workspace[];
  /** The sidebar is folded, so the button shows only the workspace's initial. */
  folded: boolean;
  menuOpen: boolean;
  setMenuOpen: (open: boolean) => void;
  onSwitch: (id: string) => void;
  onOpenSettings: () => void;
  onCreate: () => void;
  onLogOut: () => void;
}

/** The workspace button and its menu, at the end of either sidebar. */
export default function WorkspaceFooter({
  workspace,
  workspaces,
  folded,
  menuOpen,
  setMenuOpen,
  onSwitch,
  onOpenSettings,
  onCreate,
  onLogOut,
}: Props) {
  const initial = workspaces.find((entry) => entry.id === workspace.id)?.name?.[0] ?? "H";
  return (
    <footer className="ws-foot">
      <button
        className="ws-btn"
        onClick={() => setMenuOpen(!menuOpen)}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        title={folded ? workspace.name : "Switch workspace"}
      >
        <span className="ws-av">{initial}</span>
        {!folded ? (
          <>
            <span className="ws-name">{workspace.name}</span>
            <Icon name="updown" size={13} />
          </>
        ) : null}
      </button>

      {menuOpen ? (
        <WorkspaceMenu
          workspaces={workspaces}
          currentId={workspace.id}
          onSwitch={onSwitch}
          onSettings={() => {
            setMenuOpen(false);
            onOpenSettings();
          }}
          onCreate={() => {
            setMenuOpen(false);
            onCreate();
          }}
          onLogOut={onLogOut}
        />
      ) : null}
    </footer>
  );
}
