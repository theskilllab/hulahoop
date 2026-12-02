import { useEffect, useState, type ComponentType, type ReactNode } from "react";

/** A component whose code is loaded on first use, or earlier with `preload`. */
export interface Deferred<P> {
  (props: P): ReactNode;
  /** Starts the load if it has not started; resolves when the component is ready. */
  preload: () => Promise<void>;
}

/**
 * Wraps a dynamically imported component. Unlike `React.lazy`, it renders the
 * real component on the first render once its module has loaded, so a preloaded
 * component never shows a fallback frame and can be queried synchronously.
 * Until then it renders `placeholder`, which should have the real root's shape.
 */
export function deferred<P extends object>(
  load: () => Promise<{ default: ComponentType<P> }>,
  placeholder: (props: P) => ReactNode,
): Deferred<P> {
  let Loaded: ComponentType<P> | null = null;
  let pending: Promise<void> | null = null;

  function preload(): Promise<void> {
    if (Loaded) return Promise.resolve();
    pending ??= load().then(
      (module) => {
        Loaded = module.default;
      },
      (error: unknown) => {
        pending = null;
        throw error;
      },
    );
    return pending;
  }

  function DeferredComponent(props: P): ReactNode {
    const [, setReady] = useState(false);
    const [error, setError] = useState<unknown>(null);

    useEffect(() => {
      if (Loaded) return;
      let mounted = true;
      preload().then(
        () => mounted && setReady(true),
        (failure: unknown) => mounted && setError(() => failure),
      );
      return () => {
        mounted = false;
      };
    }, []);

    if (error) throw error;
    return Loaded ? <Loaded {...props} /> : placeholder(props);
  }

  return Object.assign(DeferredComponent, { preload });
}
