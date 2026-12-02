import { cleanup } from "@testing-library/react";
import { afterEach, beforeAll } from "vitest";
import { preloadProse } from "../components/prose";

// Without vitest globals, Testing Library cannot register its own cleanup.
afterEach(() => cleanup());

// Tests query editors synchronously, as they did when the editor was in the main
// bundle, so the deferred prose components are loaded before any test renders.
beforeAll(() => preloadProse());
