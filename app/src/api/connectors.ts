// Connectors. No backend yet: WS7 replaces this body with its Tauri commands (they run `claude mcp …`) and adds `mock/connectors.ts`.
import type { Connector } from "../types/connectors";

export const connectorsApi = {
  list: async (): Promise<Connector[]> => [],
};
