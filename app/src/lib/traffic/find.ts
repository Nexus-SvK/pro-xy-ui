// Find in the inspector: matches of a term in several text blocks, and the blocks split
// into plain and highlighted pieces. Replaces the legacy app's rangy-based search.

export interface Match {
  block: number;
  start: number;
  end: number;
}

export interface Piece {
  text: string;
  /** Index of the match in the overall list, or -1 for plain text. */
  match: number;
}

/** At most this many matches are highlighted; the count says when there are more. */
export const MAX_MATCHES = 5000;

export function findMatches(blocks: string[], term: string, limit = MAX_MATCHES): {matches: Match[]; more: boolean} {
  const matches: Match[] = [];
  if (!term) {
    return {matches, more: false};
  }
  const needle = term.toLowerCase();
  for (let block = 0; block < blocks.length; block++) {
    const hay = blocks[block].toLowerCase();
    let from = 0;
    for (;;) {
      const at = hay.indexOf(needle, from);
      if (at < 0) {
        break;
      }
      if (matches.length >= limit) {
        return {matches, more: true};
      }
      matches.push({block, start: at, end: at + needle.length});
      from = at + needle.length;
    }
  }
  return {matches, more: false};
}

/** Splits each block into pieces around its matches. */
export function splitBlocks(blocks: string[], matches: Match[]): Piece[][] {
  const out: Piece[][] = blocks.map(() => []);
  const cursor = blocks.map(() => 0);
  matches.forEach((m, index) => {
    const text = blocks[m.block];
    if (m.start > cursor[m.block]) {
      out[m.block].push({text: text.slice(cursor[m.block], m.start), match: -1});
    }
    out[m.block].push({text: text.slice(m.start, m.end), match: index});
    cursor[m.block] = m.end;
  });
  blocks.forEach((text, block) => {
    if (cursor[block] < text.length || !out[block].length) {
      out[block].push({text: text.slice(cursor[block]), match: -1});
    }
  });
  return out;
}
