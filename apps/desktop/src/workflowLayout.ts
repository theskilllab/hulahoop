import type { WorkflowSection } from "./api";

/** Width of a status box. */
export const W = 168;
/** Height of a status box. */
export const H = 58;
const GX = 128;
const GY = 28;
const PAD = 20;
/** Space between wrapped rows of ranks. */
const ROW_GAP = 56;

interface Node {
  key: string;
  title: string;
  agents: string[];
  owner: string;
  x: number;
  y: number;
  rank: number;
}

interface Edge {
  from: string;
  to: string;
  when: string | null;
  back: boolean;
  path: string;
  label: { x: number; y: number; text: string } | null;
}

/**
 * Place the statuses in a layered grid that fits the pane it is drawn in.
 *
 * The prototype's canvas is one long row per rank, which is fine on a page of its
 * own and cut off inside a split view. Ranks are wrapped into rows instead: as
 * many columns as the pane fits, then the next row, so the whole workflow is
 * visible at its natural size rather than scaled down to unreadable type.
 */
export function layout(sections: WorkflowSection[]): { nodes: Node[]; edges: Edge[]; width: number; height: number } {
  const index = new Map(sections.map((section, i) => [section.title, i]));
  const raw = sections.map((section) =>
    (section.transitions ?? [])
      .map((move) => ({ a: index.get(section.title)!, b: index.get(move.title), when: move.when }))
      .filter((edge) => edge.b !== undefined),
  );
  const rank = sections.map(() => -1);
  if (sections.length > 0) rank[0] = 0;
  const queue = sections.length > 0 ? [0] : [];
  while (queue.length > 0) {
    const i = queue.shift()!;
    for (const edge of raw[i]) {
      if (rank[edge.b!] < 0) {
        rank[edge.b!] = rank[i] + 1;
        queue.push(edge.b!);
      }
    }
  }
  const reach = Math.max(0, ...rank);
  rank.forEach((value, i) => {
    if (value < 0) rank[i] = reach + 1;
  });
  const columns: number[][] = Array.from({ length: Math.max(...rank) + 1 }, () => []);
  rank.forEach((r, i) => columns[r].push(i));
  const tallest = Math.max(1, ...columns.map((column) => column.length));
  const heightOf = (count: number) => count * H + (count - 1) * GY;
  const body = heightOf(tallest);
  // How many rank columns fit side by side; at least two, and one per rank when
  // the pane is wide enough.
  // One row: the flow reads left to right, and the frame scrolls when it is wider.
  const perRow = Math.max(1, columns.length);
  const rows = 1;
  const nodes: Node[] = [];
  columns.forEach((column, r) => {
    const row = Math.floor(r / perRow);
    const slot = r % perRow;
    column.forEach((i, k) => {
      nodes[i] = {
        key: sections[i].title,
        title: sections[i].title,
        agents: sections[i].agents ?? [],
        owner: sections[i].owner,
        x: PAD + slot * (W + GX),
        y: PAD + row * (body + ROW_GAP) + (body - heightOf(column.length)) / 2 + k * (H + GY),
        rank: r,
      };
    });
  });

  const forward = raw.flatMap((edges) => edges).filter((edge) => rank[edge.b!] > rank[edge.a]);
  const backward = raw.flatMap((edges) => edges).filter((edge) => rank[edge.b!] <= rank[edge.a]);
  const outs = sections.map(() => 0);
  const ins = sections.map(() => 0);
  const outCount = sections.map((_, i) => forward.filter((edge) => edge.a === i).length);
  const inCount = sections.map((_, i) => forward.filter((edge) => edge.b === i).length);

  const edges: Edge[] = [];
  let loop = 0;
  for (const edge of forward) {
    const a = nodes[edge.a];
    const b = nodes[edge.b!];
    const y1 = a.y + H / 2 + (outs[a.rank]++ - (outCount[edge.a] - 1) / 2) * 12;
    const y2 = b.y + H / 2 + (ins[b.rank]++ - (inCount[edge.b!] - 1) / 2) * 12;
    const x1 = a.x + W;
    const x2 = b.x;
    const mx = (x1 + x2) / 2;
    edges.push({
      from: a.key,
      to: b.key,
      when: edge.when ?? null,
      back: false,
      path: elbow(x1, y1, x2 - 2, y2, mx),
      label: edge.when
        ? { x: (mx + x2) / 2, y: y2 - 7, text: cut(edge.when, 26) }
        : null,
    });
  }
  for (const edge of backward) {
    const a = nodes[edge.a];
    const b = nodes[edge.b!];
    const same = edge.a === edge.b;
    loop += 1;
    if (same) {
      // A status that sends itself back: out of the right edge, down, and in again.
      const out = a.x + W + 34;
      const top = a.y + 16;
      const bottom = a.y + 42;
      edges.push({
        from: a.key,
        to: b.key,
        when: edge.when ?? null,
        back: true,
        path: `M${a.x + W} ${top} H${out - R} Q${out} ${top} ${out} ${top + R} V${bottom - R} Q${out} ${bottom} ${out - R} ${bottom} H${a.x + W + 2}`,
        label: edge.when
          ? { x: out + 6, y: (top + bottom) / 2 + 4, text: cut(edge.when, 26) }
          : null,
      });
      continue;
    }
    // A rework move: leave the bottom, run along its own lane, and come back up
    // into the bottom of the status it returns to.
    const lane = Math.max(a.y, b.y) + H + 22 + loop * 20;
    const x1 = a.x + W / 2;
    const x2 = b.x + W / 2;
    const left = x2 < x1;
    edges.push({
      from: a.key,
      to: b.key,
      when: edge.when ?? null,
      back: true,
      path:
        `M${x1} ${a.y + H} V${lane - R} Q${x1} ${lane} ${x1 - (left ? R : -R)} ${lane} ` +
        `H${x2 + (left ? R : -R)} Q${x2} ${lane} ${x2} ${lane - R} V${b.y + H + 2}`,
      label: edge.when
        ? { x: (x1 + x2) / 2, y: lane - 5, text: cut(edge.when, 30) }
        : null,
    });
  }

  return {
    nodes,
    edges,
    width: PAD * 2 + Math.min(perRow, columns.length) * W + (Math.min(perRow, columns.length) - 1) * GX,
    height: PAD * 2 + rows * body + (rows - 1) * ROW_GAP + backward.length * 16,
  };
}

/** Corner radius on every elbow. */
const R = 8;

/**
 * An orthogonal connector: out of the right edge, across at the midpoint, into
 * the left edge — with rounded corners, because square joints at this node size
 * read as a spreadsheet.
 */
function elbow(x1: number, y1: number, x2: number, y2: number, mid: number): string {
  if (Math.abs(y2 - y1) < 1) return `M${x1} ${y1} H${x2}`;
  const dir = y2 > y1 ? 1 : -1;
  const turn = Math.min(R, Math.abs(y2 - y1) / 2);
  return (
    `M${x1} ${y1} H${mid - turn} Q${mid} ${y1} ${mid} ${y1 + dir * turn} ` +
    `V${y2 - dir * turn} Q${mid} ${y2} ${mid + turn} ${y2} H${x2}`
  );
}

/** `text`, cut to `limit` characters with an ellipsis. */
export const cut = (text: string, limit: number) =>
  text.length > limit ? `${text.slice(0, limit - 1)}…` : text;
