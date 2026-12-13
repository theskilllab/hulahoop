import { useEffect } from "react";

/** A stand-in screen that renders only a test id. */
export const stub = (name: string) =>
  function Stub() {
    return <div data-testid={`screen-${name}`} />;
  };

/** A stand-in screen that honours a create request the way the real ones must. */
export function creating(name: string) {
  return function Screen({ createRequested, onCreateHandled }: { createRequested?: boolean; onCreateHandled?: () => void }) {
    useEffect(() => {
      if (createRequested) onCreateHandled?.();
    }, [createRequested, onCreateHandled]);
    return <div data-testid={`screen-${name}`} data-create={createRequested ? "yes" : "no"} />;
  };
}

/**
 * A stand-in Lumi panel that shows whether it is open and which message it is
 * asked to show, and opens routine r2 as a routine card's Open routine does.
 */
export function LumiStub({
  open,
  focusMessage,
  onOpenRoutine,
}: {
  open: boolean;
  focusMessage?: string | null;
  onOpenRoutine?: (id: string) => void;
}) {
  return (
    <div data-testid="lumi" data-open={open ? "yes" : "no"} data-focus={focusMessage ?? ""}>
      <button onClick={() => onOpenRoutine?.("r2")}>Open routine r2</button>
    </div>
  );
}
