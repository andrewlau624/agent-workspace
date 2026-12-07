// Connectors: MCP servers the agents may use (the adoption spec under docs/audit, WS7). Placeholder shapes for the coming backend.
export interface Connector {
  name: string;
  /** Where it applies. */
  scope: "everywhere" | "project";
  status: "connected" | "needs_sign_in" | "on_demand" | "failed";
  address: string | null;
  tools: string[];
}
