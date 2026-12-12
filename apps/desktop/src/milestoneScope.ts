import { useState } from "react";

/** sessionStorage, not localStorage: the choice lasts for the session and is forgotten on restart. */
const KEY = "hulahoop.milestones.all";

/** Whether the Milestones screen shows closed milestones too. Kept for the session only. */
export function useShowAllMilestones(): [boolean, (all: boolean) => void] {
  const [all, setAll] = useState(() => sessionStorage.getItem(KEY) === "1");
  function choose(next: boolean) {
    setAll(next);
    if (next) sessionStorage.setItem(KEY, "1");
    else sessionStorage.removeItem(KEY);
  }
  return [all, choose];
}
