import {
  Alert,
  Badge,
  Button,
  Group,
  Modal,
  SegmentedControl,
  Stack,
  Text,
} from "@mantine/core";
import {
  IconArrowUpRight,
  IconBulb,
  IconCheck,
  IconChevronLeft,
  IconChevronRight,
  IconEye,
  IconX,
} from "@tabler/icons-react";
import { makeUci, parseUci } from "chessops";
import { normalizeMove } from "chessops/chess";
import { makeFen } from "chessops/fen";
import { useMemo, useState } from "react";
import type { TreeStore } from "@/state/store/tree";
import { useStore } from "zustand";
import { MoveClassBadge } from "@/components/common/MoveClassMarker";
import { InteractiveChessBoard, uciArrowShape } from "@/components/learning/InteractiveChessBoard";
import { positionFromFen } from "@/utils/chessops";
import { MOVE_CLASS_INFO, type MoveClassification } from "@/utils/moveClassification";
import { treeIteratorMainLine, type TreeNode } from "@/utils/treeReducer";

interface MistakePuzzleItem {
  key: string;
  ply: number;
  moveNumber: number;
  side: "white" | "black";
  fenBefore: string;
  playedUci: string;
  playedSan: string;
  bestUci: string;
  bestSan: string;
  classification: MoveClassification;
  comment: string;
  path: number[];
}

const MISTAKE_CLASSES = new Set<MoveClassification>(["inaccuracy", "mistake", "miss", "blunder"]);

function collectMistakes(root: TreeNode): MistakePuzzleItem[] {
  const items: MistakePuzzleItem[] = [];
  const entries = [...treeIteratorMainLine(root)];
  for (let i = 1; i < entries.length; i++) {
    const parent = entries[i - 1].node;
    const { node, position } = entries[i];
    if (!node.move || !node.classification || !MISTAKE_CLASSES.has(node.classification)) {
      continue;
    }
    const [pos] = positionFromFen(parent.fen);
    if (!pos) continue;
    const playedUci = makeUci(normalizeMove(pos, node.move));
    // Resolve the engine's best move from stored bestMove, liveGrade, or a variation sibling.
    let bestUci = node.bestMove?.uci ?? node.liveGrade?.bestUci ?? "";
    let bestSan = node.bestMove?.san ?? node.liveGrade?.bestSan ?? "";
    if (!bestUci && parent.children.length > 1) {
      const alt = parent.children.find((c) => c !== node && c.move);
      if (alt?.move) {
        bestUci = makeUci(normalizeMove(pos, alt.move));
        bestSan = alt.san ?? bestUci;
      }
    }
    if (!bestUci || bestUci === playedUci) continue;
    const side: "white" | "black" = node.halfMoves % 2 === 1 ? "white" : "black";
    const moveNumber = Math.ceil(node.halfMoves / 2);
    items.push({
      key: `${node.halfMoves}-${playedUci}`,
      ply: node.halfMoves,
      moveNumber,
      side,
      fenBefore: parent.fen,
      playedUci,
      playedSan: node.san ?? playedUci,
      bestUci,
      bestSan: bestSan || bestUci,
      classification: node.classification,
      comment: node.comment ?? "",
      path: position,
    });
  }
  return items;
}

function applyMoveToFen(fen: string, uci: string): string {
  const [pos] = positionFromFen(fen);
  const mv = parseUci(uci);
  if (!pos || !mv) return fen;
  try {
    pos.play(mv);
    return makeFen(pos.toSetup());
  } catch {
    return fen;
  }
}

export function ReviewMistakesModal({
  opened,
  onClose,
  store,
}: {
  opened: boolean;
  onClose: () => void;
  store: TreeStore;
}) {
  const root = useStore(store, (s) => s.root);
  const goToMove = useStore(store, (s) => s.goToMove);

  const [sideFilter, setSideFilter] = useState<"all" | "white" | "black">("all");
  const [index, setIndex] = useState(0);
  const [status, setStatus] = useState<"solving" | "wrong" | "solved" | "revealed">("solving");
  const [feedback, setFeedback] = useState<string | null>(null);
  const [showHint, setShowHint] = useState(false);
  const [solvedKeys, setSolvedKeys] = useState<Set<string>>(() => new Set());

  const allMistakes = useMemo(() => (opened ? collectMistakes(root) : []), [root, opened]);
  const mistakes = useMemo(
    () => (sideFilter === "all" ? allMistakes : allMistakes.filter((m) => m.side === sideFilter)),
    [allMistakes, sideFilter],
  );

  const safeIndex = mistakes.length > 0 ? Math.min(index, mistakes.length - 1) : 0;
  const current = mistakes[safeIndex] ?? null;

  const resetPuzzleState = (nextIdx: number) => {
    setIndex(nextIdx);
    setStatus("solving");
    setFeedback(null);
    setShowHint(false);
  };

  const handleMove = (uci: string): boolean => {
    if (!current || status === "solved" || status === "revealed") return true;
    if (
      uci === current.bestUci ||
      (current.bestUci.length === 4 && uci.startsWith(current.bestUci))
    ) {
      setStatus("solved");
      setShowHint(false);
      setFeedback(`Correct! ${current.bestSan} avoids the ${MOVE_CLASS_INFO[current.classification].label.toLowerCase()}.`);
      setSolvedKeys((prev) => new Set([...prev, current.key]));
      return true;
    } else if (uci === current.playedUci) {
      setStatus("wrong");
      setFeedback(`That's the ${MOVE_CLASS_INFO[current.classification].label.toLowerCase()} played in the game (${current.playedSan}). Try to find the better move!`);
      return false;
    } else {
      setStatus("wrong");
      setFeedback("Not the best move here — try again or click Hint.");
      return false;
    }
  };

  const displayFen = useMemo(() => {
    if (!current) return "";
    if (status === "solved" || status === "revealed") {
      return applyMoveToFen(current.fenBefore, current.bestUci);
    }
    return current.fenBefore;
  }, [current, status]);

  const shapes = useMemo(() => {
    if (!current) return [];
    const list = [];
    if (status === "solved" || status === "revealed") {
      const played = uciArrowShape(current.playedUci, "red");
      const best = uciArrowShape(current.bestUci, "green");
      if (played) list.push(played);
      if (best) list.push(best);
    } else if (showHint) {
      const hint = uciArrowShape(current.bestUci, "blue");
      if (hint) list.push(hint);
    }
    return list;
  }, [current, showHint, status]);

  const solvedCount = useMemo(
    () => mistakes.filter((m) => solvedKeys.has(m.key)).length,
    [mistakes, solvedKeys],
  );

  return (
    <Modal
      opened={opened}
      onClose={onClose}
      title="Review mistakes"
      size="xl"
      centered
    >
      <Stack gap="md">
        <Group justify="space-between" wrap="wrap" gap="sm">
          <SegmentedControl
            size="xs"
            value={sideFilter}
            onChange={(v) => {
              setSideFilter(v as "all" | "white" | "black");
              resetPuzzleState(0);
            }}
            data={[
              { value: "all", label: `Both (${allMistakes.length})` },
              {
                value: "white",
                label: `White (${allMistakes.filter((m) => m.side === "white").length})`,
              },
              {
                value: "black",
                label: `Black (${allMistakes.filter((m) => m.side === "black").length})`,
              },
            ]}
          />
          <Badge variant="light" color="teal" size="lg">
            Solved {solvedCount} / {mistakes.length}
          </Badge>
        </Group>

        {!current ? (
          <Alert color="teal" title="No mistakes to retry">
            No inaccuracies, mistakes, misses, or blunders with a known best move were found for this filter.
          </Alert>
        ) : (
          <Group align="flex-start" gap="lg" wrap="wrap">
            <InteractiveChessBoard
              fen={displayFen}
              orientation={current.side}
              interactive={status === "solving" || status === "wrong"}
              onMove={handleMove}
              shapes={shapes}
              maxWidth={400}
            />
            <Stack gap="sm" style={{ flex: 1, minWidth: 260 }}>
              <Group justify="space-between">
                <Group gap="xs">
                  <MoveClassBadge classification={current.classification} size={22} />
                  <Text fw={600}>
                    Move {current.moveNumber}
                    {current.side === "black" ? "..." : "."} ({current.side === "white" ? "White" : "Black"})
                  </Text>
                </Group>
                <Text size="xs" c="dimmed">
                  {safeIndex + 1} / {mistakes.length}
                </Text>
              </Group>

              <Text size="sm" c="dimmed">
                Find a better move than the{" "}
                <strong>{MOVE_CLASS_INFO[current.classification].label.toLowerCase()}</strong> played in the game.
              </Text>

              {feedback && (
                <Alert
                  color={status === "solved" ? "teal" : status === "wrong" ? "red" : "blue"}
                  icon={
                    status === "solved" ? (
                      <IconCheck size={16} />
                    ) : status === "wrong" ? (
                      <IconX size={16} />
                    ) : (
                      <IconBulb size={16} />
                    )
                  }
                >
                  {feedback}
                </Alert>
              )}

              {(status === "solved" || status === "revealed") && current.comment && (
                <Alert color="grape" variant="light" title="Coach feedback">
                  <Text size="sm">{current.comment.replace(/^\*\*Coach:\*\*\s*/i, "")}</Text>
                </Alert>
              )}

              <Group gap="xs" wrap="wrap">
                <Button
                  size="xs"
                  variant="light"
                  leftSection={<IconBulb size={14} />}
                  onClick={() => setShowHint(true)}
                  disabled={status === "solved" || status === "revealed"}
                >
                  Hint
                </Button>
                <Button
                  size="xs"
                  variant="light"
                  color="orange"
                  leftSection={<IconEye size={14} />}
                  onClick={() => {
                    setStatus("revealed");
                    setFeedback(
                      `Best move: ${current.bestSan} (game played ${current.playedSan}).`,
                    );
                  }}
                  disabled={status === "solved" || status === "revealed"}
                >
                  Show solution
                </Button>
                <Button
                  size="xs"
                  variant="subtle"
                  leftSection={<IconArrowUpRight size={14} />}
                  onClick={() => {
                    goToMove(current.path);
                    onClose();
                  }}
                >
                  Jump to move
                </Button>
              </Group>

              <Group gap="xs" mt="auto">
                <Button
                  size="xs"
                  variant="default"
                  leftSection={<IconChevronLeft size={14} />}
                  onClick={() =>
                    resetPuzzleState((safeIndex - 1 + mistakes.length) % mistakes.length)
                  }
                  disabled={mistakes.length <= 1}
                >
                  Previous
                </Button>
                <Button
                  size="xs"
                  rightSection={<IconChevronRight size={14} />}
                  onClick={() => resetPuzzleState((safeIndex + 1) % mistakes.length)}
                  disabled={mistakes.length <= 1}
                >
                  Next mistake
                </Button>
              </Group>
            </Stack>
          </Group>
        )}
      </Stack>
    </Modal>
  );
}
