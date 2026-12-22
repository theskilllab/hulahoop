import { useCallback, useEffect, useRef, useState } from "react";

import { loadAgentSkills, loadSkillUsage, type Skill } from "../api";

/** An agent and the skills it carries. */
export interface Carrier {
  id: string;
  name: string;
  skills: Skill[];
}

/**
 * The Skills screen's own list, started from App's copy.
 *
 * App's list is taken once, while the screen has none: App refreshes often, and a
 * later list must never replace text a person is typing. In the other direction,
 * the screen tells App whenever its list is newer, so leaving and coming back never
 * starts from text older than what was just written.
 */
export function useSkillsCopy(appSkills: Skill[] | null, onList?: (list: Skill[]) => void) {
  const [skills, setSkills] = useState<Skill[]>(appSkills ?? []);
  const [selected, setSelected] = useState<string | null>(appSkills?.[0]?.id ?? null);
  // A write reads what is on screen rather than what the last render closed over.
  const latest = useRef<Skill[]>(appSkills ?? []);
  const seeded = useRef(appSkills !== null);
  // The screen's unmount flush runs its first render's code, so `onList` is read here.
  const latestOnList = useRef(onList);

  useEffect(() => {
    latest.current = skills;
  }, [skills]);

  useEffect(() => {
    latestOnList.current = onList;
  }, [onList]);

  useEffect(() => {
    if (seeded.current || appSkills === null) return;
    seeded.current = true;
    setSkills(appSkills);
    setSelected((current) => current ?? appSkills[0]?.id ?? null);
  }, [appSkills]);

  /** Show a list the screen loaded itself, and hand it to App. */
  const adopt = useCallback((loaded: Skill[]) => {
    seeded.current = true;
    setSkills(loaded);
    latestOnList.current?.(loaded);
  }, []);

  /** Hand App the list as it is on screen now. */
  const report = useCallback(() => latestOnList.current?.(latest.current), []);

  return { skills, setSkills, selected, setSelected, latest, adopt, report };
}

/**
 * Who carries which skill. App does not hold these, so the screen loads them when
 * it opens; `fail` gets the reason when it cannot.
 */
export function useSkillCarriers(workspaceId: string, fail: (reason: string | null) => void) {
  // A skill is worth writing once and attaching many times, so the page has to
  // show the attachments it already has.
  const [usage, setUsage] = useState<Record<string, string[]>>({});
  const [roster, setRoster] = useState<Carrier[]>([]);

  useEffect(() => {
    let live = true;
    Promise.all([loadSkillUsage(workspaceId), loadAgentSkills(workspaceId)])
      .then(([who, carriers]) => {
        if (!live) return;
        setUsage(who);
        setRoster(carriers);
        fail(null);
      })
      .catch((problem: unknown) => {
        if (live) fail(problem instanceof Error ? problem.message : String(problem));
      });
    return () => {
      live = false;
    };
  }, [workspaceId, fail]);

  return { usage, setUsage, roster, setRoster };
}
