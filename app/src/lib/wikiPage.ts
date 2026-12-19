/** A wiki page's body without its own first heading when that heading only repeats the page title the view already shows. */
export function withoutTitle(markdown: string, title: string): string {
  const [first = "", ...rest] = markdown.split("\n");
  return first.trim() === `# ${title}` ? rest.join("\n").replace(/^\n+/, "") : markdown;
}
