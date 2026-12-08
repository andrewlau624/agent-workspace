// The one action that hands work on an item to its agent: Start on a ticket, "Fix checks" or "Address review" on a pull
// request. It names the item and the intent; the backend builds the prompt from the item's data and sends it to the
// session on the pull request's branch, else starts one. Busy while that runs; a refusal is the app's error toast.
import { useApp } from "../App";
import { useAction } from "../lib/hooks";
import { INTENT_LABEL } from "../lib/intent";
import type { WorkIntent } from "../types";

export function AddressAction({ itemId, intent, label, className = "quiet-add" }: { itemId: string; intent: WorkIntent; label?: string; className?: string }) {
  const app = useApp();
  const [act, busy] = useAction(app.fail);
  return (
    <button
      type="button"
      className={className}
      disabled={busy}
      aria-busy={busy || undefined}
      onClick={(e) => {
        // Rows that hold it open their link on click.
        e.stopPropagation();
        e.preventDefault();
        void act(() => app.startWork(itemId, intent));
      }}
    >
      {label ?? INTENT_LABEL[intent]}
    </button>
  );
}
