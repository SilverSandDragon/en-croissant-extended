import { Box, Tooltip } from "@mantine/core";
import type { Color, Square } from "chessops";
import { type CSSProperties, useId } from "react";
import { MOVE_CLASS_INFO, type MoveClassification } from "@/utils/moveClassification";
import { squareToCoordinates } from "@/utils/chessops";

function MoveClassGlyph({ classification }: { classification: MoveClassification }) {
    switch (classification) {
        case "brilliant":
            return (
                <>
                    <path
                        d="M12.1 8.3 V17.9 M19.9 8.3 V17.9"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="3.2"
                        strokeLinecap="round"
                    />
                    <circle cx="12.1" cy="23.0" r="1.85" fill="currentColor" />
                    <circle cx="19.9" cy="23.0" r="1.85" fill="currentColor" />
                </>
            );
        case "great":
            return (
                <>
                    <path
                        d="M16 8.1 V18.1"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="3.5"
                        strokeLinecap="round"
                    />
                    <circle cx="16" cy="23.3" r="1.95" fill="currentColor" />
                </>
            );
        case "best":
            return (
                <path
                    d="M16 7.9 L18.3 13.1 L24.0 13.6 L19.65 17.35 L20.95 22.95 L16 19.95 L11.05 22.95 L12.35 17.35 L8.0 13.6 L13.7 13.1 Z"
                    fill="currentColor"
                    stroke="currentColor"
                    strokeWidth="1.25"
                    strokeLinejoin="round"
                />
            );
        case "excellent":
            return (
                <>
                    <rect x="7.6" y="14.5" width="3.5" height="9.1" rx="1.35" fill="currentColor" />
                    <path
                        d="M12.8 14.6 L15.35 9.15 C15.85 8.1 17.2 7.9 17.95 8.65 C18.45 9.2 18.55 10.1 18.25 11.0 L17.45 13.55 H22.05 C23.55 13.55 24.55 14.75 24.25 16.2 L23.15 21.55 C22.85 22.85 21.8 23.6 20.5 23.6 H13.8 C13.25 23.6 12.8 23.15 12.8 22.6 Z"
                        fill="currentColor"
                    />
                </>
            );
        case "good":
            return (
                <path
                    d="M9.6 16.5 L14.1 21.0 L22.7 11.3"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="3.45"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                />
            );
        case "book":
            return (
                <>
                    <path
                        d="M16 11.1 C14.2 9.9 11.2 9.6 8.5 10.3 V21.4 C11.2 20.7 14.2 21.0 16 22.3 M16 11.1 C17.8 9.9 20.8 9.6 23.5 10.3 V21.4 C20.8 20.7 17.8 21.0 16 22.3 M16 11.2 V22.2"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2.35"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                    />
                </>
            );
        case "inaccuracy":
            return (
                <>
                    <path
                        d="M9.3 11.4 C9.3 9.4 10.8 8.2 12.6 8.2 C14.5 8.2 15.8 9.4 15.8 11.1 C15.8 12.5 14.9 13.3 13.7 14.1 C12.8 14.7 12.5 15.4 12.5 16.6 V17.2"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2.7"
                        strokeLinecap="round"
                    />
                    <circle cx="12.5" cy="22.3" r="1.65" fill="currentColor" />
                    <path
                        d="M20.7 8.5 V17.2"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2.85"
                        strokeLinecap="round"
                    />
                    <circle cx="20.7" cy="22.3" r="1.65" fill="currentColor" />
                </>
            );
        case "mistake":
            return (
                <>
                    <path
                        d="M12.0 11.5 C12.0 9.1 13.8 7.8 16.2 7.8 C18.7 7.8 20.4 9.2 20.4 11.3 C20.4 13.0 19.3 14.0 17.7 15.0 C16.5 15.8 16.0 16.6 16.0 17.9 V18.3"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="3.2"
                        strokeLinecap="round"
                    />
                    <circle cx="16.0" cy="23.3" r="1.95" fill="currentColor" />
                </>
            );
        case "miss":
            return (
                <path
                    d="M10.9 10.9 L21.1 21.1 M21.1 10.9 L10.9 21.1"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="3.5"
                    strokeLinecap="round"
                />
            );
        case "blunder":
            return (
                <>
                    <path
                        d="M8.8 11.4 C8.8 9.5 10.2 8.3 11.9 8.3 C13.7 8.3 14.9 9.5 14.9 11.1 C14.9 12.5 14.0 13.3 12.9 14.1 C12.1 14.7 11.8 15.4 11.8 16.6 V17.2 M17.4 11.4 C17.4 9.5 18.8 8.3 20.5 8.3 C22.3 8.3 23.5 9.5 23.5 11.1 C23.5 12.5 22.6 13.3 21.5 14.1 C20.7 14.7 20.4 15.4 20.4 16.6 V17.2"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2.55"
                        strokeLinecap="round"
                    />
                    <circle cx="11.8" cy="22.3" r="1.6" fill="currentColor" />
                    <circle cx="20.4" cy="22.3" r="1.6" fill="currentColor" />
                </>
            );
    }
}

export function MoveClassBadge({
    classification,
    size = 16,
    withTooltip = true,
    bordered = false,
}: {
    classification: MoveClassification;
    size?: number;
    withTooltip?: boolean;
    bordered?: boolean;
}) {
    const info = MOVE_CLASS_INFO[classification];
    const uid = useId().replace(/:/g, "");
    const gradId = `mc-grad-${classification}-${uid}`;

    const badge = (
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
                verticalAlign: "middle",
                lineHeight: 1,
                boxShadow: bordered
                    ? "0 2px 5px rgba(0, 0, 0, 0.42), 0 0 0 1.5px rgba(255, 255, 255, 0.88)"
                    : "0 1px 2px rgba(0, 0, 0, 0.25)",
            }}
        >
            <svg
                viewBox="0 0 32 32"
                width={size}
                height={size}
                style={{ display: "block", overflow: "visible" }}
                aria-hidden="true"
            >
                <defs>
                    <linearGradient id={gradId} x1="0%" y1="0%" x2="0%" y2="100%">
                        <stop offset="0%" stopColor={info.gradientTop} />
                        <stop offset="100%" stopColor={info.gradientBottom} />
                    </linearGradient>
                </defs>
                <circle cx="16" cy="16" r="15.2" fill={`url(#${gradId})`} />
                <circle
                    cx="16"
                    cy="16"
                    r="14.4"
                    fill="none"
                    stroke="rgba(255, 255, 255, 0.28)"
                    strokeWidth="1.2"
                />
                <g opacity="0.22" transform="translate(0, 0.9)" style={{ color: "#000000" }}>
                    <MoveClassGlyph classification={classification} />
                </g>
                <g style={{ color: "#ffffff" }}>
                    <MoveClassGlyph classification={classification} />
                </g>
            </svg>
        </Box>
    );

    if (!withTooltip) {
        return badge;
    }
    return (
        <Tooltip label={info.label} openDelay={250} withArrow>
            {badge}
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
                    right: "-5%",
                    top: "-5%",
                    zIndex: 100,
                }}
            >
                <MoveClassBadge
                    classification={classification}
                    size={25}
                    withTooltip={false}
                    bordered
                />
            </Box>
        </Box>
    );
}
