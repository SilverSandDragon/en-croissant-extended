import { describe, expect, it } from "vitest";
import { extractChesscomGameRef, parseGameUrl } from "../gameUrl";

describe("parseGameUrl & extractChesscomGameRef", () => {
    it("parses standard and typeless Chess.com game URLs", () => {
        expect(extractChesscomGameRef("https://www.chess.com/game/live/123456")).toEqual({
            gameId: "123456",
            gameType: "live",
            explicitType: true,
        });
        expect(extractChesscomGameRef("https://www.chess.com/game/daily/98765")).toEqual({
            gameId: "98765",
            gameType: "daily",
            explicitType: true,
        });
        expect(extractChesscomGameRef("https://www.chess.com/game/555444")).toEqual({
            gameId: "555444",
            gameType: "live",
            explicitType: false,
        });
        expect(extractChesscomGameRef("https://www.chess.com/analysis/game/live/123456/review")).toEqual({
            gameId: "123456",
            gameType: "live",
            explicitType: true,
        });
        expect(extractChesscomGameRef("https://www.chess.com/daily/game/777888")).toEqual({
            gameId: "777888",
            gameType: "daily",
            explicitType: true,
        });
        expect(extractChesscomGameRef("https://www.chess.com/analysis?gameId=444333")).toEqual({
            gameId: "444333",
            gameType: "live",
            explicitType: false,
        });
    });

    it("parses Lichess game and analysis URLs", () => {
        expect(parseGameUrl("https://lichess.org/AbCdEfGh")).toEqual({
            site: "lichess.org",
            gameId: "AbCdEfGh",
            isGame: true,
        });
        expect(parseGameUrl("https://lichess.org/AbCdEfGhIjKl/black/analysis")).toEqual({
            site: "lichess.org",
            gameId: "AbCdEfGh",
            isGame: true,
        });
        expect(parseGameUrl("https://lichess.org/game/export/AbCdEfGh")).toEqual({
            site: "lichess.org",
            gameId: "AbCdEfGh",
            isGame: true,
        });
        expect(parseGameUrl("https://lichess.org/analysis")).toBeUndefined();
    });
});
