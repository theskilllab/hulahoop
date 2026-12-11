/** Short questions the person can ask with one press. */
export default function LumiChips({
  chips,
  onPick,
}: {
  chips: string[];
  onPick: (chip: string) => void;
}) {
  return (
    <div className="as-chips">
      {chips.map((chip) => (
        <button key={chip} type="button" className="as-chip" onClick={() => onPick(chip)}>
          {chip}
        </button>
      ))}
    </div>
  );
}
