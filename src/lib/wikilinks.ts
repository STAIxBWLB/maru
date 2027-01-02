/** Only a line of its own opens or ends a header: `---custom: keep` is a property.
 *  The same rule as `split_fence` in Rust, with the white space of its `trim_end`. */
const FRONTMATTER_RE =
  /^---(?:(?!\n)\p{White_Space})*\n(?:[\s\S]*?\n)??---(?:(?!\n)\p{White_Space})*(?:\n|$)/u;

/** Strip YAML frontmatter from markdown, returning [frontmatter, body]. */
export function splitFrontmatter(content: string): [string, string] {
  const frontmatter = FRONTMATTER_RE.exec(content)?.[0] ?? "";
  return [frontmatter, content.slice(frontmatter.length)];
}

/** The reverse of `splitFrontmatter`. A header may end the file without a line break;
 *  a body right behind its `---` would undo the end of the header. */
export function joinFrontmatter(frontmatter: string, body: string): string {
  const open = frontmatter !== "" && body !== "" && !frontmatter.endsWith("\n");
  return `${frontmatter}${open ? "\n" : ""}${body}`;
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
