import { isNormal, makeUci, parseUci } from "chessops";
import { normalizeMove } from "chessops/chess";
import { moveEquals } from "chessops/util";
import { makeFen } from "chessops/fen";
import { makeSan } from "chessops/san";
import type { MoveAnalysis } from "@/bindings";
import { ANNOTATION_INFO, isBasicAnnotation } from "@/utils/annotation";
import { positionFromFen } from "@/utils/chessops";
import { getAnnotation, getWinChance, normalizeScore } from "@/utils/score";
import type { MoveClassification } from "@/utils/moveClassification";
import { createNode, type TreeNode, type TreeState } from "@/utils/treeReducer";

type Analysis = readonly (MoveAnalysis | undefined)[];

export interface ReportOptions {
    reportId?: string;
    showVariations: boolean;
    mainlineFens?: string[];
    updatedIndex?: number;
    streamed?: Analysis;
}

export function applyAnalysis(state: TreeState, analysis: Analysis, options?: ReportOptions) {
    if (options?.reportId && options.reportId !== state.report.id) return;

    const start = options?.updatedIndex ?? 0;
    const end =
        options?.updatedIndex === undefined
            ? analysis.length
            : Math.min(analysis.length, start + 3);
    let node = state.root;
    let parent: TreeNode | undefined;
    for (let ply = 0; node && ply < end; ply++) {
        if (options?.mainlineFens && options.mainlineFens[ply] !== node.fen) break;
        const result = analysis[ply];
        const alreadyGraded = options?.streamed && hasGradingContext(options.streamed, ply);
        if (
            ply >= start &&
            result?.best.length &&
            (!alreadyGraded || result.novelty || result.book_move)
        ) {
            const [position] = positionFromFen(node.fen);
            if (!position || position.isEnd()) break;
            state.dirty = true;
            node.score = result.best[0].score;

            if (!alreadyGraded && hasGradingContext(analysis, ply)) {
                gradeMove(state.report, node, parent, analysis, ply, options?.showVariations);
            }
            if (ply > 0 && hasGradingContext(analysis, ply)) {
                const prevBestUci = analysis[ply - 1]!.best[0]?.uciMoves[0];
                if (prevBestUci && parent) {
                    const [prevPos] = positionFromFen(parent.fen);
                    const parsedBest = parseUci(prevBestUci);
                    if (prevPos && parsedBest) {
                        try {
                            node.bestMove = {
                                uci: prevBestUci,
                                san: makeSan(prevPos, parsedBest),
                            };
                        } catch {
                            // Ignore invalid move from engine line
                        }
                    }
                }
                node.classification = classifyMove(
                    node,
                    parent,
                    analysis[ply - 1]!.best,
                    result,
                    node.generatedGrade,
                );
                // Keep generated basic NAG glyph consistent with classification so
                // `★ Nxf3+` never displays a conflicting trailing `!`.
                if (
                    node.classification === "best" &&
                    node.generatedGrade &&
                    node.generatedGrade !== "!!" &&
                    node.generatedGrade !== "!"
                ) {
                    node.annotations = node.annotations.filter((a) => a !== node.generatedGrade);
                    delete node.generatedGrade;
                }
                if (
                    node.classification === "best" &&
                    !state.report.manualGrades?.[ply] &&
                    node.annotations.some((a) => a === "!")
                ) {
                    node.classification = "great";
                }
            }
            if (result.novelty && !state.report.manualNovelties?.[ply]) {
                node.annotations.push("N");
            }
            node.annotations = [...new Set(node.annotations)].sort(
                (a, b) => ANNOTATION_INFO[a].nag - ANNOTATION_INFO[b].nag,
            );
        }
        parent = node;
        node = node.children[0];
    }
}

function classifyMove(
    node: TreeNode,
    parent: TreeNode | undefined,
    previousMoves: MoveAnalysis["best"],
    result: MoveAnalysis,
    grade?: TreeNode["generatedGrade"],
): MoveClassification {
    if (result.book_move) return "book";
    if (grade === "!!") return "brilliant";
    if (grade === "!") return "great";

    const color = node.halfMoves % 2 === 1 ? "white" : "black";
    if (!node.move || !parent || !previousMoves[0]) return "good";
    const [position] = positionFromFen(parent.fen);
    if (!position) return "good";
    const playedMove = makeUci(normalizeMove(position, node.move));
    const bestMove = previousMoves[0].uciMoves[0];
    if (playedMove === bestMove) return "best";

    const before = getWinChance(normalizeScore(previousMoves[0].score.value, color));
    const after = getWinChance(normalizeScore(result.best[0].score.value, color));
    const loss = Math.max(0, before - after);
    if (before >= 80 && after <= 50) return "miss";
    if (loss <= 1) return "excellent";
    if (loss <= 5) return "good";
    if (loss <= 10) return "inaccuracy";
    if (loss <= 20) return "mistake";
    return "blunder";
}

function hasGradingContext(results: Analysis, ply: number) {
    return Boolean(results[ply] && (ply < 1 || results[ply - 1]) && (ply < 2 || results[ply - 2]));
}

function gradeMove(
    report: TreeState["report"],
    node: TreeNode,
    parent: TreeNode | undefined,
    analysis: Analysis,
    ply: number,
    showVariations = false,
) {
    const result = analysis[ply]!;
    const previousMoves = analysis[ply - 1]?.best ?? [];
    const grade = getAnnotation(
        analysis[ply - 2]?.best[0]?.score.value ?? null,
        previousMoves[0]?.score.value ?? null,
        result.best[0].score.value,
        node.halfMoves % 2 === 1 ? "white" : "black",
        previousMoves,
        result.is_sacrifice,
        node.san || "",
    );
    if (node.generatedGrade) {
        node.annotations = node.annotations.filter((a) => a !== node.generatedGrade);
        delete node.generatedGrade;
    }
    if (!grade) return;
    if (!report.manualGrades?.[ply] && !node.annotations.some(isBasicAnnotation)) {
        node.annotations.push(grade);
        node.generatedGrade = grade;
    }
    const mistake = grade === "??" || grade === "?" || grade === "?!";
    if (showVariations && mistake && parent && previousMoves.length) {
        addVariation(parent, previousMoves[0].uciMoves);
    }
}

function addVariation(parent: TreeNode, moves: string[]) {
    const [position] = positionFromFen(parent.fen);
    if (!position) return;

    let node = parent;
    for (const uci of moves.slice(0, 10)) {
        const move = parseUci(uci);
        if (!move) {
            if (node === parent) return;
            continue;
        }
        if (node === parent && isNormal(move)) {
            if (parent.children.some((child) => child.move && moveEquals(child.move, move))) return;
        }
        const san = makeSan(position, move);
        position.play(move);
        const child = createNode({
            fen: makeFen(position.toSetup()),
            move,
            san,
            halfMoves: node.halfMoves + 1,
        });
        node.children.push(child);
        node = child;
    }
}
