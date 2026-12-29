/**
 * Published Elo benchmark reference data for Advanced Stats grades & peer comparisons.
 *
 * Source notes (honest provenance — no fabricated values):
 * - Phase ACPL bands (Overall, Opening, Middlegame, Endgame) come from published
 *   Lichess Open Database analyses (blackboxchess.app, chessvox.com).
 * - Typical Rapid / Blitz accuracy ranges come from published community summaries
 *   (kingchess.io). Note: Chess.com CAPS2 percentages typically read higher than
 *   Lichess/En Croissant's harmonic-mean accuracy formula, so ACPL is used as the
 *   primary apples-to-apples grading metric.
 * - No global public peer tables exist for tactical motif conversion rates, exact
 *   opening-book lengths (which depend on the chosen ECO TSV), or custom strategy
 *   proxies; those rows intentionally display "—" for Peers instead of guesses.
 */

export type PeerBand = {
  id: string;
  label: string;
  minElo: number;
  maxElo: number;
  overallAcpl: number;
  openingAcpl: number;
  middlegameAcpl: number;
  endgameAcpl: number;
  rapidAccuracyPct: number;
  blitzAccuracyPct: number;
};

export const PEER_BENCHMARKS: PeerBand[] = [
  {
    id: "u800",
    label: "Under 800",
    minElo: 0,
    maxElo: 799,
    overallAcpl: 78,
    openingAcpl: 66,
    middlegameAcpl: 97,
    endgameAcpl: 67,
    rapidAccuracyPct: 68,
    blitzAccuracyPct: 62,
  },
  {
    id: "800-999",
    label: "800 – 999",
    minElo: 800,
    maxElo: 999,
    overallAcpl: 68,
    openingAcpl: 53,
    middlegameAcpl: 84,
    endgameAcpl: 61,
    rapidAccuracyPct: 72,
    blitzAccuracyPct: 66,
  },
  {
    id: "1000-1199",
    label: "1000 – 1199",
    minElo: 1000,
    maxElo: 1199,
    overallAcpl: 66,
    openingAcpl: 47,
    middlegameAcpl: 82,
    endgameAcpl: 62,
    rapidAccuracyPct: 74,
    blitzAccuracyPct: 68,
  },
  {
    id: "1200-1399",
    label: "1200 – 1399",
    minElo: 1200,
    maxElo: 1399,
    overallAcpl: 61,
    openingAcpl: 42,
    middlegameAcpl: 75,
    endgameAcpl: 59,
    rapidAccuracyPct: 77,
    blitzAccuracyPct: 71,
  },
  {
    id: "1400-1599",
    label: "1400 – 1599",
    minElo: 1400,
    maxElo: 1599,
    overallAcpl: 57,
    openingAcpl: 38,
    middlegameAcpl: 70,
    endgameAcpl: 57,
    rapidAccuracyPct: 80,
    blitzAccuracyPct: 74,
  },
  {
    id: "1600-1799",
    label: "1600 – 1799",
    minElo: 1600,
    maxElo: 1799,
    overallAcpl: 52,
    openingAcpl: 34,
    middlegameAcpl: 63,
    endgameAcpl: 52,
    rapidAccuracyPct: 83,
    blitzAccuracyPct: 77,
  },
  {
    id: "1800-1999",
    label: "1800 – 1999",
    minElo: 1800,
    maxElo: 1999,
    overallAcpl: 49,
    openingAcpl: 32,
    middlegameAcpl: 58,
    endgameAcpl: 51,
    rapidAccuracyPct: 85,
    blitzAccuracyPct: 80,
  },
  {
    id: "2000-2199",
    label: "2000 – 2199",
    minElo: 2000,
    maxElo: 2199,
    overallAcpl: 44,
    openingAcpl: 27,
    middlegameAcpl: 53,
    endgameAcpl: 47,
    rapidAccuracyPct: 88,
    blitzAccuracyPct: 83,
  },
  {
    id: "2200+",
    label: "2200+",
    minElo: 2200,
    maxElo: 9999,
    overallAcpl: 43,
    openingAcpl: 25,
    middlegameAcpl: 50,
    endgameAcpl: 44,
    rapidAccuracyPct: 90,
    blitzAccuracyPct: 86,
  },
];

export function findPeerBandForElo(elo: number | null | undefined): PeerBand {
  if (elo == null || !Number.isFinite(elo)) {
    return PEER_BENCHMARKS[3]; // 1200–1399 neutral default
  }
  const rounded = Math.round(elo);
  return (
    PEER_BENCHMARKS.find((b) => rounded >= b.minElo && rounded <= b.maxElo) ??
    PEER_BENCHMARKS[PEER_BENCHMARKS.length - 1]
  );
}

import type { MoveClassification } from "@/utils/moveClassification";

export type StatGrade = {
  classification: MoveClassification;
  label: string;
};

/** Lower ACPL is better.
 *  - `!!` / `!` = clearly better than peers
 *  - `★` (Best) = on par with peers
 *  - `excellent` / `good` / `?!` / `?` / `??` = progressively worse than peers
 */
export function gradeFromAcpl(
  actualAcpl: number | null | undefined,
  peerAcpl: number | null | undefined,
): StatGrade | null {
  if (
    actualAcpl == null ||
    peerAcpl == null ||
    !Number.isFinite(actualAcpl) ||
    !Number.isFinite(peerAcpl)
  ) {
    return null;
  }
  const diff = actualAcpl - peerAcpl; // negative = better than peers
  if (diff <= -15) {
    return {
      classification: "brilliant",
      label: `Far above peers (${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
    };
  }
  if (diff <= -7) {
    return {
      classification: "great",
      label: `Better than peers (${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
    };
  }
  if (diff <= 3) {
    return {
      classification: "best",
      label: `On par with peers (${diff >= 0 ? "+" : ""}${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
    };
  }
  if (diff <= 8) {
    return {
      classification: "excellent",
      label: `Slightly below peers (+${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
    };
  }
  if (diff <= 14) {
    return {
      classification: "good",
      label: `Below peers (+${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
    };
  }
  if (diff <= 22) {
    return {
      classification: "inaccuracy",
      label: `Well below peers (+${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
    };
  }
  if (diff <= 32) {
    return {
      classification: "mistake",
      label: `Much worse than peers (+${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
    };
  }
  return {
    classification: "blunder",
    label: `Far worse than peers (+${diff.toFixed(1)} ACPL vs ~${peerAcpl})`,
  };
}

/** Higher accuracy % is better (used for Opening family accuracy when ACPL isn't stored). */
export function gradeFromAccuracy(
  actualPct: number | null | undefined,
  peerPct: number | null | undefined,
): StatGrade | null {
  if (
    actualPct == null ||
    peerPct == null ||
    !Number.isFinite(actualPct) ||
    !Number.isFinite(peerPct)
  ) {
    return null;
  }
  const diff = actualPct - peerPct; // positive = better than peers
  if (diff >= 8) {
    return {
      classification: "brilliant",
      label: `Far above peers (+${diff.toFixed(1)}% vs ~${peerPct}%)`,
    };
  }
  if (diff >= 4) {
    return {
      classification: "great",
      label: `Better than peers (+${diff.toFixed(1)}% vs ~${peerPct}%)`,
    };
  }
  if (diff >= -1) {
    return {
      classification: "best",
      label: `On par with peers (${diff >= 0 ? "+" : ""}${diff.toFixed(1)}% vs ~${peerPct}%)`,
    };
  }
  if (diff >= -3) {
    return {
      classification: "excellent",
      label: `Slightly below peers (${diff.toFixed(1)}% vs ~${peerPct}%)`,
    };
  }
  if (diff >= -6) {
    return {
      classification: "good",
      label: `Below peers (${diff.toFixed(1)}% vs ~${peerPct}%)`,
    };
  }
  if (diff >= -10) {
    return {
      classification: "inaccuracy",
      label: `Well below peers (${diff.toFixed(1)}% vs ~${peerPct}%)`,
    };
  }
  if (diff >= -16) {
    return {
      classification: "mistake",
      label: `Much worse than peers (${diff.toFixed(1)}% vs ~${peerPct}%)`,
    };
  }
  return {
    classification: "blunder",
    label: `Far worse than peers (${diff.toFixed(1)}% vs ~${peerPct}%)`,
  };
}

export function peerAccuracyForTimeControl(band: PeerBand, timeControl: string): number {
  if (timeControl === "bullet" || timeControl === "blitz") {
    return band.blitzAccuracyPct;
  }
  return band.rapidAccuracyPct;
}
