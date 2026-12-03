import { PRODUCT_NAME } from "@/lib/constants";

const integrationOptions = [
  {
    title: "Integrations",
    properties: [
      {
        id: "integrations.terminal.disabled",
        title: "Terminal",
        description: `Add ${PRODUCT_NAME} to Terminal.app`,

        type: "boolean",
        default: false,
        inverted: true,
      },
      {
        id: "integrations.ghostty.disabled",
        title: "Ghostty",
        description: `Show ${PRODUCT_NAME} at the cursor using the macOS text input integration`,
        type: "boolean",
        default: false,
        inverted: true,
      },
      {
        id: "integrations.rex.disabled",
        title: "Rex",
        description: `Show ${PRODUCT_NAME} at the cursor in local zsh panes`,
        type: "boolean",
        default: false,
        inverted: true,
      },
      {
        id: "integrations.hyper.disabled",
        title: "Hyper",
        description: `Add ${PRODUCT_NAME} to Hyper`,
        type: "boolean",
        default: false,
        inverted: true,
      },
      {
        id: "integrations.iterm.disabled",
        title: "iTerm 2",
        description: `Add ${PRODUCT_NAME} to iTerm 2`,
        type: "boolean",
        default: false,
        inverted: true,
      },
    ],
  },
];

export default integrationOptions;
