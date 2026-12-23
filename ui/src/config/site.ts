export const site = {
  name: "Pertisk KCNI",
  tagline: "Network flows and service map",
  description: "Live network flows, service map, drops and policy for the Pertisk KCNI CNI.",
  version: "0.1.0",
  /** localStorage key that remembers the chosen light/dark appearance (see public/theme-init.js). */
  appearanceKey: "pertisk-kcni-appearance",
  /** localStorage key for the selected namespace and time window. */
  scopeKey: "pertisk-kcni-scope",
} as const;

/** File-safe prefix for CSV exports, e.g. "pertisk-kcni-flows.csv". */
export const exportPrefix = site.name.toLowerCase().replace(/[^a-z0-9]+/g, "-");
