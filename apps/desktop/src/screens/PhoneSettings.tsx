import { useEffect, useRef, useState } from "react";
import { loadMe, savedRemote, type Workspace } from "../api";
import { Group, GroupNote, GroupRow } from "../components/GroupList";
import Icon from "../Icon";
import LumiNotes from "../components/LumiNotes";
import Switch from "../components/Switch";
import PageHeader from "../PageHeader";
import { hasDesktopShell, isMobileShell } from "../shell";
import { playSound, setSoundsOn, soundsOn } from "../sounds";
import { applyTheme, resolvedTheme, savedPalette, THEME_GROUPS, THEMES, type ThemeChoice } from "../theme";
import { closeModal } from "../useModal";
import ApiTokens from "./ApiTokens";
import { GithubAccountBlock } from "./Settings";
import WorkspaceSheet from "./WorkspaceSheet";

const THEME_SUB: Record<ThemeChoice["kind"], string> = { auto: "Follows your device", dark: "Dark", light: "Light" };

/** The themes as radio rows, one group per family; a press applies and stores the theme at once. */
function ThemeGroups() {
  const [palette, setPalette] = useState(savedPalette());
  const painted = resolvedTheme(palette);

  return (
    <div role="radiogroup" aria-label="Theme">
      {THEME_GROUPS.map((group, index) => (
        <Group key={group} title={index === 0 ? "Appearance" : group}>
          {THEMES.filter((theme) => theme.group === group).map((theme) => {
            const on = palette === theme.id;
            const swatch = theme.kind === "auto" && painted === "dark" && theme.darkSwatch ? theme.darkSwatch : theme.swatch;
            return (
              <GroupRow
                key={theme.id}
                role="radio"
                checked={on}
                lead={<span aria-hidden="true" className="th-sw">{swatch.map((color) => <i key={color} style={{ background: color }} />)}</span>}
                title={theme.name}
                sub={THEME_SUB[theme.kind]}
                trail={on ? <Icon name="check" size={18} /> : null}
                onClick={() => { setPalette(theme.id); applyTheme(theme.id); }}
              />
            );
          })}
        </Group>
      ))}
    </div>
  );
}

/** "Play sounds", kept on this device; the Try buttons only where a shell can play them. */
function Sounds() {
  const [on, setOn] = useState(soundsOn);

  const toggle = (next: boolean) => {
    setOn(next);
    setSoundsOn(next);
    if (next) playSound("inbox");
  };

  return (
    <Group title="Sounds">
      <GroupRow
        title="Play sounds"
        sub={
          isMobileShell()
            ? "Notifications about your Inbox and finished tasks play a sound."
            : "We notify you when tasks reach your Inbox or when they are done."
        }
        trail={<Switch label="Play sounds" checked={on} onChange={toggle} />}
      />
      {hasDesktopShell() ? (
        <GroupRow
          title={
            <span className="row">
              <button type="button" className="secondary" onClick={() => playSound("inbox")}>Try inbox sound</button>
              <button type="button" className="secondary" onClick={() => playSound("done")}>Try done sound</button>
            </span>
          }
        />
      ) : null}
    </Group>
  );
}

/** What the Workspace row says under the name; a fact the workspace lacks is left out. */
function workspaceFacts(workspace: Workspace): string {
  return [
    `Prefix ${workspace.defaultPrefix}`,
    workspace.lumiModel ? `Lumi uses ${workspace.lumiModel}` : null,
    workspace.timeZone,
  ].filter(Boolean).join(" · ");
}

/** Who is signed in to which server, with Sign out; the host alone until, or unless, the server says who. */
function Account({ url, onSignOut }: { url: string; onSignOut: () => void }) {
  const [name, setName] = useState<string | null>(null);
  const host = new URL(url).host;

  useEffect(() => {
    let live = true;
    loadMe().then((me) => { if (live) setName(me.name); }, () => undefined);
    return () => { live = false; };
  }, []);

  return (
    <Group title="Account">
      <GroupRow
        title={name ?? host}
        sub={name ? host : undefined}
        trail={<button type="button" className="secondary" onClick={onSignOut}>Sign out</button>}
      />
    </Group>
  );
}

type Props = {
  workspace: Workspace;
  onChanged: () => Promise<void>;
  onSignOut: () => void;
};

/**
 * Settings on a tablet: a screen in the stage under the sidebar, with the
 * person's own settings only. Workspace settings are the Mac's.
 */
function TabletSettings({ workspace, onSignOut }: Omit<Props, "onChanged">) {
  const remote = savedRemote();
  return (
    <section className="screen">
      <PageHeader title="Settings" />
      <div className="settings-content">
        <GithubAccountBlock />
        <ApiTokens />
        <LumiNotes workspaceId={workspace.id} grouped />
        <ThemeGroups />
        <Sounds />
        {remote ? <Account url={remote.url} onSignOut={onSignOut} /> : null}
      </div>
    </section>
  );
}

/**
 * Settings on a phone or a tablet. On the phone it is a tab screen of grouped
 * lists, outside the top layer so the tab bar stays over it; everything on it
 * applies at once, and the only form, Workspace settings, has its own Save in
 * a sheet. With `tablet` it is a screen in the stage with the personal
 * settings only, the GitHub account and API tokens first, and no Workspace.
 */
export default function PhoneSettings({ tablet = false, ...props }: Props & { tablet?: boolean }) {
  return tablet ? <TabletSettings workspace={props.workspace} onSignOut={props.onSignOut} /> : <PhoneSettingsDialog {...props} />;
}

/** The phone's Settings tab: a dialog shown in place, with the Workspace row and its sheet. */
function PhoneSettingsDialog({ workspace, onChanged, onSignOut }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [sheet, setSheet] = useState(false);
  const remote = savedRemote();

  useEffect(() => {
    const node = dialog.current;
    node?.show();
    return () => closeModal(node);
  }, []);

  return (
    <>
      <dialog aria-labelledby="settings-title" className="settings-dialog phone-settings" ref={dialog}>
        <div className="settings-head">
          <h2 id="settings-title" className="fill">Settings</h2>
        </div>
        <div className="settings-content">
          <LumiNotes workspaceId={workspace.id} grouped />
          <ThemeGroups />
          <Sounds />
          <Group title="Workspace">
            <GroupRow title={workspace.name} sub={workspaceFacts(workspace)} trail={<Icon name="chevron" />} onClick={() => setSheet(true)} />
          </Group>
          {remote ? <Account url={remote.url} onSignOut={onSignOut} /> : null}
          <GroupNote>Connectors and the workflow are on iPad and your Mac.</GroupNote>
        </div>
      </dialog>
      {sheet && <WorkspaceSheet workspace={workspace} onChanged={onChanged} onClose={() => setSheet(false)} />}
    </>
  );
}
