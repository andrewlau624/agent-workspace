// A session that has been asked for but does not exist yet: the window is already on it. `ghost` ids stand in for the
// real one until the backend answers; the first message is handed to the real session's view so the bubble never leaves.
export const GHOST = "new:";
export const isGhost = (id: string) => id.startsWith(GHOST);

const prompts = new Map<string, string>();
/** The first message of a session being started, by ghost id and then by the real id. */
export const seed = (id: string, prompt: string) => void prompts.set(id, prompt);
export const seeded = (id: string) => prompts.get(id);
/** The real session's view takes the message once: after that the transcript owns it. */
export function takeSeed(id: string) {
  const prompt = prompts.get(id);
  prompts.delete(id);
  return prompt;
}
