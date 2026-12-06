import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Repo } from "../api";
import type { EnvironmentChoice, Recording } from "../repoSettings";
import RepoSettings from "./RepoSettings";

vi.mock("../toolFolders", () => ({
  addToolFolder: vi.fn(),
  decideToolFolder: vi.fn(),
  removeToolFolder: vi.fn(),
}));

const environments: EnvironmentChoice[] = [
  { name: "flake", label: "nix flake" },
  { name: "host", label: "host tools" },
];

function byRun(field: string): Recording {
  return {
    field,
    setBy: "run",
    person: null,
    agent: "Developer",
    issueKey: "HUL-12",
    runId: "run-1",
    setAt: "2026-12-04T12:00:00Z",
  };
}

const recorded: Repo = {
  id: "r1",
  name: "api",
  remoteUrl: "https://github.com/acme/api.git",
  vcs: "jj",
  baseBookmark: "main",
  contractVersion: "1",
  fetchedAt: null,
  description: null,
  environment: "flake",
  setupCommand: "npm ci\nnpm run build",
  formatCommand: "",
  recordings: [byRun("environment"), byRun("setup"), byRun("format")],
  onboardedAt: "2026-12-04T12:00:00Z",
  onboarding: { issueId: "i40", issueKey: "HUL-40", status: "done" },
};

const unrecorded: Repo = {
  ...recorded,
  environment: null,
  setupCommand: "",
  formatCommand: "",
  recordings: [],
};

function draftOf(repo: Repo) {
  return {
    environment: repo.environment,
    setupCommand: repo.setupCommand,
    formatCommand: repo.formatCommand,
  };
}

function show(repo: Repo, editing = false, onChange = vi.fn()) {
  return render(
    <RepoSettings
      repo={repo}
      draft={draftOf(repo)}
      environments={environments}
      editing={editing}
      onChange={onChange}
    />,
  );
}

/** Elements whose whole text is exactly `text`, line breaks included. */
function exactly(text: string) {
  return screen.queryAllByText((_, element) => element?.textContent === text);
}

describe("RepoSettings, onboarding", () => {
  it("says the repository is being onboarded, and in which task", () => {
    show({
      ...unrecorded,
      onboardedAt: null,
      onboarding: { issueId: "i40", issueKey: "HUL-40", status: "in_progress" },
    });
    expect(
      screen.getByText(
        "Being onboarded in HUL-40; tasks here start when it is done.",
      ),
    ).toBeTruthy();
  });

  it("says it waits for its first fetch while there is no onboarding task", () => {
    show({ ...unrecorded, onboardedAt: null, onboarding: null });
    expect(screen.getByText("Waiting for its first fetch.")).toBeTruthy();
    expect(screen.queryByText(/Being onboarded/)).toBeNull();
  });

  it("says nothing about onboarding once the repository is onboarded", () => {
    show(recorded);
    expect(screen.queryByText(/Being onboarded/)).toBeNull();
    expect(screen.queryByText(/Waiting for its first fetch/)).toBeNull();
  });
});

describe("RepoSettings, closed", () => {
  it("shows what a run recorded, and who recorded it", () => {
    show(recorded);
    expect(screen.getByText("nix flake")).toBeTruthy();
    expect(exactly("npm ci\nnpm run build").length).toBeGreaterThan(0);
    expect(screen.getByText("none")).toBeTruthy();
    expect(screen.getAllByText(/Recorded by Developer in HUL-12/)).toHaveLength(
      3,
    );
  });

  it("says a field is not recorded yet when nothing recorded it", () => {
    show(unrecorded);
    expect(screen.getAllByText(/Not recorded yet/)).toHaveLength(3);
    expect(screen.queryByText("none")).toBeNull();
  });

  it("shows the raw name of an environment the server no longer lists", () => {
    show({ ...recorded, environment: "docker" });
    expect(screen.getByText("docker")).toBeTruthy();
  });

  it("names the environment, setup and format, and no test command", () => {
    const { container } = show(recorded);
    const labels = Array.from(container.querySelectorAll("dt")).map(
      (term) => term.textContent ?? "",
    );
    expect(labels).toEqual(["Environment", "Setup", "Format"]);
    expect(container.textContent).not.toMatch(/test/i);
  });
});

describe("RepoSettings, open", () => {
  it("edits both commands in labelled text areas", () => {
    const onChange = vi.fn();
    show(recorded, true, onChange);
    const setup = screen.getByLabelText("Setup command") as HTMLTextAreaElement;
    const format = screen.getByLabelText(
      "Format command",
    ) as HTMLTextAreaElement;
    expect(setup.tagName).toBe("TEXTAREA");
    expect(setup.value).toBe("npm ci\nnpm run build");
    expect(format.value).toBe("");
    expect(
      screen.getAllByText("Leave empty for none. One step per line.").length,
    ).toBeGreaterThan(0);

    fireEvent.change(setup, { target: { value: "npm ci" } });
    expect(onChange).toHaveBeenCalledWith(
      expect.objectContaining({ setupCommand: "npm ci" }),
    );
  });

  it("shows no test command while editing either", () => {
    const { container } = show(recorded, true);
    expect(screen.queryByLabelText(/test/i)).toBeNull();
    expect(container.textContent).not.toMatch(/test/i);
  });
});

describe("RepoSettings, tool folders and cache variables", () => {
  const choices: EnvironmentChoice[] = [
    { name: "flake", label: "nix flake", recordsTools: false },
    { name: "host", label: "host tools", recordsTools: true },
  ];
  const asked = {
    id: "f1",
    path: "/home/reza/.local/share/mise/installs/go/1.23",
    onPath: ["bin"],
    why: "the setup command runs go",
    state: "pending",
    askedBy: "Developer",
    issueKey: "HUL-12",
    decidedBy: null,
    createdAt: "2026-12-05T12:00:00Z",
    decidedAt: null,
  };
  const host: Repo = {
    ...recorded,
    environment: "host",
    cacheVariables: "GOMODCACHE",
    toolFolders: [asked],
  };
  const flake: Repo = { ...host, environment: "flake" };

  function showWith(repo: Repo, editing: boolean, onChange = vi.fn()) {
    const draft = { ...draftOf(repo), cacheVariables: repo.cacheVariables };
    return render(
      <RepoSettings
        repo={repo}
        draft={draft}
        environments={choices}
        editing={editing}
        onChange={onChange}
      />,
    );
  }

  it("shows a host repository's tool folders, closed and open", () => {
    const { unmount } = showWith(host, false);
    expect(screen.getByText(asked.path)).toBeTruthy();
    expect(screen.getByText("Waiting for approval")).toBeTruthy();
    unmount();
    showWith(host, true);
    expect(screen.getByText(asked.path)).toBeTruthy();
  });

  it("edits a host repository's cache variables, one name per line", () => {
    const onChange = vi.fn();
    showWith(host, true, onChange);
    const field = screen.getByLabelText(
      "Cache variables",
    ) as HTMLTextAreaElement;
    expect(field.tagName).toBe("TEXTAREA");
    expect(field.value).toBe("GOMODCACHE");
    expect(
      screen.getByText(
        /One name per line\. Each points at a folder of its own in this repository's cache\./,
      ),
    ).toBeTruthy();
    fireEvent.change(field, {
      target: { value: "GOMODCACHE\nGRADLE_USER_HOME" },
    });
    expect(onChange).toHaveBeenCalledWith(
      expect.objectContaining({
        cacheVariables: "GOMODCACHE\nGRADLE_USER_HOME",
      }),
    );
  });

  it("shows nothing of either for an environment that records no tools", () => {
    const { unmount } = showWith(flake, false);
    expect(screen.queryByText(asked.path)).toBeNull();
    expect(screen.queryByText("Waiting for approval")).toBeNull();
    unmount();
    showWith(flake, true);
    expect(screen.queryByText(asked.path)).toBeNull();
    expect(screen.queryByLabelText("Cache variables")).toBeNull();
  });
});
