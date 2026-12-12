import { useId } from "react";

/**
 * Every zone this browser knows, UTC first and only once, plus the saved zone
 * when the browser lacks it: the server's zone list and the webview's ICU can
 * differ, and a select whose value matches no option shows nothing.
 */
function zones(saved: string | null): string[] {
  const known = ["UTC", ...Intl.supportedValuesOf("timeZone").filter((zone) => zone !== "UTC")];
  return saved === null || known.includes(saved) ? known : [...known, saved];
}

/** The zone this computer is set to. */
function computerZone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone;
}

/**
 * The workspace's time zone as a select. `value` null is the unset choice,
 * which reads as UTC; it is offered only while nothing is saved.
 */
export default function TimeZoneField({
  value,
  saved,
  onChange,
}: {
  value: string | null;
  saved: string | null;
  onChange: (zone: string) => void;
}) {
  const id = useId();
  const own = computerZone();
  return (
    <div className="settings-block">
      <label className="field-label" htmlFor={id}>
        Time zone
      </label>
      <div className="row">
        <select id={id} value={value ?? ""} onChange={(event) => onChange(event.target.value)}>
          {saved === null ? <option value="">UTC (not set)</option> : null}
          {zones(saved).map((zone) => (
            <option key={zone} value={zone}>
              {zone}
            </option>
          ))}
        </select>
        {own && own !== value ? (
          <button type="button" className="linkbtn" onClick={() => onChange(own)}>
            {`Use this computer's (${own})`}
          </button>
        ) : null}
      </div>
      <p className="dim small">Routines run and their times are shown in this zone.</p>
    </div>
  );
}
