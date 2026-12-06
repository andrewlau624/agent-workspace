import { useState } from "react";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Empty, IconButton } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import type { ArtifactContent, Session } from "../../types";

/** A mermaid artifact is rendered through the same path as a fenced diagram inside markdown. */
const asMarkdown = (a: ArtifactContent) => (a.artifact.kind === "mermaid" ? "```mermaid\n" + a.content.trimEnd() + "\n```" : a.content);

/** One artifact, rendered. Used by the side panel and by a project's artifact tab. */
export function ArtifactBody({ id }: { id: string }) {
  const body = useQuery(() => api.artifactRead(id), [id]);
  if (body.error) return <p className="inline-error">{body.error}</p>;
  return body.data && body.data.artifact.id === id ? <Markdown className="artifact" source={asMarkdown(body.data)} /> : null;
}

/** The session's artifacts, in the side panel: one tab each. */
export function Artifacts({ session, onClose }: { session: Session; onClose: () => void }) {
  const list = useQuery(() => api.artifactsList({ session_id: session.id, work_item_id: session.work_item_id ?? undefined }), [session.id, session.work_item_id]);
  const [picked, setPicked] = useState<string | null>(null);
  const artifacts = list.data ?? [];
  const current = artifacts.find((a) => a.id === picked) ?? artifacts[0];
  return (
    <>
      <div className="side-panel-head" role="tablist" aria-label="Artifacts">
        {artifacts.map((a) => (
          <button key={a.id} type="button" role="tab" aria-selected={a.id === current?.id} className="tab tab-fixed" onClick={() => setPicked(a.id)}>
            <span className="tab-title">{a.title}</span>
          </button>
        ))}
        <span className="tabstrip-end">
          <IconButton icon="x" label="Close" onClick={onClose} />
        </span>
      </div>
      <div className="side-panel-body">
        {list.error && <p className="inline-error">{list.error}</p>}
        {current ? <ArtifactBody key={current.id} id={current.id} /> : list.data && <Empty>No artifacts yet</Empty>}
      </div>
    </>
  );
}
