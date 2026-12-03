import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createStore } from "zustand/vanilla";
import { Visibility } from "./state/types";

const { pressedMock, unsubscribeMock, setFrameMock, isValidFrameMock } = vi.hoisted(() => {
  const unsubscribe = vi.fn();
  return {
    unsubscribeMock: unsubscribe,
    pressedMock: vi.fn(() => Promise.resolve({ unsubscribe })),
    setFrameMock: vi.fn(() => Promise.resolve({ isClipped: false, isAbove: false })),
    isValidFrameMock: vi.fn(() => Promise.resolve({ isClipped: false, isAbove: false })),
  };
});

type MockState = {
  generatorStates: { loading: boolean }[];
  figState: { buffer: string; cwd: string; shellContext: undefined };
  parsedInput: undefined;
  parsing: boolean;
  suggestions: { name: string; type: "subcommand"; description: string }[];
  selectedIndex: number;
  visibleState: Visibility;
  parserResult: { searchTerm: string; currentArg: null };
  settings: Record<string, unknown>;
  fuzzySearchEnabled: boolean;
  insertTextForItem: ReturnType<typeof vi.fn>;
};

const mockStore = createStore<MockState>(() => ({
  generatorStates: [],
  figState: { buffer: "git ", cwd: "/tmp", shellContext: undefined },
  parsedInput: undefined,
  parsing: false,
  suggestions: [{ name: "status", type: "subcommand", description: "Show working tree" }],
  selectedIndex: 0,
  visibleState: Visibility.VISIBLE,
  parserResult: { searchTerm: "", currentArg: null },
  settings: {},
  fuzzySearchEnabled: false,
  insertTextForItem: vi.fn(),
}));

vi.mock("@fig/api-bindings", () => ({
  Keybindings: { pressed: pressedMock },
  WindowPosition: { setFrame: setFrameMock, isValidFrame: isValidFrameMock },
  Settings: { set: vi.fn(() => Promise.resolve()) },
  Shell: { insert: vi.fn(() => Promise.resolve()) },
  Themes: { get: vi.fn(() => Promise.resolve({})) },
}));

vi.mock("./fig/runtime", () => ({
  get autocompleteStore() {
    return mockStore;
  },
}));

vi.mock("./state", async () => {
  const { useStore } = await import("zustand");
  return {
    useAutocompleteStore: <T,>(selector: (state: MockState) => T) => useStore(mockStore, selector),
    Visibility,
  };
});

import App from "./App";

describe("App", () => {
  afterEach(() => {
    vi.clearAllMocks();
    vi.unstubAllGlobals();
  });

  it("keeps keypress subscription stable across renders and renders suggestions while generators load", async () => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        disconnect() {}
      },
    );
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: () => ({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }),
    });
    window.fig = { constants: { newUriFormat: true } } as typeof window.fig;

    const host = document.createElement("div");
    document.body.append(host);
    const root = createRoot(host);

    try {
      await act(async () => root.render(<App />));
      expect(pressedMock).toHaveBeenCalledTimes(1);
      expect(unsubscribeMock).not.toHaveBeenCalled();

      // Update store with a loading generator while static suggestions exist.
      await act(async () => {
        mockStore.setState({
          generatorStates: [{ loading: true }],
          suggestions: [
            { name: "status", type: "subcommand", description: "Show working tree" },
            { name: "commit", type: "subcommand", description: "Record changes" },
          ],
          selectedIndex: 1,
        });
      });

      // Keypress subscription must NOT churn on re-renders.
      expect(pressedMock).toHaveBeenCalledTimes(1);
      expect(unsubscribeMock).not.toHaveBeenCalled();
      // Suggestions list must stay mounted rather than being replaced by a full-screen spinner.
      expect(host.querySelector("#autocompleteWindow")).not.toBeNull();
      expect(host.querySelector("#description")).not.toBeNull();
    } finally {
      await act(async () => root.unmount());
      host.remove();
    }
  });
});
