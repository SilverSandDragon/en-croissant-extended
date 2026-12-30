import {
  ActionIcon,
  Collapse,
  Divider,
  Group,
  ScrollArea,
  Stack,
  Text,
  Tooltip,
  useMantineTheme,
} from "@mantine/core";
import { IconChevronDown } from "@tabler/icons-react";
import { atom, useAtom } from "jotai";
import { memo, useContext } from "react";
import { useTranslation } from "react-i18next";
import { useStore } from "zustand";
import { MoveClassBadge } from "@/components/common/MoveClassMarker";
import { TreeStateContext } from "@/components/common/TreeStateContext";
import { ANNOTATION_INFO, type Annotation, isBasicAnnotation } from "@/utils/annotation";
import { MOVE_CLASS_INFO, type MoveClassification } from "@/utils/moveClassification";
import { getNodeAtPath } from "@/utils/treeReducer";
import AnnotationEditor from "./AnnotationEditor";

const CLASS_ORDER: MoveClassification[] = [
  "brilliant",
  "great",
  "best",
  "excellent",
  "good",
  "book",
  "inaccuracy",
  "mistake",
  "miss",
  "blunder",
];

const ClassButton = memo(function ClassButton({
  currentClass,
  classification,
}: {
  currentClass?: MoveClassification;
  classification: MoveClassification;
}) {
  const store = useContext(TreeStateContext)!;
  const setClassification = useStore(store, (s) => s.setClassification);
  const info = MOVE_CLASS_INFO[classification];
  const isActive = currentClass === classification;
  return (
    <Tooltip label={info.label} position="bottom" withArrow>
      <ActionIcon
        onClick={() => setClassification(classification)}
        variant={isActive ? "light" : "default"}
        color={isActive ? info.color : "gray"}
        size="lg"
        radius="md"
        aria-label={info.label}
        aria-pressed={isActive}
        style={{
          height: 36,
          transition: "transform 120ms ease, box-shadow 120ms ease, border-color 120ms ease",
          ...(isActive
            ? {
                background: `color-mix(in srgb, ${info.background} 20%, transparent)`,
                borderColor: info.background,
                boxShadow: `0 0 0 1px ${info.background}, 0 2px 8px color-mix(in srgb, ${info.background} 26%, transparent)`,
              }
            : undefined),
        }}
      >
        <MoveClassBadge classification={classification} size={22} withTooltip={false} />
      </ActionIcon>
    </Tooltip>
  );
});

const SymbolButton = memo(function SymbolButton({
  curAnnotations,
  annotation,
}: {
  curAnnotations: Annotation[];
  annotation: Annotation;
}) {
  const { t } = useTranslation();

  const store = useContext(TreeStateContext)!;
  const setAnnotation = useStore(store, (s) => s.setAnnotation);
  const { translationKey, name, color } = ANNOTATION_INFO[annotation];
  const isActive = curAnnotations.includes(annotation);
  const theme = useMantineTheme();
  return (
    <Tooltip label={translationKey ? t(`Annotate.${translationKey}`) : name} position="bottom">
      <ActionIcon
        onClick={() => setAnnotation(annotation)}
        variant={isActive ? "filled" : "default"}
        color={isBasicAnnotation(annotation) ? color : theme.primaryColor}
      >
        <Text>{annotation}</Text>
      </ActionIcon>
    </Tooltip>
  );
});

const showMoreSymbolsAtom = atom(false);

const BASIC = ["!!", "!", "!?", "?!", "?", "??"] as const;
const ADVANTAGE = ["+-", "±", "⩲", "=", "∞", "⩱", "∓", "-+"] as const;
const EXTRA = ["N", "↑↑", "↑", "→", "⇆", "=∞", "⊕", "∆", "□", "⨀", "⊗"] as const;

function AnnotationPanel() {
  const store = useContext(TreeStateContext)!;
  const root = useStore(store, (s) => s.root);
  const position = useStore(store, (s) => s.position);
  const currentNode = getNodeAtPath(root, position);
  const [showMoreSymbols, setShowMoreSymbols] = useAtom(showMoreSymbolsAtom);

  return (
    <Stack h="100%" gap={0} py="sm">
      <Stack gap={0}>
        <Group grow gap={4} px="sm">
          {CLASS_ORDER.map((classification) => (
            <ClassButton
              key={classification}
              currentClass={currentNode.classification}
              classification={classification}
            />
          ))}
        </Group>
        <Divider
          label={
            <ActionIcon
              mx="auto"
              onClick={() => setShowMoreSymbols(!showMoreSymbols)}
              color="dimmed"
              style={{
                transition: "transform 0.2s",
                transform: showMoreSymbols ? "rotate(180deg)" : "rotate(0deg)",
              }}
            >
              <IconChevronDown size="1rem" />
            </ActionIcon>
          }
        />
      </Stack>

      <Collapse expanded={showMoreSymbols} px="sm">
        <Stack mb="md">
          <Group grow>
            {BASIC.map((annotation) => (
              <SymbolButton
                key={annotation}
                curAnnotations={currentNode.annotations}
                annotation={annotation}
              />
            ))}
          </Group>
          <Group grow>
            {ADVANTAGE.map((annotation) => (
              <SymbolButton
                key={annotation}
                curAnnotations={currentNode.annotations}
                annotation={annotation}
              />
            ))}
          </Group>
          <Group grow>
            {EXTRA.map((annotation) => (
              <SymbolButton
                key={annotation}
                curAnnotations={currentNode.annotations}
                annotation={annotation}
              />
            ))}
          </Group>
        </Stack>
      </Collapse>

      <ScrollArea offsetScrollbars pl="sm">
        <AnnotationEditor />
      </ScrollArea>
    </Stack>
  );
}

export default AnnotationPanel;
