import Seg from "./Seg";

interface Props {
  all: boolean;
  /** How many items Active is hiding right now; 0 shows a bare "All". */
  hidden: number;
  onChange: (all: boolean) => void;
  /** The group's accessible name. */
  label: string;
  activeTitle: string;
  allTitle: string;
}

/** The Active | All switch: Active hides finished items, and All counts what Active hides. */
export default function ActiveAllSeg({ all, hidden, onChange, label, activeTitle, allTitle }: Props) {
  return (
    <Seg<"active" | "all">
      label={label}
      value={all ? "all" : "active"}
      onChange={(value) => onChange(value === "all")}
      options={[
        { value: "active", label: "Active", title: activeTitle },
        {
          value: "all",
          label: <>All{!all && hidden > 0 ? <span className="dim"> +{hidden}</span> : null}</>,
          title: allTitle,
        },
      ]}
    />
  );
}
