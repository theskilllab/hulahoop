import type { SendOnOffer } from "../sendOnApi";

/**
 * The buttons under an agent's question: the ordinary answer, which resumes
 * the agent, and, when the task offers it, answering without a turn, with a
 * hint saying who does not run and where the task goes.
 */
export default function AnswerActions({ offer, disabled, onResume, onSendOn }: {
  offer: SendOnOffer | null | undefined;
  disabled: boolean;
  onResume: () => void;
  onSendOn: () => void;
}) {
  return (
    <>
      {offer ? (
        <p className="dim blocked-hint">
          Answer without a turn when nothing is left to do: {offer.asker} does not run, the answer stays on the task for the next agent to read,
          and the task goes on to {offer.nextAgent ?? offer.status}.
        </p>
      ) : null}
      <div className="row end">
        {offer ? (
          <button type="button" className="secondary" disabled={disabled} onClick={onSendOn}>
            Answer without a turn
          </button>
        ) : null}
        <button type="button" className="primary" disabled={disabled} onClick={onResume}>
          Answer and resume
        </button>
      </div>
    </>
  );
}
