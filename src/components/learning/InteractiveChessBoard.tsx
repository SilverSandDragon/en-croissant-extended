import { Box } from "@mantine/core";
import type { DrawShape } from "@lichess-org/chessground/draw";
import type { Key } from "@lichess-org/chessground/types";
import { makeUci, parseSquare, parseUci, type Move, type NormalMove } from "chessops";
import { chessgroundDests } from "chessops/compat";
import { useAtomValue } from "jotai";
import { useEffect, useMemo, useRef, useState } from "react";
import { Chessground } from "@/chessground/Chessground";
import brilliantStyles from "@/components/advanced-stats/BrilliantBoard.module.css";
import PromotionModal from "@/components/boards/PromotionModal";
import { usePendingPromotion } from "@/components/boards/usePendingPromotion";
import { is3dAtom, showCoordinatesAtom } from "@/state/atoms";
import { positionFromFen } from "@/utils/chessops";

export interface InteractiveChessBoardProps {
  fen: string;
  orientation: "white" | "black";
  interactive?: boolean;
  /** Return `false` on an incorrect move to snap the piece back and re-arm drag/click retries. */
  onMove?: (uci: string, move: Move) => boolean | void;
  shapes?: DrawShape[];
  lastMove?: [Key, Key];
  check?: boolean;
  maxWidth?: number;
}

/**
 * Lightweight interactive Chessground wrapper honoring the user's chosen
 * board theme, piece set, coordinates, and 2D/3D toggle.
 */
export function InteractiveChessBoard({
  fen,
  orientation,
  interactive = true,
  onMove,
  shapes,
  lastMove,
  check,
  maxWidth = 420,
}: InteractiveChessBoardProps) {
  const is3d = useAtomValue(is3dAtom);
  const showCoordinates = useAtomValue(showCoordinatesAtom);
  const [pendingMove, setPendingMove] = usePendingPromotion(fen);
  const [resetKey, setResetKey] = useState(0);
  const snapTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (snapTimerRef.current !== null) {
        window.clearTimeout(snapTimerRef.current);
        snapTimerRef.current = null;
      }
    };
  }, [fen, orientation]);

  const scheduleSnapback = () => {
    if (snapTimerRef.current !== null) {
      window.clearTimeout(snapTimerRef.current);
    }
    snapTimerRef.current = window.setTimeout(() => {
      snapTimerRef.current = null;
      setResetKey((k) => k + 1);
    }, 260);
  };

  const [pos] = useMemo(() => positionFromFen(fen), [fen]);
  const dests = useMemo(() => (pos ? chessgroundDests(pos) : new Map()), [pos]);
  const turn = pos?.turn ?? "white";
  const inCheck = check ?? (pos ? pos.isCheck() : false);

  const handleUserMove = (orig: Key, dest: Key) => {
    if (!pos || !onMove) return;
    const from = parseSquare(orig);
    const to = parseSquare(dest);
    if (from === undefined || to === undefined) {
      scheduleSnapback();
      return;
    }
    const move: NormalMove = { from, to };
    const piece = pos.board.get(from);
    const rank = Math.floor(to / 8);
    if (piece?.role === "pawn" && (rank === 0 || rank === 7)) {
      setPendingMove(move);
      return;
    }
    const candidate = parseUci(`${orig}${dest}`);
    if (candidate) {
      const result = onMove(makeUci(candidate), candidate);
      if (result === false) {
        scheduleSnapback();
      }
    } else {
      scheduleSnapback();
    }
  };

  return (
    <Box style={{ width: "100%", maxWidth, position: "relative" }}>
      <Box
        className={`${brilliantStyles.boardWrap} ${is3d ? brilliantStyles.boardWrap3d : brilliantStyles.boardWrap2d}`}
      >
        <Chessground
          key={`${fen}-${orientation}-${is3d ? "3d" : "2d"}-${resetKey}`}
          fen={fen}
          orientation={orientation}
          turnColor={turn}
          check={inCheck}
          lastMove={lastMove}
          coordinates={showCoordinates !== "no"}
          coordinatesOnSquares={showCoordinates === "all"}
          animation={{ enabled: true, duration: 180 }}
          movable={
            interactive && onMove
              ? {
                  free: false,
                  color: turn,
                  dests,
                  showDests: true,
                  events: { after: handleUserMove },
                }
              : { free: false }
          }
          drawable={{
            enabled: true,
            visible: true,
            autoShapes: shapes ?? [],
          }}
        />
      </Box>
      <PromotionModal
        pendingMove={pendingMove}
        cancelMove={() => setPendingMove(null)}
        confirmMove={(promo) => {
          if (!pendingMove || !onMove) return;
          const move: NormalMove = { ...pendingMove, promotion: promo };
          setPendingMove(null);
          const result = onMove(makeUci(move), move);
          if (result === false) {
            scheduleSnapback();
          }
        }}
        turn={turn}
        orientation={orientation}
      />
    </Box>
  );
}

export function uciArrowShape(
  uci: string,
  brush: "green" | "blue" | "red" | "yellow" = "green",
): DrawShape | null {
  if (uci.length < 4) return null;
  const orig = uci.slice(0, 2) as Key;
  const dest = uci.slice(2, 4) as Key;
  return { orig, dest, brush };
}
