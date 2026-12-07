// Agents: named presets a session starts from. The list pane and the main column are in place; the profile editor
// and the data arrive with WS2 (`profilesApi` in app/src/api/profiles.ts, `AgentProfile` in app/src/types/profiles.ts).
import { profilesApi } from "../../api";
import { ListPane, PaneEmpty, PaneRow } from "../../components/shell/ListPane";
import { Empty, QueryError } from "../../components/ui";
import { useQuery } from "../../lib/hooks";

export function AgentsPane() {
  const profiles = useQuery(() => profilesApi.list(), []);
  return (
    <ListPane title="Agents">
      <QueryError error={profiles.error} retry={profiles.reload} />
      <div className="pane-list">
        {(profiles.data ?? []).map((p) => (
          <PaneRow key={p.id} row={`agent:${p.id}`} title={p.name} phrase={p.last_message ?? undefined} tall />
        ))}
      </div>
      {profiles.data?.length === 0 && <PaneEmpty>No agents yet</PaneEmpty>}
    </ListPane>
  );
}

export function AgentsMain() {
  return (
    <div className="page" data-main="agents">
      <Empty>Agent profiles are not built yet</Empty>
    </div>
  );
}
