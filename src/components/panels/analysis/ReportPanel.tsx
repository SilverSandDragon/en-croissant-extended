import {
  Button,
  Group,
  Paper,
  Progress,
  ScrollArea,
  SimpleGrid,
  Stack,
  Table,
  Text,
} from "@mantine/core";
import { IconMessageDots, IconPuzzle, IconRefresh, IconZoomCheck } from "@tabler/icons-react";
import equal from "fast-deep-equal";
import { useAtom, useAtomValue } from "jotai";
import { memo, useCallback, useContext, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useStore } from "zustand";
import { cancelReport } from "@/state/store/reports";
import EvalChart from "@/components/common/EvalChart";
import ProgressButton from "@/components/common/ProgressButton";
import { TreeStateContext } from "@/components/common/TreeStateContext";
import { activeTabAtom, currentReportModalOpenAtom } from "@/state/atoms";
import { MoveClassBadge } from "@/components/common/MoveClassMarker";
import { MOVE_CLASS_INFO, type MoveClassification } from "@/utils/moveClassification";
import { getGameStats } from "@/utils/chess";
import { generateAndApplyExplanations } from "@/utils/explainGame";

import ReportModal from "./ReportModal";
import { ReviewMistakesModal } from "./ReviewMistakesModal";

function ReportPanel() {
  const { t } = useTranslation();

  const activeTab = useAtomValue(activeTabAtom);

  const store = useContext(TreeStateContext)!;
  const root = useStore(store, (s) => s.root);
  const [reportingMode, setReportingMode] = useAtom(currentReportModalOpenAtom);

  const inProgress = useStore(store, (s) => s.report.inProgress);
  const reportId = useStore(store, (s) => s.report.id);
  const [explaining, setExplaining] = useState(false);
  const [reviewMistakesOpen, setReviewMistakesOpen] = useState(false);

  const stats = useMemo(() => getGameStats(root), [root]);

  const handleExplain = useCallback(async () => {
    setExplaining(true);
    try {
      await generateAndApplyExplanations(store);
    } finally {
      setExplaining(false);
    }
  }, [store]);

  const hasMoves = stats.totalMoves > 0;
  const hasScores = stats.evaluatedMoves > 0;
  const compact = hasScores && !inProgress;
  const action =
    hasScores && stats.evaluatedMoves === stats.totalMoves
      ? t("Board.Analysis.Regenerate")
      : t("Board.Analysis.GenerateReport");
  const hasAnnotations =
    Object.values(stats.whiteClassifications).some(Boolean) ||
    Object.values(stats.blackClassifications).some(Boolean) ||
    Object.values(stats.whiteAnnotations).some(Boolean) ||
    Object.values(stats.blackAnnotations).some(Boolean);

  const handleCancel = useCallback(() => {
    if (activeTab) cancelReport(activeTab);
  }, [activeTab]);

  const openReportingMode = useCallback(() => {
    setReportingMode(true);
  }, [setReportingMode]);

  const closeReportingMode = useCallback(() => {
    setReportingMode(false);
  }, [setReportingMode]);

  return (
    <ScrollArea offsetScrollbars>
      <ReportModal
        tab={activeTab!}
        reportingMode={reportingMode}
        closeReportingMode={closeReportingMode}
      />
      <ReviewMistakesModal
        opened={reviewMistakesOpen}
        onClose={() => setReviewMistakesOpen(false)}
        store={store}
      />
      <Stack mb="lg" gap="xs" mr="xs">
        <Group justify="space-between" gap={4}>
          {compact && (
            <Text size="xs" c="dimmed">
              {t("Board.Analysis.Coverage", {
                evaluated: stats.evaluatedMoves,
                total: stats.totalMoves,
              })}
            </Text>
          )}
          <Group gap={6} style={{ width: compact ? "auto" : "100%" }}>
            {compact && (
              <>
                <Button
                  size="xs"
                  variant="light"
                  color="teal"
                  leftSection={<IconPuzzle size={14} />}
                  onClick={() => setReviewMistakesOpen(true)}
                >
                  Review mistakes
                </Button>
                <Button
                  size="xs"
                  variant="light"
                  loading={explaining}
                  leftSection={<IconMessageDots size={14} />}
                  onClick={() => void handleExplain()}
                >
                  Explain moves
                </Button>
              </>
            )}
            <div style={{ width: compact ? "auto" : "100%" }}>
              <ProgressButton
                compact={compact}
                key={reportId}
                id={reportId ?? `report_${activeTab}`}
                redoable
                disabled={!hasMoves}
                leftIcon={compact ? <IconRefresh size={14} /> : <IconZoomCheck size={14} />}
                onClick={openReportingMode}
                onCancel={handleCancel}
                initInstalled={false}
                labels={{
                  action,
                  completed: action,
                  inProgress: t("Board.Analysis.GeneratingReport"),
                }}
                inProgress={inProgress}
              />
            </div>
          </Group>
        </Group>
        {hasScores && (
          <SimpleGrid cols={2} spacing="xs">
            <AccuracyCard side="white" accuracy={stats.whiteAccuracy} cpl={stats.whiteCPL} />
            <AccuracyCard side="black" accuracy={stats.blackAccuracy} cpl={stats.blackCPL} />
          </SimpleGrid>
        )}

        {hasScores || inProgress ? (
          <Paper withBorder p="sm">
            <EvalChart isAnalysing={inProgress} />
          </Paper>
        ) : (
          <Paper withBorder p="lg">
            <Stack align="center" gap="xs" c="dimmed">
              <IconZoomCheck size={32} aria-hidden />
              <Text size="sm" ta="center">
                {t("Board.Analysis.ReportHint")}
              </Text>
            </Stack>
          </Paper>
        )}

        {(hasScores || hasAnnotations) && <GameStats {...stats} />}
      </Stack>
    </ScrollArea>
  );
}

type Stats = ReturnType<typeof getGameStats>;
type Side = "white" | "black";

const GameStats = memo(
  function GameStats({ whiteClassifications, blackClassifications, phaseAccuracy }: Stats) {
    const { t } = useTranslation();
    const classes: MoveClassification[] = [
      "brilliant", "great", "best", "excellent", "good", "book", "inaccuracy", "mistake", "miss", "blunder",
    ];

    return (
      <Paper withBorder px="xs" py={4}>
        <Table verticalSpacing={3} horizontalSpacing={4}>
          <Table.Thead>
            <Table.Tr>
              <Table.Th>{t("Board.Analysis.MoveQuality")}</Table.Th>
              <Table.Th ta="center" w="23%">
                {t("Common.WHITE")}
              </Table.Th>
              <Table.Th ta="center" w="23%">
                {t("Common.BLACK")}
              </Table.Th>
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {classes.map((classification) => {
                const { label } = MOVE_CLASS_INFO[classification];
                const active = whiteClassifications[classification] + blackClassifications[classification] > 0;
                return (
                  <Table.Tr key={classification}>
                    <Table.Th scope="row">
                      <Group gap="xs" wrap="nowrap">
                        <MoveClassBadge classification={classification} size={20} />
                        <Text
                          size="sm"
                          c={active ? undefined : "dimmed"}
                          style={{ overflowWrap: "anywhere" }}
                        >
                          {label}
                        </Text>
                      </Group>
                    </Table.Th>
                    {(["white", "black"] as const).map((side) => {
                      const count = (side === "white" ? whiteClassifications : blackClassifications)[
                        classification
                      ];
                      const player = side === "white" ? t("Common.WHITE") : t("Common.BLACK");
                      return (
                        <Table.Td key={side} ta="center">
                          {count ? (
                            <Text
                              size="xs"
                              ta="center"
                              p={4}
                              style={{ borderRadius: 4, background: `color-mix(in srgb, ${MOVE_CLASS_INFO[classification].background} 24%, transparent)` }}
                              aria-label={`${player}, ${label}, ${count}`}
                            >
                              {count}
                            </Text>
                          ) : (
                            <Text size="sm" c="dimmed" lh="1.875rem">
                              0
                            </Text>
                          )}
                        </Table.Td>
                      );
                    })}
                  </Table.Tr>
                );
              })}
            <Table.Tr>
              <Table.Th scope="row" colSpan={3} pt="sm">
                <Text size="sm" fw={600}>{t("Board.Analysis.AccuracyByPhase", "Accuracy by phase")}</Text>
              </Table.Th>
            </Table.Tr>
            {(["opening", "middlegame", "endgame"] as const).map((phase) => (
              <Table.Tr key={phase}>
                <Table.Th scope="row">
                  <Text size="sm">{t(`Board.Analysis.${phase === "middlegame" ? "Middlegame" : phase === "endgame" ? "Endgame" : "Opening"}`)}</Text>
                </Table.Th>
                {(["white", "black"] as const).map((side) => {
                  const accuracy = phaseAccuracy[phase][side];
                  return (
                    <Table.Td key={side} ta="center">
                      <Text size="sm" c={Number.isFinite(accuracy) ? undefined : "dimmed"}>
                        {Number.isFinite(accuracy) ? `${accuracy.toFixed(1)}%` : "—"}
                      </Text>
                    </Table.Td>
                  );
                })}
              </Table.Tr>
            ))}
          </Table.Tbody>
        </Table>
      </Paper>
    );
  },
  (prev, next) =>
    equal(prev.phaseAccuracy, next.phaseAccuracy) &&
    equal(prev.whiteClassifications, next.whiteClassifications) &&
    equal(prev.blackClassifications, next.blackClassifications),
);

function AccuracyCard({ side, cpl, accuracy }: { side: Side; cpl: number; accuracy: number }) {
  const { t } = useTranslation();
  const player = side === "white" ? t("Common.WHITE") : t("Common.BLACK");
  return (
    <Paper withBorder p="xs">
      <Stack gap={4}>
        <Group gap={6}>
          <span
            aria-hidden
            style={{
              background: side,
              border: "1px solid var(--mantine-color-gray-6)",
              width: 12,
              height: 12,
              borderRadius: "50%",
            }}
          />
          <Text size="sm" fw={600}>
            {player}
          </Text>
        </Group>
        {Number.isFinite(accuracy) ? (
          <>
            <Group gap={4} align="baseline">
              <Text size="lg" fw={700} lh={1}>
                {accuracy.toFixed(1)}%
              </Text>
              <Text size="xs" c="dimmed">
                {t("Board.Analysis.Accuracy")}
              </Text>
            </Group>
            <Progress
              size="xs"
              value={accuracy}
              aria-label={`${player} ${t("Board.Analysis.Accuracy")}`}
            />
            <Text size="xs" c="dimmed">
              {cpl.toFixed(1)} ACPL
            </Text>
          </>
        ) : (
          <Text size="sm" c="dimmed">
            {t("Board.Analysis.InsufficientData")}
          </Text>
        )}
      </Stack>
    </Paper>
  );
}
export default ReportPanel;
