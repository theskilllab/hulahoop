import { Fragment, useId } from "react";
import type { Repo } from "../api";
import { whoSet, type EnvironmentChoice, type Recording, type RepoSettingsDraft } from "../repoSettings";
import Select, { type SelectOption } from "./Select";
import ToolFolders from "./ToolFolders";
import "./RepoSettings.css";

const NOT_RECORDED = "Not recorded yet. Its onboarding run records it.";
const COMMAND_HINT = "Leave empty for none. One step per line.";
const CACHE_HINT = "One name per line. Each points at a folder of its own in this repository's cache.";

type Field = "environment" | "setup" | "format";

/**
 * A saved repository's environment and its setup and format commands, with who
 * set each. Closed, it shows them; open (`editing`), an owner corrects them in
 * `draft`, which the project dialog saves with its other fields. Where the
 * repository's environment records tools, its tool folders follow, and its
 * cache variables are edited with the commands.
 */
export default function RepoSettings({
  repo,
  draft,
  environments,
  editing,
  onChange,
}: {
  repo: Repo;
  draft: RepoSettingsDraft;
  environments: EnvironmentChoice[];
  editing: boolean;
  onChange: (draft: RepoSettingsDraft) => void;
}) {
  const recordingOf = (field: Field) => repo.recordings.find((recording) => recording.field === field);
  const recordsTools = environments.some((choice) => choice.name === repo.environment && choice.recordsTools);
  // One element in the same place open and closed, so the folders an owner
  // changed are still shown after the form closes.
  const folders = recordsTools ? <ToolFolders repoId={repo.id} folders={repo.toolFolders ?? []} editing={editing} /> : null;
  const onboarding = <OnboardingLine repo={repo} />;
  if (editing) {
    return (
      <>
        {onboarding}
        <SettingsForm
          draft={draft}
          environments={environments}
          recordsTools={recordsTools}
          recordingOf={recordingOf}
          onChange={onChange}
        />
        {folders}
      </>
    );
  }
  const label = (name: string) => environments.find((choice) => choice.name === name)?.label ?? name;
  const rows: { term: string; field: Field; value: string | null; command: boolean }[] = [
    { term: "Environment", field: "environment", value: repo.environment === null ? null : label(repo.environment), command: false },
    { term: "Setup", field: "setup", value: repo.setupCommand, command: true },
    { term: "Format", field: "format", value: repo.formatCommand, command: true },
  ];
  return (
    <>
      {onboarding}
      <dl className="repo-settings">
        {rows.map((row) => (
          <Fragment key={row.field}>
            <dt>{row.term}</dt>
            <dd>
              <RecordedValue recording={recordingOf(row.field)} value={row.value} command={row.command} />
            </dd>
          </Fragment>
        ))}
      </dl>
      {folders}
    </>
  );
}

/** While the repository is not onboarded yet, the task that onboards it, or that none is filed before its first fetch. */
function OnboardingLine({ repo }: { repo: Repo }) {
  if (repo.onboardedAt !== null) return null;
  const text = repo.onboarding
    ? `Being onboarded in ${repo.onboarding.issueKey}; tasks here start when it is done.`
    : "Waiting for its first fetch.";
  return <p className="pj-hint">{text}</p>;
}

/** One recorded value and who set it, or that nothing recorded it yet. */
function RecordedValue({ recording, value, command }: { recording?: Recording; value: string | null; command: boolean }) {
  if (!recording || value === null) return <span className="pj-hint">{NOT_RECORDED}</span>;
  return (
    <>
      {command && value === "" ? (
        <span className="repo-settings-none">none</span>
      ) : (
        <span className={command ? "mono repo-settings-command" : undefined}>{value}</span>
      )}
      <span className="pj-hint">{whoSet(recording, new Date())}</span>
    </>
  );
}

/** Who set a field, under its editor; nothing while nothing recorded it. */
function WhoSet({ recording }: { recording?: Recording }) {
  return recording ? <p className="pj-hint">{whoSet(recording, new Date())}</p> : null;
}

function SettingsForm({
  draft,
  environments,
  recordsTools,
  recordingOf,
  onChange,
}: {
  draft: RepoSettingsDraft;
  environments: EnvironmentChoice[];
  recordsTools: boolean;
  recordingOf: (field: Field) => Recording | undefined;
  onChange: (draft: RepoSettingsDraft) => void;
}) {
  const ids = { setup: useId(), format: useId(), hint: useId(), cache: useId(), cacheHint: useId() };
  const options: SelectOption[] = environments.map((choice) => ({ value: choice.name, label: choice.label }));
  if (draft.environment === null) options.unshift({ value: "", label: "Not recorded yet" });
  else if (!environments.some((choice) => choice.name === draft.environment)) {
    options.push({ value: draft.environment, label: draft.environment });
  }
  return (
    <div className="repo-settings-form">
      <span className="field-label">Environment</span>
      <Select
        label="Environment"
        value={draft.environment ?? ""}
        options={options}
        onChange={(name) => name && onChange({ ...draft, environment: name })}
      />
      <WhoSet recording={recordingOf("environment")} />
      <label className="field-label" htmlFor={ids.setup}>
        Setup command
      </label>
      <textarea
        id={ids.setup}
        className="mono"
        rows={2}
        value={draft.setupCommand}
        aria-describedby={ids.hint}
        onChange={(event) => onChange({ ...draft, setupCommand: event.target.value })}
      />
      <WhoSet recording={recordingOf("setup")} />
      <label className="field-label" htmlFor={ids.format}>
        Format command
      </label>
      <textarea
        id={ids.format}
        className="mono"
        rows={2}
        value={draft.formatCommand}
        aria-describedby={ids.hint}
        onChange={(event) => onChange({ ...draft, formatCommand: event.target.value })}
      />
      <WhoSet recording={recordingOf("format")} />
      <p className="pj-hint" id={ids.hint}>
        {COMMAND_HINT}
      </p>
      {recordsTools ? (
        <>
          <label className="field-label" htmlFor={ids.cache}>
            Cache variables
          </label>
          <textarea
            id={ids.cache}
            className="mono"
            rows={2}
            value={draft.cacheVariables ?? ""}
            aria-describedby={ids.cacheHint}
            onChange={(event) => onChange({ ...draft, cacheVariables: event.target.value })}
          />
          <p className="pj-hint" id={ids.cacheHint}>
            {CACHE_HINT}
          </p>
        </>
      ) : null}
    </div>
  );
}
