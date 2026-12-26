export type MoveClassification =
    | "book" | "best" | "excellent" | "good" | "brilliant" | "great"
    | "inaccuracy" | "mistake" | "miss" | "blunder";

export const MOVE_CLASS_INFO: Record<MoveClassification, { label: string; color: string; glyph: string; background: string }> = {
    brilliant: { label: "Brilliant", color: "cyan", glyph: "!!", background: "#00b8a9" },
    great: { label: "Great Move", color: "blue", glyph: "!", background: "#5c9ded" },
    best: { label: "Best Move", color: "lime", glyph: "★", background: "#81b64c" },
    excellent: { label: "Excellent", color: "lime", glyph: "👍", background: "#81b64c" },
    good: { label: "Good", color: "green", glyph: "✓", background: "#96bc87" },
    book: { label: "Book", color: "orange", glyph: "▤", background: "#b59a79" },
    inaccuracy: { label: "Inaccuracy", color: "yellow", glyph: "?!", background: "#f0c15a" },
    mistake: { label: "Mistake", color: "orange", glyph: "?", background: "#e68a26" },
    miss: { label: "Miss", color: "red", glyph: "×", background: "#ea5b52" },
    blunder: { label: "Blunder", color: "red", glyph: "??", background: "#d83a3a" },
};
