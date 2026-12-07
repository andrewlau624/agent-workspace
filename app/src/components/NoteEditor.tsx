import { useEffect, useRef, useState } from "react";
import { Markdown } from "./Markdown";
import { Button, Segmented } from "./ui";

/**
 * A note edited where it is read: a title, markdown, and a preview of the same text. ⌘↵ or ⌘S saves, Esc leaves.
 * Leaving with changes asks nothing and loses nothing: the draft is handed back through `onCancel`.
 */
export function NoteEditor({ title, markdown, onSave, onCancel, busy }: { title: string; markdown: string; onSave: (title: string, markdown: string) => void; onCancel: () => void; busy?: boolean }) {
  const [name, setName] = useState(title);
  const [text, setText] = useState(markdown);
  const [mode, setMode] = useState<"write" | "preview">("write");
  const area = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    (title ? area.current : null)?.focus();
  }, [title]);
  const save = () => name.trim() && onSave(name.trim(), text);
  return (
    <form
      className="note-edit"
      onSubmit={(e) => (e.preventDefault(), save())}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && (e.key === "Enter" || e.key.toLowerCase() === "s")) (e.preventDefault(), save());
        else if (e.key === "Escape") (e.stopPropagation(), onCancel());
      }}
    >
      <div className="note-edit-head">
        <input className="note-edit-title" aria-label="Title" placeholder="Title" autoFocus={!title} value={name} onChange={(e) => setName(e.target.value)} />
        <Segmented
          label="Mode"
          value={mode}
          onChange={setMode}
          options={[
            { value: "write", label: "Write" },
            { value: "preview", label: "Preview" },
          ]}
        />
      </div>
      {mode === "write" ? <textarea ref={area} className="note-edit-text" aria-label="Markdown" placeholder="Write in markdown" value={text} onChange={(e) => setText(e.target.value)} /> : <Markdown className="artifact note-edit-preview" source={text || " "} />}
      <div className="note-edit-foot">
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button variant="primary" type="submit" busy={busy} disabled={!name.trim()}>
          Save
        </Button>
      </div>
    </form>
  );
}
