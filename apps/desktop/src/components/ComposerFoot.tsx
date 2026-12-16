/**
 * The foot of the comment box: on a Blocked task, a notice that a comment starts no agent and,
 * where Resume is offered, the action that sends the comment and resumes the task.
 */
export default function ComposerFoot({ blocked, asked, resumeOffered, disabled, onSend }: {
  blocked: boolean;
  /** The task waits on an agent's question, which only an answer resumes. */
  asked: boolean;
  resumeOffered: boolean;
  disabled: boolean;
  onSend: (resume: boolean) => void;
}) {
  const offered = blocked && resumeOffered;
  return (
    <>
      {blocked ? (
        <p className="dim small" role="note">
          This task is Blocked, so no agent will act on a comment.
          {offered ? " Comment and resume sends it and starts the agent Resume would start." : asked ? " Answer the question above to resume it." : null}
        </p>
      ) : null}
      <div className="composer-foot">
        <span className="dim small">⌘↵ to send · @ to mention an agent or Lumi</span>
        <div className="row">
          {offered ? (
            <button type="button" className="secondary" disabled={disabled} onClick={() => onSend(true)}>
              Comment and resume
            </button>
          ) : null}
          <button type="button" className="primary" disabled={disabled} onClick={() => onSend(false)}>
            Comment
          </button>
        </div>
      </div>
    </>
  );
}
