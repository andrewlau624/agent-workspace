// The project's one Generate button (top corner of the tab strip): a name and description, missing links and artifacts,
// or the wiki. Each runs one cheap, budgeted model call in the backend; the button shows what is running in place, the
// result lands where it belongs (header, Connected sources, the Wiki tab) and a toast says what changed.
import { useState } from "react";
import { useApp } from "../../App";
import { api } from "../../api";
import { Glyph } from "../../components/glyphs";
import { Icon, Menu } from "../../components/ui";
import { revalidate } from "../../lib/cache";
import type { WorkItem } from "../../types";

type Job = "identity" | "links" | "wiki";
const RUNNING: Record<Job, string> = { identity: "Naming…", links: "Finding links…", wiki: "Writing wiki…" };

export function Generate({ item, hasWiki, onWiki }: { item: WorkItem; hasWiki: boolean; onWiki: () => void }) {
  const app = useApp();
  const [job, setJob] = useState<Job | null>(null);
  const run = (j: Job, work: () => Promise<void>) => {
    setJob(j);
    work()
      .catch(app.fail)
      .finally(() => setJob(null));
  };
  const identity = () =>
    run("identity", async () => {
      const before = { title: item.title, description: item.description ?? "" };
      const next = await api.projectGenerateIdentity(item.id);
      await app.updateProject(item, { title: next.title, description: next.description });
      const renamed = next.title !== before.title;
      const described = next.description !== before.description;
      if (!renamed && !described) return app.notify("Name and description already fit");
      app.notify(renamed ? `Renamed to ${next.title}` : "Description updated", { label: "Undo", run: () => void app.updateProject({ ...item, title: next.title }, before) });
    });
  const links = () =>
    run("links", async () => {
      const got = await api.projectGenerateLinks(item.id);
      void revalidate(`resources:${item.id}`);
      void revalidate(`artifacts:${item.id}`);
      const n = got.added.length;
      const a = got.artifacts.length;
      const said = [n > 0 && `${n} source${n === 1 ? "" : "s"}`, a > 0 && `${a} summar${a === 1 ? "y" : "ies"}`].filter(Boolean).join(" and ");
      app.notify(said ? `Added ${said}` : "Nothing missing");
    });
  const wiki = () =>
    run("wiki", async () => {
      await api.wikiGenerate({ work_item_id: item.id });
      void revalidate(`wiki:status:${item.id}`);
      onWiki();
    });
  if (job) {
    return (
      <span className="generate-busy" role="status">
        <Glyph kind="step-running" />
        {RUNNING[job]}
      </span>
    );
  }
  return (
    <Menu
      label="Generate"
      trigger={
        <span className="generate-trigger">
          <Icon name="sparkle" />
          Generate
        </span>
      }
      items={[
        { label: "Name and description", icon: "edit", onSelect: identity },
        { label: "Links and artifacts", icon: "link", onSelect: links },
        { label: hasWiki ? "Refresh wiki" : "Wiki", icon: "book", onSelect: wiki },
      ]}
    />
  );
}
