import { invoke } from "@tauri-apps/api/core";
import { makeUci } from "chessops";
import { normalizeMove } from "chessops/chess";
import type { MoveAnalysis } from "@/bindings";
import type { TreeStore } from "@/state/store/tree";
import { positionFromFen } from "@/utils/chessops";
import type { TreeNode } from "@/utils/treeReducer";

export type ExplainMoveInput = {
  ply: number;
  fenBefore: string;
  fenAfter: string;
  playedUci: string;
  playedSan: string;
  classification: string;
  bestUci: string | null;
  bestSan: string | null;
  oppBestUci: string | null;
  oppBestSan: string | null;
  evalBeforeCp: number | null;
  evalAfterCp: number | null;
  mateAfter: number | null;
};

export type ExplainMoveOutput = {
  ply: number;
  explanation: string;
};

const COACH_PREFIX_RE = /^\*\*Coach:\*\*.*$/gm;

/** Insert or replace the auto-generated `**Coach:** ...` line while preserving
 *  existing PGN metadata tags (like `[%timestamp ...]`) and user notes. */
export function mergeExplanationIntoComment(existing: string, explanation: string): string {
  const coachLine = `**Coach:** ${explanation}`;
  const trimmed = existing.trim();
  if (!trimmed) return coachLine;

  if (COACH_PREFIX_RE.test(trimmed)) {
    return trimmed.replace(COACH_PREFIX_RE, coachLine);
  }
  return `${coachLine}\n\n${trimmed}`;
}

function scoreToWhiteCp(
  score: { value: { type: string; value: number } } | undefined | null,
): number | null {
  if (!score) return null;
  if (score.value.type === "cp") return score.value.value;
  if (score.value.type === "mate") {
    return score.value.value > 0 ? 1000 : score.value.value < 0 ? -1000 : 0;
  }
  return null;
}

export function buildExplainInputs(
  root: TreeNode,
  analysis?: readonly (MoveAnalysis | undefined)[],
): ExplainMoveInput[] {
  const inputs: ExplainMoveInput[] = [];
  let parent: TreeNode = root;
  let node: TreeNode | undefined = root.children[0];
  let ply = 1;

  while (node && node.move) {
    const [beforePos] = positionFromFen(parent.fen);
    if (!beforePos) break;
    const playedUci = makeUci(normalizeMove(beforePos, node.move));
    const prevAnalysis = analysis?.[ply - 1];
    const currAnalysis = analysis?.[ply];
    const best = prevAnalysis?.best?.[0];
    const oppBest = currAnalysis?.best?.[0];
    const evalBeforeCp = scoreToWhiteCp(best?.score ?? parent.score);
    const evalAfterCp = scoreToWhiteCp(oppBest?.score ?? node.score);
    const mateAfter =
      (oppBest?.score ?? node.score)?.value.type === "mate"
        ? (oppBest?.score ?? node.score)!.value.value
        : null;

    if (node.classification) {
      inputs.push({
        ply,
        fenBefore: parent.fen,
        fenAfter: node.fen,
        playedUci,
        playedSan: node.san || playedUci,
        classification: node.classification,
        bestUci: best?.uciMoves?.[0] ?? null,
        bestSan: best?.sanMoves?.[0] ?? null,
        oppBestUci: oppBest?.uciMoves?.[0] ?? null,
        oppBestSan: oppBest?.sanMoves?.[0] ?? null,
        evalBeforeCp,
        evalAfterCp,
        mateAfter,
      });
    }

    parent = node;
    node = node.children[0];
    ply += 1;
  }

  return inputs;
}

export async function generateAndApplyExplanations(
  store: TreeStore,
  analysis?: readonly (MoveAnalysis | undefined)[],
): Promise<number> {
  const { root, setCommentAtPath } = store.getState();
  // Walk mainline + any graded variations (e.g. alternate moves played live).
  const collected: { path: number[]; input: ExplainMoveInput }[] = [];
  const walk = (parent: TreeNode, parentPath: number[], isMainline: boolean, ply: number) => {
    const [beforePos] = positionFromFen(parent.fen);
    if (!beforePos) return;
    parent.children.forEach((child, idx) => {
      if (!child.move) return;
      const childPath = [...parentPath, idx];
      const childIsMain = isMainline && idx === 0;
      const playedUci = makeUci(normalizeMove(beforePos, child.move));
      const prevAnalysis = childIsMain ? analysis?.[ply - 1] : undefined;
      const currAnalysis = childIsMain ? analysis?.[ply] : undefined;
      const best = prevAnalysis?.best?.[0];
      const oppBest = currAnalysis?.best?.[0];
      const evalBeforeCp = scoreToWhiteCp(
        best?.score ?? parent.score ?? child.liveGrade?.beforeScore,
      );
      const evalAfterCp = scoreToWhiteCp(oppBest?.score ?? child.score);
      const mateAfter =
        (oppBest?.score ?? child.score)?.value.type === "mate"
          ? (oppBest?.score ?? child.score)!.value.value
          : null;
      if (child.classification) {
        collected.push({
          path: childPath,
          input: {
            ply: collected.length,
            fenBefore: parent.fen,
            fenAfter: child.fen,
            playedUci,
            playedSan: child.san || playedUci,
            classification: child.classification,
            bestUci: best?.uciMoves?.[0] ?? child.liveGrade?.bestUci ?? null,
            bestSan: best?.sanMoves?.[0] ?? child.liveGrade?.bestSan ?? null,
            oppBestUci: oppBest?.uciMoves?.[0] ?? null,
            oppBestSan: oppBest?.sanMoves?.[0] ?? null,
            evalBeforeCp,
            evalAfterCp,
            mateAfter,
          },
        });
      }
      walk(child, childPath, childIsMain, ply + 1);
    });
  };
  walk(root, [], true, 1);
  if (collected.length === 0) return 0;

  const outputs = await invoke<ExplainMoveOutput[]>("explain_game_moves", {
    moves: collected.map((c) => c.input),
  });
  if (outputs.length === 0) return 0;

  const byIdx = new Map(outputs.map((o) => [o.ply, o.explanation]));
  let updated = 0;
  for (let i = 0; i < collected.length; i++) {
    const explanation = byIdx.get(i);
    if (!explanation) continue;
    const { path } = collected[i];
    // Read latest comment from store before merging.
    let node: TreeNode | undefined = store.getState().root;
    for (const seg of path) node = node?.children[seg];
    if (!node) continue;
    const merged = mergeExplanationIntoComment(node.comment ?? "", explanation);
    if (merged !== (node.comment ?? "")) {
      setCommentAtPath(path, merged);
      updated += 1;
    }
  }
  return updated;
}
