import { act, render, screen } from "@testing-library/react";
import { Component, useEffect, type ComponentType, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

import { deferred } from "./deferred";

// Contract for `deferred(load, placeholder)`: a component whose code loads on
// first use or on `preload()`, renders synchronously once loaded, loads once,
// and lets a failed load reach the error boundary and be retried.

type Props = { name: string };

function Greeting({ name }: Props) {
  return <p data-testid="real">Hello {name}</p>;
}

function placeholder(props: Props) {
  return <div data-testid="placeholder" data-name={props.name} />;
}

/** A promise the test settles by hand. */
function gate<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function loaded(component: ComponentType<Props> = Greeting) {
  return Promise.resolve({ default: component });
}

class Catch extends Component<{ children: ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  render() {
    if (this.state.error) return <p data-testid="caught">{this.state.error.message}</p>;
    return this.props.children;
  }
}

describe("deferred", () => {
  it("shows the placeholder first, then the component with the props passed through", async () => {
    const pending = gate<{ default: ComponentType<Props> }>();
    const Lazy = deferred<Props>(() => pending.promise, placeholder);

    render(<Lazy name="Ada" />);
    expect(screen.getByTestId("placeholder").dataset.name).toBe("Ada");
    expect(screen.queryByTestId("real")).toBeNull();

    await act(async () => pending.resolve({ default: Greeting }));

    expect(screen.getByTestId("real").textContent).toBe("Hello Ada");
    expect(screen.queryByTestId("placeholder")).toBeNull();
  });

  it("renders the component on the first render once preloaded", async () => {
    const Lazy = deferred<Props>(() => loaded(), placeholder);
    await Lazy.preload();

    render(<Lazy name="Grace" />);

    expect(screen.getByTestId("real").textContent).toBe("Hello Grace");
    expect(screen.queryByTestId("placeholder")).toBeNull();
  });

  it("calls load once for two mounts and a preload", async () => {
    const load = vi.fn(() => loaded());
    const Lazy = deferred<Props>(load, placeholder);

    render(
      <>
        <Lazy name="a" />
        <Lazy name="b" />
      </>,
    );
    await act(() => Lazy.preload());
    await Lazy.preload();

    expect(load).toHaveBeenCalledTimes(1);
    expect(screen.getAllByTestId("real")).toHaveLength(2);
  });

  it("mounts the loaded component once and keeps it across rerenders", async () => {
    const mounts = vi.fn();
    function Counted(props: Props) {
      useEffect(() => mounts(), []);
      return <Greeting {...props} />;
    }
    const pending = gate<{ default: ComponentType<Props> }>();
    const Lazy = deferred<Props>(() => pending.promise, placeholder);

    const view = render(<Lazy name="one" />);
    await act(async () => pending.resolve({ default: Counted }));
    view.rerender(<Lazy name="two" />);
    await act(() => Lazy.preload());

    expect(screen.getByTestId("real").textContent).toBe("Hello two");
    expect(mounts).toHaveBeenCalledTimes(1);
  });

  it("ignores a load that finishes after the component unmounted", async () => {
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    const pending = gate<{ default: ComponentType<Props> }>();
    const Lazy = deferred<Props>(() => pending.promise, placeholder);

    const view = render(<Lazy name="gone" />);
    view.unmount();
    await act(async () => pending.resolve({ default: Greeting }));

    expect(errors).not.toHaveBeenCalled();
    render(<Lazy name="back" />);
    expect(screen.getByTestId("real").textContent).toBe("Hello back");
  });

  it("passes a rejected load to the caller of preload and tries again on the next call", async () => {
    const load = vi
      .fn<() => Promise<{ default: ComponentType<Props> }>>()
      .mockRejectedValueOnce(new Error("chunk missing"))
      .mockImplementation(() => loaded());
    const Lazy = deferred<Props>(load, placeholder);

    await expect(Lazy.preload()).rejects.toThrow("chunk missing");
    await Lazy.preload();

    expect(load).toHaveBeenCalledTimes(2);
    render(<Lazy name="retry" />);
    expect(screen.getByTestId("real").textContent).toBe("Hello retry");
  });

  it("throws a failed load to the error boundary, and a second mount loads again", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const load = vi
      .fn<() => Promise<{ default: ComponentType<Props> }>>()
      .mockRejectedValueOnce(new Error("chunk missing"))
      .mockImplementation(() => loaded());
    const Lazy = deferred<Props>(load, placeholder);

    const first = render(
      <Catch>
        <Lazy name="x" />
      </Catch>,
    );
    await act(async () => {});
    expect(screen.getByTestId("caught").textContent).toBe("chunk missing");
    first.unmount();

    render(
      <Catch>
        <Lazy name="y" />
      </Catch>,
    );
    await act(async () => {});

    expect(load).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId("real").textContent).toBe("Hello y");
  });
});
