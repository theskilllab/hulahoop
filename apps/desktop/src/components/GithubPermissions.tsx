import { useEffect, useState } from "react";
import { loadGithubInstallations, type GithubInstallation, type GithubPermission } from "../api";
import { message } from "../connectorBits";

/** What a permission's chip says: granted, absent, or granted at too low a level. */
function PermissionStatus({ permission }: { permission: GithubPermission }) {
  if (permission.ok) return <span className="chip ok">Granted</span>;
  if (permission.granted === null) return <span className="chip warn">Missing</span>;
  return <span className="chip warn">{`Has ${permission.granted}, needs ${permission.needed}`}</span>;
}

function InstallationPermissions({ installation }: { installation: GithubInstallation }) {
  const missing = installation.permissions.filter((permission) => !permission.ok).length;
  return (
    <div>
      <div className="cn-perm-head">
        <strong>{installation.account}</strong>
        <span className="dim small">
          {installation.allRepositories ? "All repositories" : "Selected repositories"}
        </span>
        {installation.suspended ? <span className="chip warn">Suspended</span> : null}
        {missing ? <span className="chip warn">{`${missing} missing`}</span> : null}
      </div>
      <ul className="cn-perm-list">
        {installation.permissions.map((permission) => (
          <li key={permission.key} className="cn-perm">
            <PermissionStatus permission={permission} />
            <span>
              {`${permission.name} · ${permission.needed}`}
              <br />
              <span className="dim small">{permission.serves}</span>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * What each installation of the GitHub app grants against what Hulahoop needs.
 * Read from GitHub when shown and on request, never stored: grants change on
 * GitHub without telling us.
 */
export default function GithubPermissions() {
  const [installations, setInstallations] = useState<GithubInstallation[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);

  const check = () => {
    setChecking(true);
    loadGithubInstallations()
      .then((found) => {
        setInstallations(found);
        setProblem(null);
      })
      .catch((error) => setProblem(message(error)))
      .finally(() => setChecking(false));
  };

  useEffect(check, []);

  const anyMissing = installations?.some((installation) =>
    installation.permissions.some((permission) => !permission.ok),
  );

  return (
    <div className="cn-perms">
      {checking ? <span className="dim small">Checking permissions…</span> : null}
      {problem ? (
        <p className="error" role="alert">
          Could not read the app's permissions: {problem}
        </p>
      ) : null}
      {installations?.length === 0 ? (
        <span className="dim small">
          The app is not installed on any account yet. Install it on GitHub, then check again.
        </span>
      ) : null}
      {installations?.map((installation) => (
        <InstallationPermissions key={installation.id} installation={installation} />
      ))}
      {anyMissing ? (
        <span className="dim small">
          Grant the missing permissions in the app's settings on GitHub, then accept the request on each
          installation.
        </span>
      ) : null}
      <div>
        <button type="button" className="link" disabled={checking} onClick={check}>
          Check again
        </button>
      </div>
    </div>
  );
}
