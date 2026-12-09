import { useEffect, useState } from "react";
import { fetchArtifactBlob, type ArtifactFile } from "../api";

const TEXT_MIME = /^(text\/|application\/(json|xml|x-yaml|yaml|toml|javascript|typescript))/;
const TEXT_EXT = /\.(md|txt|json|ya?ml|toml|csv|log|ts|tsx|js|rs|py|go|sh|sql|html|css)$/i;

/** What a preview needs of a file: one of an artifact's files, with its title when known. */
export type Previewable = Pick<ArtifactFile, "id" | "filename" | "mime"> & { title?: string };

/** Whether a file can be shown inline, and how: as an image or as text. */
export function previewKind(file: Previewable): "image" | "text" | null {
  if (file.mime?.startsWith("image/")) return "image";
  if ((file.mime && TEXT_MIME.test(file.mime)) || TEXT_EXT.test(file.filename)) return "text";
  return null;
}

/** An image or the first part of a text file, fetched when the row opens. */
export function Preview({ file }: { file: Previewable }) {
  const kind = previewKind(file);
  const [url, setUrl] = useState<string | null>(null);
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    let objectUrl: string | null = null;
    fetchArtifactBlob(file)
      .then(async (blob) => {
        if (!alive) return;
        if (kind === "image") {
          objectUrl = URL.createObjectURL(blob);
          setUrl(objectUrl);
        } else {
          const content = await blob.slice(0, 64 * 1024).text();
          if (alive) setText(content);
        }
      })
      .catch((cause) => alive && setError(cause instanceof Error ? cause.message : String(cause)));
    return () => {
      alive = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
    // A reload hands over a new object for the same file; only a new file is fetched.
    // eslint-disable-next-line react-hooks/exhaustive-deps -- keyed on the file's id
  }, [file.id, kind]);

  if (error) return <p className="error">{error}</p>;
  if (kind === "image") return url ? <img className="file-preview-img" src={url} alt={file.title || file.filename} /> : <p className="dim small">Loading…</p>;
  return text === null ? <p className="dim small">Loading…</p> : <pre className="file-preview-text">{text}</pre>;
}
