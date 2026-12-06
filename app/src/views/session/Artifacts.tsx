import { useState } from "react";
import { api } from "../../api";
import { Markdown } from "../../components/Markdown";
import { Empty, Icon, MockTag } from "../../components/ui";
import { useQuery } from "../../lib/hooks";
import { relTime } from "../../lib/model";
import type { ArtifactContent, Session } from "../../types";

/** A mermaid artifact is rendered through the same path as a fenced diagram inside markdown. */
const asMarkdown = (a: ArtifactContent) => (a.artifact.kind === "mermaid" ? "```mermaid\n" + a.content.trimEnd() + "\n```" : a.content);

export function Artifacts({ session }: { session: Session }) {
  const list = useQuery(() => api.artifactsList({ session_id: session.id, work_item_id: session.work_item_id ?? undefined }), [session.id, session.work_item_id]);
  const [picked, setPicked] = useState<string | null>(null);
  const artifacts = list.data ?? [];
  const current = artifacts.find((a) => a.id === picked) ?? artifacts[0];
  const body = useQuery(() => (current ? api.artifactRead(current.id) : Promise.resolve(null)), [current?.id]);

  if (list.data && artifacts.length === 0)
    return (
      <div className="panel panel-fill">
        <Empty title="No artifacts yet" hint="The explain skill publishes a step-by-step walkthrough here when work starts on an item." />
      </div>
    );

  return (
    <div className="split split-artifacts">
      <div className="panel split-list">
        <div className="panel-strip">
          <span>{artifacts.length} artifacts</span>
          <MockTag of="artifactsList" />
        </div>
        <ul className="rows" role="listbox" aria-label="Artifacts">
          {artifacts.map((a) => (
            <li key={a.id} role="option" aria-selected={a.id === current?.id} className="row" onClick={() => setPicked(a.id)}>
              <span className="row-icon">
                <Icon name={a.kind === "mermaid" ? "fork" : "file"} />
              </span>
              <span className="row-text">
                <span className="row-title">{a.title}</span>
                <span className="row-sub mono">{a.path}</span>
              </span>
              <span className="row-time">{relTime(a.created_at).replace(" ago", "")}</span>
            </li>
          ))}
        </ul>
      </div>
      <div className="panel split-detail">
        {body.error && <p className="inline-error">{body.error}</p>}
        {body.data && body.data.artifact.id === current?.id && <Markdown className="article" source={asMarkdown(body.data)} />}
      </div>
    </div>
  );
}
