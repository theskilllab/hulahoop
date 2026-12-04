import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  createApiToken: vi.fn(),
  loadApiTokens: vi.fn(),
  revokeApiToken: vi.fn(),
}));

vi.mock("../api", () => api);

import ApiTokens from "./ApiTokens";

beforeEach(() => {
  vi.resetAllMocks();
});

describe("ApiTokens", () => {
  it("creates a token, shows its value once, and revokes it", async () => {
    const listed = { id: "t1", name: "laptop", createdAt: new Date().toISOString() };
    api.loadApiTokens.mockResolvedValueOnce([]).mockResolvedValueOnce([listed]).mockResolvedValue([]);
    api.createApiToken.mockResolvedValue("hat_secret");
    api.revokeApiToken.mockResolvedValue(undefined);
    render(<ApiTokens />);

    await userEvent.type(await screen.findByLabelText("Token name"), "laptop{Enter}");
    expect(api.createApiToken).toHaveBeenCalledWith("laptop");
    expect(await screen.findByText("hat_secret")).toBeTruthy();

    await userEvent.click(await screen.findByRole("button", { name: "Revoke laptop" }));
    expect(api.revokeApiToken).toHaveBeenCalledWith("t1");
    expect(screen.queryByRole("button", { name: "Revoke laptop" })).toBeNull();
  });

  it("shows the server's refusal", async () => {
    api.loadApiTokens.mockResolvedValue([]);
    api.createApiToken.mockRejectedValue(new Error("that token name is too long"));
    render(<ApiTokens />);
    await userEvent.type(await screen.findByLabelText("Token name"), "x{Enter}");
    expect((await screen.findByRole("alert")).textContent).toBe("that token name is too long");
  });

  it("themes the name box as a text input, in a create row under the list with no second heading", async () => {
    api.loadApiTokens.mockResolvedValue([]);
    const { container } = render(<ApiTokens />);
    const input = (await screen.findByLabelText("Token name")) as HTMLInputElement;
    expect(input.type).toBe("text");
    expect(input.getAttribute("type")).toBe("text");
    expect(input.closest("form")?.classList.contains("mem-inv")).toBe(true);
    const labels = Array.from(container.querySelectorAll(".field-label")).map((el) => el.textContent);
    expect(labels).toEqual(["API tokens"]);
  });

  it("says there are no tokens instead of drawing an empty list", async () => {
    api.loadApiTokens.mockResolvedValue([]);
    render(<ApiTokens />);
    expect(await screen.findByText("No tokens yet.")).toBeTruthy();
    expect(screen.queryByRole("list", { name: "API tokens" })).toBeNull();
  });

  it("lists tokens in the member-list look, name over its date, with an icon revoke button", async () => {
    api.loadApiTokens.mockResolvedValue([{ id: "t1", name: "laptop", createdAt: new Date().toISOString() }]);
    render(<ApiTokens />);
    const list = await screen.findByRole("list", { name: "API tokens" });
    expect(list.classList.contains("mem-list")).toBe(true);
    const rows = list.querySelectorAll(":scope > li");
    expect(rows).toHaveLength(1);
    expect(rows[0].classList.contains("mem")).toBe(true);
    expect(rows[0].querySelector(".mem-who .mem-sub")?.textContent).toMatch(/^created /);
    const revoke = screen.getByRole("button", { name: "Revoke laptop" });
    expect(revoke.classList.contains("icon-btn")).toBe(true);
    expect(screen.queryByText("No tokens yet.")).toBeNull();
  });
});
