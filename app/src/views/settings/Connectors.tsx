// Settings → Connectors: the MCP servers the Claude CLI has configured, as it reports them. Every session gets all of
// them. Read-only until the connectors design is settled.
import { api } from "../../api";
import { Empty, QueryError } from "../../components/ui";
import { useQuery } from "../../lib/hooks";

export function ConnectorsSection() {
  const connectors = useQuery(() => api.connectorsList(), [], "connectors");
  const list = connectors.data?.connectors;
  return (
    <section className="set-section" aria-label="Connectors">
      <QueryError error={connectors.error} retry={connectors.reload} />
      {(list ?? []).length > 0 && <ul className="list set-group">
        {(list ?? []).map((c) => (
          <li key={c.name} className="row row-static">
            <span className="row-main">
              <span className="row-title">{c.name}</span>
              <span className="row-meta">{c.status_text}</span>
            </span>
          </li>
        ))}
      </ul>}
      {!list && !connectors.error && <Empty>Checking connectors…</Empty>}
      {list?.length === 0 && <Empty>No connectors yet</Empty>}
    </section>
  );
}
