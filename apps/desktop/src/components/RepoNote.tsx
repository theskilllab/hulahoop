import "./RepoNote.css";

/**
 * A line under a repository's row in the project dialog: that Hulahoop will
 * create the base of an empty repository being linked, or why the saved
 * repository's last fetch failed. Nothing when there is neither.
 */
export function RepoNote({ empty, base, problem }: { empty: boolean; base: string; problem?: string | null }) {
  if (problem) return <p className="repo-note">{problem}</p>;
  if (!empty) return null;
  return (
    <p className="repo-note">
      This repository is empty. Hulahoop will create <code>{base.trim() || "main"}</code>.
    </p>
  );
}
