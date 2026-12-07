// The Recording tab of the session panel: a player and its step list. Placeholder until the recordings backend lands
// (api/recordings.ts, types/recordings.ts); the tab is hidden while a session has none.
// The glyphs it needs (step-done, step-failed, step-running, step-pending, recording) are already in components/glyphs.tsx.
import { Empty } from "../../../components/ui";
import type { PanelContext } from "./registry";

export function Recording(_: { ctx: PanelContext }) {
  return (
    <div className="panel-body" role="tabpanel" data-recording>
      <Empty>No recording yet</Empty>
    </div>
  );
}
