import { Icon } from "./ui";

/** "Also touched": a quiet mark on a row whose pull requests other chats (with another home) also acted on; its tooltip
 * names them. Nothing when there are none. */
export function TouchedChip({ names }: { names: string[] }) {
  if (names.length === 0) return null;
  const tip = `Also touched by ${names.join(", ")}`;
  return (
    <span className="touched-chip" title={tip} aria-label={tip}>
      <Icon name="chat" />
      {names.length > 1 && names.length}
    </span>
  );
}
