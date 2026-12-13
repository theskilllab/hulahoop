/**
 * The card under a reply that created a routine: its name and schedule,
 * Change time going to `updateRoutine` with the time alone, Open routine
 * calling back, and a deleted routine saying so with nothing to press.
 */
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const routineApi = vi.hoisted(() => ({ updateRoutine: vi.fn() }));
vi.mock("../routineApi", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../routineApi")>()),
  ...routineApi,
}));

import type { CreatedRoutine } from "../routineApi";
import LumiRoutineCard from "./LumiRoutineCard";

const garden = (over: Partial<CreatedRoutine> = {}): CreatedRoutine => ({
  id: "r1",
  name: "Garden recap",
  schedule: "Daily at 18:00",
  at: "18:00",
  deleted: false,
  ...over,
});

function renderCard(routine = garden()) {
  const onOpenRoutine = vi.fn();
  const view = render(<LumiRoutineCard routine={routine} onOpenRoutine={onOpenRoutine} />);
  return { ...view, onOpenRoutine };
}

const field = () => screen.getByLabelText("Time of day") as HTMLInputElement;

async function changeTimeTo(value: string) {
  await userEvent.click(screen.getByRole("button", { name: "Change time" }));
  // user-event cannot type into a time field in jsdom; a change event is what the browser sends.
  fireEvent.change(field(), { target: { value } });
}

beforeEach(() => {
  routineApi.updateRoutine.mockReset();
});

describe("the routine card", () => {
  it("shows the name in quotes and the schedule, with Change time and Open routine", () => {
    const { container } = renderCard();
    expect(container.textContent).toContain("“Garden recap”");
    expect(screen.getByText("Daily at 18:00 · posts here")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Change time" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open routine" })).toBeTruthy();
  });

  it("does not repeat the action row's Created a routine", () => {
    const { container } = renderCard();
    expect(container.textContent).not.toMatch(/Created a routine/i);
  });

  it("Change time shows a time field holding the routine's time, with Save and Cancel", async () => {
    renderCard();
    await userEvent.click(screen.getByRole("button", { name: "Change time" }));
    expect(field().type).toBe("time");
    expect(field().value).toBe("18:00");
    expect(screen.getByRole("button", { name: "Save" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change time" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Open routine" })).toBeNull();
  });

  it("Save sends only the new time and shows the schedule the server returned", async () => {
    routineApi.updateRoutine.mockResolvedValue(garden({ schedule: "Daily at 09:30", at: "09:30" }));
    renderCard();
    await changeTimeTo("09:30");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(routineApi.updateRoutine).toHaveBeenCalledTimes(1);
    expect(routineApi.updateRoutine).toHaveBeenCalledWith("r1", { at: "09:30" });
    expect(await screen.findByText("Daily at 09:30 · posts here")).toBeTruthy();
    expect(screen.queryByText("Daily at 18:00 · posts here")).toBeNull();
    expect(screen.queryByLabelText("Time of day")).toBeNull();
    expect(screen.getByRole("button", { name: "Change time" })).toBeTruthy();
  });

  it("shows a refusal under the field and keeps the field", async () => {
    routineApi.updateRoutine.mockRejectedValue(new Error("Only an owner can change this routine"));
    renderCard();
    await changeTimeTo("09:30");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Only an owner can change this routine");
    expect(field()).toBeTruthy();
    expect(screen.getByText("Daily at 18:00 · posts here")).toBeTruthy();
  });

  it("Cancel calls nothing and shows the old schedule", async () => {
    renderCard();
    await changeTimeTo("09:30");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(routineApi.updateRoutine).not.toHaveBeenCalled();
    expect(screen.queryByLabelText("Time of day")).toBeNull();
    expect(screen.getByText("Daily at 18:00 · posts here")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Change time" }));
    expect(field().value).toBe("18:00");
  });

  it("Open routine calls back with the routine's id", async () => {
    const { onOpenRoutine } = renderCard();
    await userEvent.click(screen.getByRole("button", { name: "Open routine" }));
    expect(onOpenRoutine).toHaveBeenCalledWith("r1");
  });

  it("a deleted routine says so and has no buttons", () => {
    const { container } = renderCard(garden({ deleted: true }));
    expect(screen.getByText("That routine was deleted.")).toBeTruthy();
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(container.textContent).not.toContain("posts here");
  });

  it("drops what Save returned once the loaded routine changes elsewhere", async () => {
    routineApi.updateRoutine.mockResolvedValue(garden({ schedule: "Daily at 09:30", at: "09:30" }));
    const { rerender, onOpenRoutine } = renderCard();
    await changeTimeTo("09:30");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Daily at 09:30 · posts here");
    rerender(<LumiRoutineCard routine={garden({ schedule: "Daily at 07:00", at: "07:00" })} onOpenRoutine={onOpenRoutine} />);
    expect(screen.getByText("Daily at 07:00 · posts here")).toBeTruthy();
  });
});
