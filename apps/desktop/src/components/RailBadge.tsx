import { badgeText } from "../railCount";
import "./RailBadge.css";

/**
 * The count on a folded sidebar icon's corner. Screen readers hear the count
 * in the row's name instead, so the badge is hidden from them.
 */
export default function RailBadge({ count }: { count: number }) {
  if (count <= 0) return null;
  return (
    <span className="pip" aria-hidden="true">
      {badgeText(count)}
    </span>
  );
}
