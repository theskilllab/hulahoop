import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import css from "../styles.css?raw";
import { atPhoneWidth, resetWidth } from "../test/device";
import Select, { MultiSelect, type SelectOption } from "./Select";

// Contract for the shared searchable dropdown: `<Select label value options onChange />`.
// The trigger is a button with aria-haspopup="listbox"; the popover is `.sel-pop`
// with role="listbox" and role="option" rows. No native <select> menu is used.

const few: SelectOption[] = [
  { value: "plan", label: "Plan" },
  { value: "spec", label: "Spec" },
  { value: "report", label: "Report", disabled: true },
];
const many: SelectOption[] = [
  { value: "a", label: "Alpha", group: "Tasks" },
  { value: "b", label: "Bravo", group: "Tasks" },
  { value: "c", label: "Charlie", group: "Milestones" },
  { value: "d", label: "Delta", group: "Milestones" },
  { value: "e", label: "Echo", group: "Milestones" },
];

function setup(options: SelectOption[], value = options[0].value, searchable?: boolean) {
  const onChange = vi.fn();
  const view = render(<Select label="Type" value={value} options={options} onChange={onChange} searchable={searchable} />);
  const trigger = screen.getByRole("button", { name: /Type/ });
  return { onChange, trigger, view };
}

describe("Select", () => {
  it("renders no native select and starts closed", () => {
    const { view } = setup(few);
    expect(view.container.querySelector("select")).toBeNull();
    expect(document.querySelector(".sel-pop")).toBeNull();
  });

  it("opens on click, Space, Enter and the arrow keys", async () => {
    const { trigger } = setup(few);
    await userEvent.click(trigger);
    expect(document.querySelector(".sel-pop")).toBeTruthy();
    await userEvent.keyboard("{Escape}");
    for (const key of [" ", "{Enter}", "{ArrowDown}", "{ArrowUp}"]) {
      trigger.focus();
      await userEvent.keyboard(key);
      expect(document.querySelector(".sel-pop"), key).toBeTruthy();
      await userEvent.keyboard("{Escape}");
      expect(document.querySelector(".sel-pop"), key).toBeNull();
    }
  });

  it("marks the current choice and shows disabled options at reduced opacity", async () => {
    const { trigger } = setup(few, "spec");
    await userEvent.click(trigger);
    const current = screen.getByRole("option", { name: /Spec/ });
    expect(current.getAttribute("aria-selected")).toBe("true");
    expect(current.querySelector("svg")).toBeTruthy();
    expect(screen.getByRole("option", { name: /Report/ }).getAttribute("aria-disabled")).toBe("true");
  });

  it("moves with the arrows, chooses with Enter and returns focus", async () => {
    const { trigger, onChange } = setup(few);
    await userEvent.click(trigger);
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onChange).toHaveBeenCalledWith("spec");
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("does not choose a disabled option", async () => {
    const { trigger, onChange } = setup(few);
    await userEvent.click(trigger);
    await userEvent.click(screen.getByRole("option", { name: /Report/ }));
    expect(onChange).not.toHaveBeenCalled();
  });

  it("Escape closes and returns focus; Tab closes", async () => {
    const { trigger } = setup(few);
    await userEvent.click(trigger);
    await userEvent.keyboard("{Escape}");
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    await userEvent.click(trigger);
    await userEvent.keyboard("{Tab}");
    expect(document.querySelector(".sel-pop")).toBeNull();
  });

  it("closes on an outside click", async () => {
    const { trigger } = setup(few);
    await userEvent.click(trigger);
    fireEvent.mouseDown(document.body);
    expect(document.querySelector(".sel-pop")).toBeNull();
  });

  it("without search, typing a letter jumps to the next option starting with it", async () => {
    const { trigger, onChange } = setup(few);
    await userEvent.click(trigger);
    expect(screen.queryByPlaceholderText("Search…")).toBeNull();
    await userEvent.keyboard("s{Enter}");
    expect(onChange).toHaveBeenCalledWith("spec");
  });

  it("with more than 4 options shows group headings and, when asked, a search that filters", async () => {
    const { trigger, onChange } = setup(many, "a", true);
    await userEvent.click(trigger);
    const pop = document.querySelector(".sel-pop") as HTMLElement;
    expect(within(pop).getByText("Tasks")).toBeTruthy();
    expect(within(pop).getByText("Milestones")).toBeTruthy();
    const search = screen.getByPlaceholderText("Search…");
    await userEvent.type(search, "cha");
    expect(screen.getAllByRole("option")).toHaveLength(1);
    await userEvent.keyboard("{Enter}");
    expect(onChange).toHaveBeenCalledWith("c");
  });

  it("says No matches when the search finds nothing", async () => {
    const { trigger } = setup(many, "a", true);
    await userEvent.click(trigger);
    await userEvent.type(screen.getByPlaceholderText("Search…"), "zzz");
    expect(screen.queryAllByRole("option")).toHaveLength(0);
    expect(screen.getByText("No matches")).toBeTruthy();
  });

  it("shows no search row unless asked, whatever the number of options", async () => {
    for (const options of [many.slice(0, 4), many]) {
      const { trigger, view } = setup(options);
      await userEvent.click(trigger);
      expect(document.querySelector(".sel-pop"), `${options.length} options`).not.toBeNull();
      expect(screen.queryByPlaceholderText("Search…"), `${options.length} options`).toBeNull();
      view.unmount();
    }
  });

  it("a long list without search still jumps by typing a letter", async () => {
    const { trigger, onChange } = setup(many);
    await userEvent.click(trigger);
    await userEvent.keyboard("d{Enter}");
    expect(onChange).toHaveBeenCalledWith("d");
  });
});

describe("Select extensions", () => {
  it("renders an option's detail text", async () => {
    const options: SelectOption[] = [
      { value: "a", label: "Alpha", detail: "$3 / $15" },
      { value: "b", label: "Bravo", disabled: true, detail: "not connected" },
    ];
    setup(options);
    await userEvent.click(screen.getByRole("button", { name: /Type/ }));
    expect(document.querySelector(".sel-pop .sp-detail")?.textContent).toBe("$3 / $15");
    expect(screen.getByText("not connected")).toBeTruthy();
  });

  it("a disabled Select does not open and accepts an id", async () => {
    render(<Select label="Type" id="t1" title="No moves" disabled value="a" options={few} onChange={vi.fn()} />);
    const trigger = screen.getByRole("button", { name: /Type/ }) as HTMLButtonElement;
    expect(trigger.id).toBe("t1");
    expect(trigger.getAttribute("title")).toBe("No moves");
    expect(trigger.disabled).toBe(true);
    await userEvent.click(trigger);
    expect(document.querySelector(".sel-pop")).toBeNull();
  });

  it("a printable key in a non-searchable popover is consumed so global shortcuts do not fire", async () => {
    const { trigger } = setup(few);
    await userEvent.click(trigger);
    const pop = document.querySelector(".sel-pop") as HTMLElement;
    expect(fireEvent.keyDown(pop, { key: "c" })).toBe(false);
  });

  it("search matches the group name", async () => {
    const { trigger } = setup(many, "a", true);
    await userEvent.click(trigger);
    await userEvent.type(screen.getByPlaceholderText("Search…"), "milestones");
    expect(screen.getAllByRole("option")).toHaveLength(3);
  });
});

/** The declarations of every rule whose selector list is exactly `selector`. */
function rulesFor(selector: string): string[] {
  const found: string[] = [];
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const match of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (match[1].trim() === selector) found.push(match[2]);
  }
  return found;
}

describe("Select shape", () => {
  it("the shared dropdown has --r-sm corners in its base rule, not only on Cost control", () => {
    const base = rulesFor(".sel-btn");
    expect(base.length).toBeGreaterThan(0);
    expect(base.some((body) => /border-radius:\s*var\(--r-sm\)/.test(body))).toBe(true);
    // Equal specificity: the rounded rule must come after the one that makes `.pill` a pill.
    const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
    const rounded = [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(
      (match) => match[1].trim() === ".sel-btn" && /border-radius:\s*var\(--r-sm\)/.test(match[2]),
    );
    const pill = [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(
      (match) => /(^|,)\s*\.pill\s*(,|$)/.test(match[1].trim()) && /border-radius/.test(match[2]),
    );
    expect(rounded.length && pill.length).toBeTruthy();
    expect(rounded[rounded.length - 1].index!).toBeGreaterThan(pill[pill.length - 1].index!);
  });

  it("no rule makes the dropdown a pill", () => {
    const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
    for (const match of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      if (!/\.sel-btn\b/.test(match[1])) continue;
      expect(match[2], match[1].trim()).not.toMatch(/border-radius:\s*(999|9999|50%|var\(--r-pill\)|var\(--r-full\))/);
    }
  });

  it("a page header's override carries no radius of its own, and Cost control has none", () => {
    const header = rulesFor(".page-tools .sel-btn");
    expect(header.length).toBe(1);
    expect(header[0]).not.toMatch(/border-radius/);
    expect(rulesFor(".cost-control .page-tools .sel-btn")).toEqual([]);
  });
});

// Contract for the multi-select form: `<MultiSelect label values options onChange allLabel noun />`.
// [] means everything; the first row is `allLabel`; toggling keeps the popover open.

const projectOptions: SelectOption[] = [
  { value: "none", label: "No project" },
  { value: "p1", label: "HUL · Hulahoop" },
  { value: "p2", label: "BAL · Balance" },
];

function setupMulti(values: string[], options = projectOptions) {
  const onChange = vi.fn();
  const view = render(
    <MultiSelect label="Project" allLabel="All projects" noun="projects" values={values} options={options} onChange={onChange} />,
  );
  const trigger = screen.getByRole("button", { name: "Project" });
  return { onChange, trigger, view };
}

describe("MultiSelect", () => {
  it("uses the same trigger as Select", () => {
    const { trigger } = setupMulti([]);
    expect(trigger.getAttribute("aria-haspopup")).toBe("listbox");
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(trigger.classList.contains("sel-btn")).toBe(true);
    expect(trigger.closest(".sel")).not.toBeNull();
  });

  it("names the selection on the trigger: all, the one label, or a count", () => {
    const none = setupMulti([]);
    expect(none.trigger.textContent).toContain("All projects");
    none.view.unmount();
    const one = setupMulti(["p2"]);
    expect(one.trigger.textContent).toContain("BAL · Balance");
    one.view.unmount();
    const two = setupMulti(["p1", "none"]);
    expect(two.trigger.textContent).toContain("2 projects");
  });

  it("opens a multiselectable listbox with a search row, even for a short list", async () => {
    const { trigger } = setupMulti([]);
    await userEvent.click(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("listbox", { name: "Project" }).getAttribute("aria-multiselectable")).toBe("true");
    expect(screen.getByRole("textbox", { name: "Search Project" })).toBeTruthy();
  });

  it("lists All first, selected when nothing is chosen", async () => {
    const { trigger } = setupMulti([]);
    await userEvent.click(trigger);
    const rows = screen.getAllByRole("option");
    expect(rows[0].textContent).toContain("All projects");
    expect(rows[0].getAttribute("aria-selected")).toBe("true");
    expect(rows.slice(1).map((row) => row.getAttribute("aria-selected"))).toEqual(["false", "false", "false"]);
  });

  it("marks every chosen row with aria-selected and a check", async () => {
    const { trigger } = setupMulti(["none", "p2"]);
    await userEvent.click(trigger);
    expect(screen.getByRole("option", { name: /All projects/ }).getAttribute("aria-selected")).toBe("false");
    for (const name of [/No project/, /BAL · Balance/]) {
      const row = screen.getByRole("option", { name });
      expect(row.getAttribute("aria-selected")).toBe("true");
      expect(row.querySelector("svg")).toBeTruthy();
    }
    expect(screen.getByRole("option", { name: /HUL · Hulahoop/ }).getAttribute("aria-selected")).toBe("false");
  });

  it("toggling a row adds it, in option order, and keeps the popover open", async () => {
    const { trigger, onChange } = setupMulti(["p2"]);
    await userEvent.click(trigger);
    await userEvent.click(screen.getByRole("option", { name: /HUL · Hulahoop/ }));
    expect(onChange).toHaveBeenLastCalledWith(["p1", "p2"]);
    expect(document.querySelector(".sel-pop")).not.toBeNull();
  });

  it("toggling a chosen row removes it", async () => {
    const { trigger, onChange } = setupMulti(["p1", "p2"]);
    await userEvent.click(trigger);
    await userEvent.click(screen.getByRole("option", { name: /HUL · Hulahoop/ }));
    expect(onChange).toHaveBeenLastCalledWith(["p2"]);
    expect(document.querySelector(".sel-pop")).not.toBeNull();
  });

  it("the All row clears the selection", async () => {
    const { trigger, onChange } = setupMulti(["p1", "none"]);
    await userEvent.click(trigger);
    await userEvent.click(screen.getByRole("option", { name: /All projects/ }));
    expect(onChange).toHaveBeenLastCalledWith([]);
  });

  it("the search hides the All row and filters; Enter toggles the active row and keeps the query", async () => {
    const { trigger, onChange } = setupMulti([]);
    await userEvent.click(trigger);
    const search = screen.getByRole("textbox", { name: "Search Project" });
    await userEvent.type(search, "bal");
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(screen.queryByRole("option", { name: /All projects/ })).toBeNull();
    await userEvent.keyboard("{Enter}");
    expect(onChange).toHaveBeenLastCalledWith(["p2"]);
    expect(document.querySelector(".sel-pop")).not.toBeNull();
    expect((screen.getByRole("textbox", { name: "Search Project" }) as HTMLInputElement).value).toBe("bal");
  });

  it("Escape closes and returns focus; an outside click closes", async () => {
    const { trigger } = setupMulti([]);
    await userEvent.click(trigger);
    await userEvent.keyboard("{Escape}");
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    await userEvent.click(trigger);
    fireEvent.mouseDown(document.body);
    expect(document.querySelector(".sel-pop")).toBeNull();
  });
});

// Contract: the plan's `Select` on a phone — the list opens as a sheet from the
// bottom over a scrim, with no inline position (it would beat the sheet's), and
// still chooses and closes as it does on the Mac.
describe("Select on a phone", () => {
  afterEach(() => resetWidth());

  it("opens as a sheet over a scrim, with no inline left or top", async () => {
    atPhoneWidth();
    const { trigger } = setup(few);
    await userEvent.click(trigger);
    const pop = document.querySelector<HTMLElement>(".sel-pop");
    expect(pop?.classList.contains("sheet")).toBe(true);
    expect(pop?.style.left).toBe("");
    expect(pop?.style.top).toBe("");
    expect(document.querySelector(".sel-scrim")).toBeTruthy();
  });

  it("still calls onChange with the chosen option and closes", async () => {
    atPhoneWidth();
    const { trigger, onChange } = setup(few);
    await userEvent.click(trigger);
    await userEvent.click(screen.getByRole("option", { name: /Spec/ }));
    expect(onChange).toHaveBeenCalledWith("spec");
    expect(document.querySelector(".sel-pop")).toBeNull();
  });

  it("closes when the scrim is pressed", async () => {
    atPhoneWidth();
    const { trigger, onChange } = setup(few);
    await userEvent.click(trigger);
    fireEvent.mouseDown(document.querySelector(".sel-scrim")!);
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(document.querySelector(".sel-scrim")).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("is positioned beside its trigger, with no sheet or scrim, at the Mac width", async () => {
    const { trigger } = setup(few);
    await userEvent.click(trigger);
    const pop = document.querySelector<HTMLElement>(".sel-pop");
    expect(pop?.classList.contains("sheet")).toBe(false);
    expect(pop?.style.left).not.toBe("");
    expect(document.querySelector(".sel-scrim")).toBeNull();
  });

  it("styles the sheet fixed to the bottom, at most 70dvh tall, clear of the safe area", () => {
    const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
    const bodies = [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
      .filter((match) => match[1].split(",").some((selector) => /\.sel-pop\.sheet\s*$/.test(selector.trim())))
      .map((match) => match[2])
      .join(";");
    expect(bodies).toMatch(/position:\s*fixed/);
    expect(bodies).toMatch(/bottom:\s*0/);
    expect(bodies).toMatch(/max-height:\s*70dvh/);
    expect(bodies).toMatch(/padding-bottom:\s*var\(--safe-bottom\)/);
  });
});
