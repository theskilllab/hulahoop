import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  createInvite: vi.fn(),
  loadMe: vi.fn(),
  loadMembers: vi.fn(),
  loadRegistration: vi.fn(),
  removeMember: vi.fn(),
  setMemberRole: vi.fn(),
  setRegistration: vi.fn(),
}));

vi.mock("../api", () => api);

import Members from "./Members";

const ada = { userId: "u1", name: "Ada", email: "ada@example.com", role: "owner" };
const grace = { userId: "u2", name: "Grace", email: "grace@example.com", role: "member" };

beforeEach(() => {
  vi.resetAllMocks();
  api.loadMembers.mockResolvedValue([ada, grace]);
  api.loadRegistration.mockResolvedValue("closed");
});

describe("Members", () => {
  it("lets an owner change registration, roles and invite someone", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    api.setRegistration.mockResolvedValue(undefined);
    api.setMemberRole.mockResolvedValue(undefined);
    api.createInvite.mockResolvedValue("hinv_secret");
    render(<Members workspaceId="w1" />);

    await userEvent.click(await screen.findByRole("radio", { name: /Open/ }));
    expect(api.setRegistration).toHaveBeenCalledWith("open");

    await userEvent.selectOptions(await screen.findByLabelText("Role of Grace"), "owner");
    expect(api.setMemberRole).toHaveBeenCalledWith("w1", "u2", "owner");

    await userEvent.click(screen.getByRole("button", { name: "Create invite" }));
    expect(api.createInvite).toHaveBeenCalledWith("member");
    expect(await screen.findByText("hinv_secret")).toBeTruthy();
  });

  it("shows a member the list read-only, with registration locked", async () => {
    api.loadMe.mockResolvedValue({ ...grace, id: "u2" });
    render(<Members workspaceId="w1" />);

    expect(await screen.findByText("Only an owner can change this.")).toBeTruthy();
    expect((screen.getByRole("radio", { name: /Open/ }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.queryByLabelText("Role of Grace")).toBeNull();
    expect(screen.queryByRole("button", { name: "Create invite" })).toBeNull();
  });

  it("shows why the server refused a change", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    api.removeMember.mockRejectedValue(new Error("a workspace needs at least one owner"));
    render(<Members workspaceId="w1" />);
    await userEvent.click(await screen.findByRole("button", { name: "Remove Ada" }));
    expect((await screen.findByRole("alert")).textContent).toBe("a workspace needs at least one owner");
  });
});

describe("Members list, as the prototype draws it", () => {
  it("heads the list with a Members label and a count", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    render(<Members workspaceId="w1" />);
    const list = await screen.findByRole("list", { name: "Members" });
    expect(list.classList.contains("mem-list")).toBe(true);
    expect(await screen.findByText("2 members")).toBeTruthy();
  });

  it("counts one member in the singular", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    api.loadMembers.mockResolvedValue([ada]);
    render(<Members workspaceId="w1" />);
    expect(await screen.findByText("1 member")).toBeTruthy();
  });

  it("draws each row with an avatar, the name, (you) on your own row, and the email", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    render(<Members workspaceId="w1" />);
    const list = await screen.findByRole("list", { name: "Members" });
    await screen.findByLabelText("Role of Grace");
    const rows = Array.from(list.querySelectorAll("li"));
    expect(rows).toHaveLength(2);
    for (const row of rows) expect(row.classList.contains("mem")).toBe(true);
    expect(rows.map((row) => row.querySelector(".av")?.textContent)).toEqual(["A", "G"]);
    expect(rows[0].textContent).toMatch(/Ada\s*\(you\)/);
    expect(rows[1].textContent).not.toMatch(/\(you\)/);
    expect(rows[0].textContent).toContain("ada@example.com");
  });

  it("leaves out the email line when there is none", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    api.loadMembers.mockResolvedValue([ada, { ...grace, email: null }]);
    render(<Members workspaceId="w1" />);
    await screen.findByLabelText("Role of Grace");
    expect(screen.queryByText("no email")).toBeNull();
  });

  it("gives an owner a role select and a × remove button on each row", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    render(<Members workspaceId="w1" />);
    const select = await screen.findByLabelText("Role of Grace");
    expect(select.classList.contains("mem-role")).toBe(true);
    const remove = screen.getByRole("button", { name: "Remove Grace" });
    expect(remove.classList.contains("icon-btn")).toBe(true);
    expect(remove.getAttribute("title")).toBe("Remove");
    expect(remove.textContent).not.toMatch(/Remove/);
  });

  it("shows a member each role as text, with no select", async () => {
    api.loadMe.mockResolvedValue({ ...grace, id: "u2" });
    render(<Members workspaceId="w1" />);
    const list = await screen.findByRole("list", { name: "Members" });
    await screen.findByText("Only an owner can change this.");
    const rows = Array.from(list.querySelectorAll("li"));
    expect(list.querySelector("select")).toBeNull();
    expect(rows[0].querySelector(".mem-ro")?.textContent).toBe("Owner");
    expect(rows[1].querySelector(".mem-ro")?.textContent).toBe("Member");
  });

  it("renders the member list before Registration", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    render(<Members workspaceId="w1" />);
    const list = await screen.findByRole("list", { name: "Members" });
    const registration = screen.getByRole("radiogroup", { name: "Registration" });
    expect(Boolean(list.compareDocumentPosition(registration) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
  });

  it("puts each registration choice's title and description together in a .stack inside its .run-opt", async () => {
    api.loadMe.mockResolvedValue({ ...ada, id: "u1" });
    render(<Members workspaceId="w1" />);
    const group = await screen.findByRole("radiogroup", { name: "Registration" });
    const options = group.querySelectorAll(".run-opt");
    expect(options.length).toBeGreaterThan(0);
    for (const option of Array.from(options)) {
      const title = option.querySelector("strong");
      expect(title).not.toBeNull();
      const stack = title!.parentElement!;
      expect(stack.classList.contains("stack")).toBe(true);
      expect(stack.children).toHaveLength(2);
      expect(stack.children[1].textContent).not.toBe("");
    }
  });
});
