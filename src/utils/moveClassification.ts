export type MoveClassification =
    | "book"
    | "best"
    | "excellent"
    | "good"
    | "brilliant"
    | "great"
    | "inaccuracy"
    | "mistake"
    | "miss"
    | "blunder";

export const MOVE_CLASS_INFO: Record<
    MoveClassification,
    {
        label: string;
        color: string;
        glyph: string;
        background: string;
        gradientTop: string;
        gradientBottom: string;
    }
> = {
    brilliant: {
        label: "Brilliant",
        color: "cyan",
        glyph: "!!",
        background: "#14c2b3",
        gradientTop: "#2ce6cf",
        gradientBottom: "#00998c",
    },
    great: {
        label: "Great Move",
        color: "blue",
        glyph: "!",
        background: "#4e8fe8",
        gradientTop: "#70b5ff",
        gradientBottom: "#316fd6",
    },
    best: {
        label: "Best Move",
        color: "lime",
        glyph: "★",
        background: "#7db93f",
        gradientTop: "#9be054",
        gradientBottom: "#5f9927",
    },
    excellent: {
        label: "Excellent",
        color: "teal",
        glyph: "👍",
        background: "#54b368",
        gradientTop: "#72d684",
        gradientBottom: "#3b9450",
    },
    good: {
        label: "Good",
        color: "green",
        glyph: "✓",
        background: "#82ad73",
        gradientTop: "#9ec98f",
        gradientBottom: "#658f57",
    },
    book: {
        label: "Book",
        color: "orange",
        glyph: "📖",
        background: "#b38b62",
        gradientTop: "#cfa980",
        gradientBottom: "#916943",
    },
    inaccuracy: {
        label: "Inaccuracy",
        color: "yellow",
        glyph: "?!",
        background: "#eab034",
        gradientTop: "#ffd059",
        gradientBottom: "#d49111",
    },
    mistake: {
        label: "Mistake",
        color: "orange",
        glyph: "?",
        background: "#eb8324",
        gradientTop: "#ffa347",
        gradientBottom: "#cf630c",
    },
    miss: {
        label: "Miss",
        color: "red",
        glyph: "×",
        background: "#ec584f",
        gradientTop: "#ff7970",
        gradientBottom: "#d13a32",
    },
    blunder: {
        label: "Blunder",
        color: "red",
        glyph: "??",
        background: "#d93434",
        gradientTop: "#f55353",
        gradientBottom: "#b31b1b",
    },
};
