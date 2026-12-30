import {
  ActionIcon,
  Alert,
  Badge,
  Box,
  Button,
  Group,
  Loader,
  Paper,
  Progress,
  ScrollArea,
  SegmentedControl,
  Select,
  Stack,
  Table,
  Text,
  Title,
  Tooltip,
} from "@mantine/core";
import type { DrawShape } from "@lichess-org/chessground/draw";
import type { Key } from "@lichess-org/chessground/types";
import {
  IconArrowRight,
  IconBook,
  IconBrain,
  IconBulb,
  IconCheck,
  IconChevronLeft,
  IconChevronRight,
  IconPlayerSkipForward,
  IconRefresh,
  IconSchool,
  IconSparkles,
} from "@tabler/icons-react";
import { invoke } from "@tauri-apps/api/core";
import { INITIAL_FEN } from "chessops/fen";
import { useCallback, useEffect, useMemo, useState } from "react";
import { InteractiveChessBoard, uciArrowShape } from "./InteractiveChessBoard";

interface OpeningCourseSummary {
  family: string;
  defaultColor: string;
  isCurated: boolean;
  lineCount: number;
  tagline: string;
}

interface OpeningCourseStep {
  ply: number;
  mover: string; // "white" | "black"
  fenBefore: string;
  fenAfter: string;
  uci: string;
  san: string;
  callout: string; // e.g. "Pawn to c5"
  explanation: string;
  controlArrows: [string, string][];
}

interface OpeningCourseLine {
  id: string;
  eco: string;
  title: string;
  badge: string;
  summary: string;
  steps: OpeningCourseStep[];
}

interface OpeningStudyCourse {
  family: string;
  playerColor: string;
  tagline: string;
  lines: OpeningCourseLine[];
}

const REQUIRED_CLEAN_RUNS = 2;
const MASTERED_STORAGE_KEY = "learning-mastered-course-lines";
const SELECTED_COURSE_KEY = "learning-selected-course-family";

function loadMasteredSet(): Set<string> {
  try {
    const raw = localStorage.getItem(MASTERED_STORAGE_KEY);
    if (!raw) return new Set();
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? new Set(parsed.filter((x) => typeof x === "string")) : new Set();
  } catch {
    return new Set();
  }
}

export function OpeningCourseTrainer({
  initialFamily,
}: {
  initialFamily?: string | null;
}) {
  const [courses, setCourses] = useState<OpeningCourseSummary[]>([]);
  const [selectedFamily, setSelectedFamily] = useState<string>(
    () => initialFamily || localStorage.getItem(SELECTED_COURSE_KEY) || "Sicilian Defense",
  );
  const [playerColor, setPlayerColor] = useState<"white" | "black">("black");
  const [course, setCourse] = useState<OpeningStudyCourse | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [lineIndex, setLineIndex] = useState(0);
  const [phase, setPhase] = useState<"learn" | "practice" | "mastered">("learn");
  const [stepIndex, setStepIndex] = useState(0);
  const [cleanRuns, setCleanRuns] = useState(0);
  const [currentRunHadSlip, setCurrentRunHadSlip] = useState(false);
  const [showHint, setShowHint] = useState(false);
  const [feedback, setFeedback] = useState<{
    kind: "info" | "good" | "wrong";
    text: string;
  } | null>(null);
  const [masteredIds, setMasteredIds] = useState<Set<string>>(() => loadMasteredSet());

  // Sync external jump request from Learn Plan recommendations!
  useEffect(() => {
    if (initialFamily && initialFamily !== selectedFamily) {
      setSelectedFamily(initialFamily);
      localStorage.setItem(SELECTED_COURSE_KEY, initialFamily);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialFamily]);

  useEffect(() => {
    invoke<OpeningCourseSummary[]>("list_opening_courses")
      .then((list) => {
        setCourses(list);
        const match = list.find(
          (c) => c.family.toLowerCase() === selectedFamily.toLowerCase(),
        );
        if (match) {
          setPlayerColor(match.defaultColor === "black" ? "black" : "white");
        }
      })
      .catch((err) => setError(String(err)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const loadCourse = useCallback(
    async (family: string, colorOverride?: "white" | "black") => {
      if (!family) return;
      setLoading(true);
      setError(null);
      try {
        const result = await invoke<OpeningStudyCourse>("get_opening_course", {
          family,
          playerColor: colorOverride ?? null,
        });
        const resolvedColor = result.playerColor === "black" ? "black" : "white";
        setPlayerColor(resolvedColor);
        setCourse(result);
        setLineIndex(0);
        setPhase("learn");
        setStepIndex(0);
        setCleanRuns(0);
        setCurrentRunHadSlip(false);
        setShowHint(false);
        setFeedback(null);
      } catch (err) {
        setError(String(err));
      } finally {
        setLoading(false);
      }
    },
    [],
  );

  useEffect(() => {
    if (selectedFamily) {
      void loadCourse(selectedFamily);
    }
  }, [selectedFamily, loadCourse]);

  const currentLine: OpeningCourseLine | null = course?.lines[lineIndex] ?? null;
  const steps = currentLine?.steps ?? [];
  const currentStep: OpeningCourseStep | null = steps[stepIndex] ?? null;
  const prevStep: OpeningCourseStep | null = stepIndex > 0 ? steps[stepIndex - 1] : null;

  const startLineAtPhase = useCallback((nextIdx: number, nextPhase: "learn" | "practice") => {
    setLineIndex(nextIdx);
    setPhase(nextPhase);
    setStepIndex(0);
    setCleanRuns(0);
    setCurrentRunHadSlip(false);
    setShowHint(false);
    setFeedback(null);
  }, []);

  const markLineMastered = useCallback(
    (lineId: string) => {
      setMasteredIds((prev) => {
        const next = new Set(prev);
        next.add(lineId);
        localStorage.setItem(MASTERED_STORAGE_KEY, JSON.stringify([...next]));
        return next;
      });
    },
    [],
  );

  // Auto-play the opponent's book move whenever it's the opponent's turn in Learn or Practice!
  useEffect(() => {
    if (!currentLine || !currentStep || phase === "mastered") return;
    if (currentStep.mover === playerColor) return;

    const timer = window.setTimeout(() => {
      const nextIdx = stepIndex + 1;
      if (nextIdx < currentLine.steps.length) {
        setStepIndex(nextIdx);
      } else if (phase === "learn") {
        // Finished Learn phase on an opponent move -> transition into Practice Run 1!
        setPhase("practice");
        setStepIndex(0);
        setCleanRuns(0);
        setCurrentRunHadSlip(false);
        setShowHint(false);
        setFeedback({
          kind: "info",
          text: `Walkthrough complete! Now play the line from memory (${REQUIRED_CLEAN_RUNS} clean runs to master).`,
        });
      } else if (phase === "practice") {
        // Finished a recall run!
        if (currentRunHadSlip) {
          setStepIndex(0);
          setCurrentRunHadSlip(false);
          setShowHint(false);
          setFeedback({
            kind: "info",
            text: "Good recovery! Now let's do a clean run from move 1 with no hints or slips.",
          });
        } else {
          const updatedRuns = cleanRuns + 1;
          if (updatedRuns >= REQUIRED_CLEAN_RUNS) {
            setCleanRuns(updatedRuns);
            setPhase("mastered");
            markLineMastered(currentLine.id);
            setFeedback(null);
          } else {
            setCleanRuns(updatedRuns);
            setStepIndex(0);
            setCurrentRunHadSlip(false);
            setShowHint(false);
            setFeedback({
              kind: "good",
              text: `Clean recall ${updatedRuns} / ${REQUIRED_CLEAN_RUNS}! One more clean run to lock it into memory.`,
            });
          }
        }
      }
    }, 340);

    return () => window.clearTimeout(timer);
  }, [
    cleanRuns,
    currentLine,
    currentRunHadSlip,
    currentStep,
    markLineMastered,
    phase,
    playerColor,
    stepIndex,
  ]);

  const handleUserMove = (uci: string): boolean => {
    if (!currentLine || !currentStep || phase === "mastered") return false;
    if (currentStep.mover !== playerColor) return false;

    const expected = currentStep.uci;
    const isMatch =
      uci === expected ||
      (expected.length === 4 && uci.startsWith(expected)) ||
      (uci.length === 4 && expected.startsWith(uci));

    if (!isMatch) {
      if (phase === "learn") {
        setFeedback({
          kind: "wrong",
          text: `Follow the green arrow to learn this line first: ${currentStep.callout} (${currentStep.san}).`,
        });
      } else {
        setCurrentRunHadSlip(true);
        setCleanRuns(0);
        setShowHint(true);
        setFeedback({
          kind: "wrong",
          text: `Not quite — here theory plays ${currentStep.callout} (${currentStep.san}): ${currentStep.explanation}`,
        });
      }
      return false;
    }

    // Correct move!
    setShowHint(false);
    const nextIdx = stepIndex + 1;
    if (nextIdx < currentLine.steps.length) {
      setStepIndex(nextIdx);
      if (phase === "practice") {
        setFeedback({
          kind: "good",
          text: `Correct (${currentStep.san})! ${currentStep.explanation}`,
        });
      } else {
        setFeedback(null);
      }
    } else if (phase === "learn") {
      // Completed Learn walkthrough on player's final move -> start Practice!
      setStepIndex(nextIdx);
      window.setTimeout(() => {
        setPhase("practice");
        setStepIndex(0);
        setCleanRuns(0);
        setCurrentRunHadSlip(false);
        setShowHint(false);
        setFeedback({
          kind: "info",
          text: `Walkthrough complete! Now recall the line from memory (${REQUIRED_CLEAN_RUNS} clean runs to master).`,
        });
      }, 480);
    } else if (phase === "practice") {
      setStepIndex(nextIdx);
      window.setTimeout(() => {
        if (currentRunHadSlip) {
          setStepIndex(0);
          setCurrentRunHadSlip(false);
          setShowHint(false);
          setFeedback({
            kind: "info",
            text: "Nice finish! Now complete fresh clean runs with zero hints or slips to master it.",
          });
        } else {
          const updatedRuns = cleanRuns + 1;
          if (updatedRuns >= REQUIRED_CLEAN_RUNS) {
            setCleanRuns(updatedRuns);
            setPhase("mastered");
            markLineMastered(currentLine.id);
            setFeedback(null);
          } else {
            setCleanRuns(updatedRuns);
            setStepIndex(0);
            setCurrentRunHadSlip(false);
            setShowHint(false);
            setFeedback({
              kind: "good",
              text: `Clean recall ${updatedRuns} / ${REQUIRED_CLEAN_RUNS}! One more clean pass to lock it into memory.`,
            });
          }
        }
      }, 420);
    }
    return true;
  };

  const displayFen = useMemo(() => {
    if (!currentLine || currentLine.steps.length === 0) return INITIAL_FEN;
    if (phase === "mastered" || stepIndex >= currentLine.steps.length) {
      return currentLine.steps[currentLine.steps.length - 1].fenAfter;
    }
    return currentLine.steps[stepIndex].fenBefore;
  }, [currentLine, phase, stepIndex]);

  const lastMove = useMemo((): [Key, Key] | undefined => {
    if (!prevStep || prevStep.uci.length < 4) return undefined;
    return [prevStep.uci.slice(0, 2) as Key, prevStep.uci.slice(2, 4) as Key];
  }, [prevStep]);

  const boardShapes = useMemo((): DrawShape[] => {
    if (!currentStep || phase === "mastered") return [];
    if (currentStep.mover !== playerColor) return [];
    const shapes: DrawShape[] = [];

    if (phase === "learn" || showHint) {
      const mainArrow = uciArrowShape(currentStep.uci, "green");
      if (mainArrow) shapes.push(mainArrow);
    }
    if (phase === "learn") {
      for (const [orig, dest] of currentStep.controlArrows) {
        if (orig.length === 2 && dest.length === 2) {
          shapes.push({
            orig: orig as Key,
            dest: dest as Key,
            brush: "red",
          });
        }
      }
    }
    return shapes;
  }, [currentStep, phase, playerColor, showHint]);

  const selectOptions = useMemo(
    () =>
      courses.map((c) => ({
        value: c.family,
        label: c.isCurated
          ? `★ ${c.family} (${c.lineCount} lines)`
          : `${c.family} (${c.lineCount} lines)`,
      })),
    [courses],
  );

  const masteredInCourse = useMemo(
    () => (course?.lines ?? []).filter((l) => masteredIds.has(l.id)).length,
    [course?.lines, masteredIds],
  );

  const playerMovesTotal = useMemo(
    () => steps.filter((s) => s.mover === playerColor).length,
    [steps, playerColor],
  );
  const playerMovesDone = useMemo(
    () => steps.slice(0, stepIndex).filter((s) => s.mover === playerColor).length,
    [steps, stepIndex, playerColor],
  );

  return (
    <Stack gap="md">
      <Paper withBorder p="md" radius="md">
        <Group justify="space-between" align="flex-end" wrap="wrap" gap="md">
          <Select
            label="Choose an opening to learn & memorize"
            placeholder="Search 100+ openings (Sicilian, Ruy Lopez, London...)"
            searchable
            style={{ flex: 1, minWidth: 260 }}
            data={selectOptions}
            value={selectedFamily}
            onChange={(val) => {
              if (!val) return;
              setSelectedFamily(val);
              localStorage.setItem(SELECTED_COURSE_KEY, val);
            }}
          />
          <Stack gap={4}>
            <Text size="xs" fw={500}>
              Practice as
            </Text>
            <SegmentedControl
              size="xs"
              value={playerColor}
              onChange={(val) => {
                const c = val as "white" | "black";
                setPlayerColor(c);
                void loadCourse(selectedFamily, c);
              }}
              data={[
                { value: "white", label: "White" },
                { value: "black", label: "Black" },
              ]}
            />
          </Stack>
          <Stack gap={4} w={190}>
            <Group justify="space-between">
              <Text size="xs" c="dimmed">
                Course mastery
              </Text>
              <Text size="xs" fw={600}>
                {masteredInCourse} / {course?.lines.length ?? 0}
              </Text>
            </Group>
            <Progress
              value={
                course && course.lines.length > 0
                  ? (masteredInCourse / course.lines.length) * 100
                  : 0
              }
              color="teal"
              size="sm"
            />
          </Stack>
        </Group>
        {course?.tagline && (
          <Text size="xs" c="dimmed" mt="xs">
            {course.tagline}
          </Text>
        )}
      </Paper>

      {error && <Alert color="red">{error}</Alert>}
      {loading && (
        <Group justify="center" py="xl">
          <Loader />
        </Group>
      )}

      {!loading && course && currentLine && (
        <Group align="flex-start" gap="lg" wrap="wrap">
          <InteractiveChessBoard
            fen={displayFen}
            orientation={playerColor}
            interactive={
              phase !== "mastered" &&
              currentStep !== null &&
              currentStep.mover === playerColor
            }
            onMove={handleUserMove}
            shapes={boardShapes}
            lastMove={lastMove}
            maxWidth={460}
          />

          <Stack gap="sm" style={{ flex: 1, minWidth: 320 }}>
            <Paper withBorder p="md" radius="md">
              <Stack gap="sm">
                {/* Header strip: Phase badge + variation title + mode switch */}
                <Group justify="space-between" wrap="wrap" gap="xs">
                  <Group gap="xs">
                    {phase === "learn" ? (
                      <Badge color="cyan" variant="filled" leftSection={<IconBook size={12} />}>
                        Step 1 · Learn
                      </Badge>
                    ) : phase === "practice" ? (
                      <Badge color="grape" variant="filled" leftSection={<IconBrain size={12} />}>
                        Step 2 · Memorize ({cleanRuns}/{REQUIRED_CLEAN_RUNS})
                      </Badge>
                    ) : (
                      <Badge color="teal" variant="filled" leftSection={<IconCheck size={12} />}>
                        Mastered
                      </Badge>
                    )}
                    <Badge variant="light">{currentLine.eco}</Badge>
                    <Badge variant="outline" color="gray">
                      {currentLine.badge}
                    </Badge>
                  </Group>
                  <Text size="xs" c="dimmed" fw={600}>
                    Line #{lineIndex + 1} / {course.lines.length}
                  </Text>
                </Group>

                <div>
                  <Title order={4}>{currentLine.title}</Title>
                  <Text size="xs" c="dimmed">
                    {currentLine.summary}
                  </Text>
                </div>

                {/* Coach Speech Bubble */}
                <Paper
                  withBorder
                  p="md"
                  radius="md"
                  style={{
                    background: "var(--mantine-color-dark-6)",
                    borderColor:
                      phase === "learn"
                        ? "var(--mantine-color-cyan-8)"
                        : phase === "mastered"
                          ? "var(--mantine-color-teal-7)"
                          : "var(--mantine-color-grape-8)",
                  }}
                >
                  <Group align="flex-start" gap="sm" wrap="nowrap">
                    <Box
                      style={{
                        width: 36,
                        height: 36,
                        borderRadius: "50%",
                        flex: "0 0 auto",
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "center",
                        background:
                          phase === "learn"
                            ? "linear-gradient(180deg, #2ce6cf, #00998c)"
                            : phase === "mastered"
                              ? "linear-gradient(180deg, #72d684, #3b9450)"
                              : "linear-gradient(180deg, #b197fc, #7048e8)",
                        color: "#ffffff",
                        boxShadow: "0 2px 6px rgba(0,0,0,0.3)",
                      }}
                    >
                      {phase === "mastered" ? (
                        <IconSparkles size={20} />
                      ) : phase === "practice" ? (
                        <IconBrain size={20} />
                      ) : (
                        <IconSchool size={20} />
                      )}
                    </Box>

                    <Stack gap={6} style={{ flex: 1 }}>
                      {phase === "learn" && currentStep && (
                        <>
                          {currentStep.mover === playerColor ? (
                            <Text size="sm" lh={1.55}>
                              {currentStep.explanation}{" "}
                              <Box
                                component="span"
                                px={7}
                                py={2}
                                style={{
                                  borderRadius: 5,
                                  fontWeight: 700,
                                  background: "rgba(64, 192, 87, 0.22)",
                                  color: "#8ce99a",
                                  whiteSpace: "nowrap",
                                }}
                              >
                                {currentStep.callout}.
                              </Box>
                            </Text>
                          ) : (
                            <Text size="sm" c="dimmed" fs="italic">
                              Opponent plays {currentStep.san}...
                            </Text>
                          )}
                        </>
                      )}

                      {phase === "practice" && (
                        <>
                          <Text size="sm" fw={600}>
                            {prevStep
                              ? `Opponent played ${prevStep.san} — play your book move from memory!`
                              : "Play your opening move from memory!"}
                          </Text>
                          <Text size="xs" c="dimmed">
                            Move {playerMovesDone + 1} of {playerMovesTotal} · Clean runs:{" "}
                            <strong>
                              {cleanRuns} / {REQUIRED_CLEAN_RUNS}
                            </strong>
                            {currentRunHadSlip
                              ? " (hint/slip used — finish this run, then complete clean runs)"
                              : ""}
                          </Text>
                        </>
                      )}

                      {phase === "mastered" && (
                        <>
                          <Text size="sm" fw={700} c="teal.3">
                            Variation mastered! You recalled every move cleanly {REQUIRED_CLEAN_RUNS}{" "}
                            times in a row.
                          </Text>
                          <Text size="xs" c="dimmed">
                            Ready to move on to the next line in {course.family}, or drill this one
                            again anytime.
                          </Text>
                        </>
                      )}
                    </Stack>
                  </Group>
                </Paper>

                {feedback && (
                  <Alert
                    color={
                      feedback.kind === "good"
                        ? "teal"
                        : feedback.kind === "wrong"
                          ? "orange"
                          : "blue"
                    }
                    py="xs"
                  >
                    <Text size="xs">{feedback.text}</Text>
                  </Alert>
                )}

                {/* Move sequence progress strip */}
                <Paper withBorder p="xs" radius="sm">
                  <Text size="xs" ff="monospace" c="dimmed">
                    {steps.slice(0, stepIndex).length === 0
                      ? "Starting position"
                      : steps
                          .slice(0, stepIndex)
                          .map((s, idx) =>
                            idx % 2 === 0 ? `${idx / 2 + 1}. ${s.san}` : s.san,
                          )
                          .join(" ")}
                  </Text>
                </Paper>

                {/* Controls */}
                <Group justify="space-between" wrap="wrap" gap="xs">
                  <Group gap={6}>
                    {phase === "learn" && (
                      <>
                        <Tooltip label="Previous explanation">
                          <ActionIcon
                            variant="default"
                            size="md"
                            disabled={stepIndex === 0}
                            onClick={() => {
                              // Step back to previous player move.
                              let idx = stepIndex - 1;
                              while (idx > 0 && steps[idx]?.mover !== playerColor) {
                                idx -= 1;
                              }
                              setStepIndex(Math.max(0, idx));
                              setFeedback(null);
                            }}
                          >
                            <IconChevronLeft size={16} />
                          </ActionIcon>
                        </Tooltip>
                        <Tooltip label="Advance one move">
                          <ActionIcon
                            variant="default"
                            size="md"
                            disabled={stepIndex >= steps.length - 1}
                            onClick={() => {
                              setStepIndex((i) => Math.min(steps.length - 1, i + 1));
                              setFeedback(null);
                            }}
                          >
                            <IconChevronRight size={16} />
                          </ActionIcon>
                        </Tooltip>
                      </>
                    )}
                    <Button
                      size="xs"
                      variant="default"
                      leftSection={<IconRefresh size={14} />}
                      onClick={() =>
                        startLineAtPhase(lineIndex, phase === "practice" ? "practice" : "learn")
                      }
                    >
                      Restart
                    </Button>
                    {phase === "practice" && (
                      <Button
                        size="xs"
                        variant="light"
                        color="yellow"
                        leftSection={<IconBulb size={14} />}
                        disabled={showHint}
                        onClick={() => {
                          setShowHint(true);
                          setCurrentRunHadSlip(true);
                          setCleanRuns(0);
                          if (currentStep) {
                            setFeedback({
                              kind: "info",
                              text: `Hint: ${currentStep.callout} (${currentStep.san}) — ${currentStep.explanation}`,
                            });
                          }
                        }}
                      >
                        Hint
                      </Button>
                    )}
                  </Group>

                  <Group gap={6}>
                    {phase === "learn" && (
                      <Button
                        size="xs"
                        variant="light"
                        color="grape"
                        rightSection={<IconPlayerSkipForward size={14} />}
                        onClick={() => startLineAtPhase(lineIndex, "practice")}
                      >
                        Skip to Memorize
                      </Button>
                    )}
                    {phase === "practice" && (
                      <Button
                        size="xs"
                        variant="subtle"
                        onClick={() => startLineAtPhase(lineIndex, "learn")}
                      >
                        Review lesson
                      </Button>
                    )}
                    {phase === "mastered" && (
                      <>
                        <Button
                          size="xs"
                          variant="light"
                          onClick={() => startLineAtPhase(lineIndex, "practice")}
                        >
                          Practice again
                        </Button>
                        <Button
                          size="xs"
                          color="teal"
                          rightSection={<IconArrowRight size={14} />}
                          onClick={() =>
                            startLineAtPhase((lineIndex + 1) % course.lines.length, "learn")
                          }
                        >
                          Next variation
                        </Button>
                      </>
                    )}
                  </Group>
                </Group>
              </Stack>
            </Paper>

            {/* Variations List in Course */}
            <Paper withBorder p="xs" radius="md">
              <Group justify="space-between" mb={4} px={4}>
                <Text size="xs" fw={600}>
                  {course.family} Lines ({course.lines.length})
                </Text>
                <Text size="xs" c="dimmed">
                  Learn → {REQUIRED_CLEAN_RUNS}× clean recall
                </Text>
              </Group>
              <ScrollArea h={195}>
                <Table highlightOnHover verticalSpacing={5}>
                  <Table.Tbody>
                    {course.lines.map((line, idx) => {
                      const done = masteredIds.has(line.id);
                      const active = idx === lineIndex;
                      return (
                        <Table.Tr
                          key={line.id}
                          style={{
                            cursor: "pointer",
                            background: active ? "var(--mantine-color-dark-5)" : undefined,
                          }}
                          onClick={() => startLineAtPhase(idx, "learn")}
                        >
                          <Table.Td w={26}>
                            {done ? (
                              <IconCheck size={15} color="var(--mantine-color-teal-4)" />
                            ) : (
                              <Text size="xs" c="dimmed">
                                {idx + 1}
                              </Text>
                            )}
                          </Table.Td>
                          <Table.Td>
                            <Text size="xs" fw={active ? 700 : 500} lineClamp={1}>
                              {line.title}
                            </Text>
                          </Table.Td>
                          <Table.Td ta="right" w={95}>
                            <Badge size="xs" variant="light" color={done ? "teal" : "gray"}>
                              {line.badge}
                            </Badge>
                          </Table.Td>
                        </Table.Tr>
                      );
                    })}
                  </Table.Tbody>
                </Table>
              </ScrollArea>
            </Paper>
          </Stack>
        </Group>
      )}
    </Stack>
  );
}
