import { Box, Group, Slider, Text } from "@mantine/core";
import { useAtom } from "jotai";
import { useEffect, useState } from "react";
import { fontSizeAtom } from "@/state/atoms";

export default function FontSizeSlider() {
  const [fontSize, setFontSize] = useAtom(fontSizeAtom);
  const [tempFontSize, setTempFontSize] = useState(fontSize);

  useEffect(() => {
    setTempFontSize(fontSize);
  }, [fontSize]);

  return (
    <Box w="15rem">
      <Slider
        min={50}
        max={200}
        step={10}
        value={tempFontSize}
        label={(value) => `${value}%`}
        onChange={(value) => {
          setTempFontSize(value as number);
        }}
        onChangeEnd={setFontSize}
      />
      <Group justify="space-between" mt={4}>
        {["50%", "100%", "150%", "200%"].map((label) => (
          <Text key={label} size="xs" c="dimmed">
            {label}
          </Text>
        ))}
      </Group>
    </Box>
  );
}
