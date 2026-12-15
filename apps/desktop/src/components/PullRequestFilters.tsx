import type { PullRequestFilter } from "../api";
import { useDevice } from "../useDevice";
import FilterPill, { FilterPillRow } from "./FilterPill";

interface Props {
  options: { value: PullRequestFilter; label: string }[];
  value: PullRequestFilter;
  onPick: (value: PullRequestFilter) => void;
}

/** The pull requests' filters: the phone's row of pills, or the Mac's wrapping buttons. */
export default function PullRequestFilters({ options, value, onPick }: Props) {
  const phone = useDevice() === "phone";
  const pick = (next: PullRequestFilter) => {
    if (next !== value) onPick(next);
  };
  if (phone) {
    return (
      <FilterPillRow label="Filter">
        {options.map((option) => (
          <FilterPill key={option.value} pressed={value === option.value} onClick={() => pick(option.value)}>
            {option.label}
          </FilterPill>
        ))}
      </FilterPillRow>
    );
  }
  return (
    <div className="pr-filters" role="group" aria-label="Filter">
      {options.map((option) => (
        <button key={option.value} type="button" aria-pressed={value === option.value} onClick={() => pick(option.value)}>
          {option.label}
        </button>
      ))}
    </div>
  );
}
