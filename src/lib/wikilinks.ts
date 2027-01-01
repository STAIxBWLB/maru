/** Only a line of its own opens or ends a header: `---custom: keep` is a property.
 *  The same rule as `split_fence` in Rust. */
const FRONTMATTER_RE = /^---[^\S\n]*\n(?:[\s\S]*?\n)??---[^\S\n]*(?:\n|$)/;

/** Strip YAML frontmatter from markdown, returning [frontmatter, body]. */
export function splitFrontmatter(content: string): [string, string] {
  const frontmatter = FRONTMATTER_RE.exec(content)?.[0] ?? "";
  return [frontmatter, content.slice(frontmatter.length)];
}

/** Extract all outgoing wikilink targets from content. Finds [[target]] and
 *  [[target|display]] patterns, returning just the target part. Returns a
 *  sorted, deduplicated array. */
export function extractOutgoingLinks(content: string): string[] {
  const links: string[] = [];
  const re = /\[\[([^\]]+)\]\]/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(content)) !== null) {
    const inner = match[1];
    const pipeIdx = inner.indexOf("|");
    const target = pipeIdx !== -1 ? inner.slice(0, pipeIdx) : inner;
    const trimmed = target.trim();
    if (trimmed) links.push(trimmed);
  }
  return [...new Set(links)].sort();
}
