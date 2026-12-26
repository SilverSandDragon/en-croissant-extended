import { Box, Tooltip } from "@mantine/core";
import type { Color, Square } from "chessops";
import type { CSSProperties } from "react";
import { MOVE_CLASS_INFO, type MoveClassification } from "@/utils/moveClassification";
import { squareToCoordinates } from "@/utils/chessops";

export function MoveClassBadge({
    classification,
    size = 15,
}: {
    classification: MoveClassification;
    size?: number;
}) {
    const info = MOVE_CLASS_INFO[classification];
    return (
        <Tooltip label={info.label} openDelay={250}>
            <Box
                component="span"
                aria-label={info.label}
                style={{
                    display: "inline-flex",
                    alignItems: "center",
                    justifyContent: "center",
                    flex: "0 0 auto",
                    width: size,
                    height: size,
                    borderRadius: "50%",
                    color: "white",
                    background: info.background,
                    fontSize: Math.max(9, size * 0.72),
                    fontWeight: 800,
                    lineHeight: 1,
                    verticalAlign: "middle",
                }}
            >
                {info.glyph}
            </Box>
        </Tooltip>
    );
}

export function MoveClassHint({
    classification,
    square,
    orientation,
}: {
    classification: MoveClassification;
    square: Square;
    orientation: Color;
}) {
    const { file, rank } = squareToCoordinates(square, orientation);
    const placement: CSSProperties = {
        position: "absolute",
        width: "12.5%",
        height: "12.5%",
        left: `${(file - 1) * 12.5}%`,
        bottom: `${(rank - 1) * 12.5}%`,
        pointerEvents: "none",
    };

    return (
        <Box style={placement}>
            <Box
                style={{
                    position: "absolute",
                    right: "3%",
                    top: "3%",
                    zIndex: 100,
                    filter: "drop-shadow(0 1px 1px rgb(0 0 0 / 35%))",
                }}
            >
                <MoveClassBadge classification={classification} size={24} />
            </Box>
        </Box>
    );
}

