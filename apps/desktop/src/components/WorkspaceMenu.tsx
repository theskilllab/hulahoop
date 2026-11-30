import Icon from "../Icon";

type Props = {
  workspaces: { id: string; name: string }[];
  currentId: string;
  onSwitch: (id: string) => void;
  onSettings: () => void;
  onCreate: () => void;
  onLogOut: () => void;
};

/** The sidebar footer's menu: the workspaces, Settings, Create workspace and Log out. */
export default function WorkspaceMenu({ workspaces, currentId, onSwitch, onSettings, onCreate, onLogOut }: Props) {
  return (
    <div className="ws-menu" role="menu" aria-label="Workspaces">
      <div className="ws-head">Workspaces</div>
      {workspaces.map((entry) => (
        <button
          key={entry.id}
          className="ws-item"
          role="menuitemradio"
          aria-checked={entry.id === currentId}
          onClick={() => onSwitch(entry.id)}
        >
          <span className="ws-av" data-initial={entry.name[0]} aria-hidden="true" />
          <span className="fill">{entry.name}</span>
          {entry.id === currentId ? <Icon name="check" size={13} /> : null}
        </button>
      ))}
      <div className="ws-sep" />
      <button className="ws-item" role="menuitem" onClick={onSettings}>
        <Icon name="gear" size={14} />
        <span className="fill">Settings</span>
        <kbd>⌘,</kbd>
      </button>
      <button className="ws-item" role="menuitem" onClick={onCreate}>
        <Icon name="plus" size={14} />
        <span className="fill">Create workspace</span>
      </button>
      <div className="ws-sep" />
      <button className="ws-item" role="menuitem" onClick={onLogOut}>
        <span className="fill">Log out</span>
      </button>
    </div>
  );
}
