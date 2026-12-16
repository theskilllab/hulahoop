/** Grouped lists for the phone's Settings: a titled group, rows that are buttons only when they act, and a padded note. */
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Group, GroupNote, GroupRow } from "./GroupList";

describe("Group", () => {
  it("is a section headed by its title, holding its rows", () => {
    render(
      <Group title="Sounds">
        <GroupRow title="Play sounds" />
      </Group>,
    );
    const heading = screen.getByRole("heading", { name: "Sounds" });
    expect(heading.tagName).toBe("H3");
    expect(heading.classList.contains("group-title")).toBe(true);
    const group = heading.closest("section");
    expect(group?.classList.contains("group")).toBe(true);
    expect(within(group!).getByText("Play sounds")).toBeTruthy();
  });
});

describe("GroupRow", () => {
  it("with onClick is a button that calls it, showing its title, sub-line, lead and trail", async () => {
    const onClick = vi.fn();
    render(<GroupRow title="Northwind" sub="Prefix NW" lead={<i data-testid="lead" />} trail={<i data-testid="trail" />} onClick={onClick} />);
    const row = screen.getByRole("button", { name: /Northwind/ });
    expect(row.classList.contains("group-row")).toBe(true);
    expect(row.getAttribute("type")).toBe("button");
    expect(row.querySelector(".group-row-text")?.textContent).toContain("Northwind");
    expect(row.querySelector(".group-row-sub")?.textContent).toBe("Prefix NW");
    expect(row.querySelector(".group-row-lead [data-testid=lead]")).toBeTruthy();
    expect(row.querySelector(".group-row-trail [data-testid=trail]")).toBeTruthy();
    await userEvent.click(row);
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("without onClick is not a button", () => {
    const { container } = render(<GroupRow title="Play sounds" />);
    expect(screen.queryByRole("button")).toBeNull();
    const row = container.querySelector(".group-row");
    expect(row?.tagName).toBe("DIV");
    expect(row?.querySelector(".group-row-sub")).toBeNull();
  });

  it("as a radio carries aria-checked, true when checked and false otherwise", () => {
    render(
      <div role="radiogroup" aria-label="Theme">
        <GroupRow title="Light" role="radio" checked onClick={() => undefined} />
        <GroupRow title="Dark" role="radio" checked={false} onClick={() => undefined} />
      </div>,
    );
    expect(screen.getByRole("radio", { name: /Light/ }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("radio", { name: /Dark/ }).getAttribute("aria-checked")).toBe("false");
  });

  it("without a role carries no aria-checked", () => {
    render(<GroupRow title="Northwind" onClick={() => undefined} />);
    expect(screen.getByRole("button").hasAttribute("aria-checked")).toBe(false);
  });
});

describe("GroupNote", () => {
  it("is a paragraph, an alert when asked", () => {
    const { container } = render(
      <>
        <GroupNote>Connectors and the workflow are on iPad and your Mac.</GroupNote>
        <GroupNote role="alert">It failed</GroupNote>
      </>,
    );
    const notes = container.querySelectorAll("p.group-note");
    expect(notes).toHaveLength(2);
    expect(screen.getByRole("alert").textContent).toBe("It failed");
  });
});
