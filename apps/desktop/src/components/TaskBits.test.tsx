import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ordinal, turnLine, TurnLine } from "./TaskBits";

describe("ordinal", () => {
  it.each([
    [1, "1st"],
    [2, "2nd"],
    [3, "3rd"],
    [4, "4th"],
    [11, "11th"],
    [12, "12th"],
    [13, "13th"],
    [21, "21st"],
    [22, "22nd"],
    [23, "23rd"],
    [111, "111th"],
  ])("%i is %s", (n, word) => {
    expect(ordinal(n)).toBe(word);
  });
});

// Done when 1-3: the line says which turn it is, and the limit only when near.
describe("turnLine", () => {
  it.each([
    [1, 6, "1st turn"],
    [2, 6, "2nd turn"],
    [4, 6, "4th turn"],
    [5, 6, "5th turn of 6"],
    [6, 6, "6th turn of 6"],
    [2, 3, "2nd turn of 3"],
    [1, 3, "1st turn"],
  ])("turn %i of a limit of %i reads %s", (n, limit, text) => {
    expect(turnLine(n, limit)).toBe(text);
  });

  it("leaves the limit out when it is not known", () => {
    expect(turnLine(1, undefined)).toBe("1st turn");
    expect(turnLine(5, null)).toBe("5th turn");
  });
});

describe("TurnLine", () => {
  it("renders nothing without a turn number", () => {
    const { container } = render(
      <TurnLine issue={{ turnNumber: null, turnLimit: 6 }} />,
    );
    expect(container.textContent).toBe("");
  });

  it("renders the turn, and names no agent", () => {
    const { container } = render(
      <TurnLine issue={{ turnNumber: 5, turnLimit: 6 }} />,
    );
    expect(container.textContent).toBe("5th turn of 6");
    expect(container.querySelector(".turn-line")).not.toBeNull();
  });
});
