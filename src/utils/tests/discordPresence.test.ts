import { describe, expect, it } from "vitest";
import { describeDiscordActivity } from "../discordPresence";

describe("describeDiscordActivity", () => {
    const sampleSessions: any = [
        {
            chessCom: {
                username: "SilverMaxime",
                stats: {
                    chess_rapid: {
                        last: { rating: 1404, date: 1 },
                        record: { win: 10, loss: 5, draw: 1 },
                    },
                },
            },
            updatedAt: 1,
        },
    ];

    it("formats game analysis tabs cleanly", () => {
        const res = describeDiscordActivity({
            pathname: "/",
            currentTab: {
                name: "SilverMaxime - Hikaru",
                value: "tab1",
                type: "analysis",
                gameOrigin: { kind: "none" },
            },
            sessions: sampleSessions,
            showRating: true,
            syncRunning: false,
            syncMessage: "",
        });
        expect(res).toEqual({
            modeKey: "board-analysis",
            details: "Analyzing Game",
            stateText: "SilverMaxime - Hikaru",
        });
    });

    it("includes or hides player rating based on privacy toggle", () => {
        const withRating = describeDiscordActivity({
            pathname: "/advanced-stats",
            currentTab: undefined,
            sessions: sampleSessions,
            showRating: true,
            syncRunning: false,
            syncMessage: "",
        });
        expect(withRating.details).toBe("Reviewing Advanced Stats");
        expect(withRating.stateText).toBe("SilverMaxime · Rapid 1404");

        const hiddenRating = describeDiscordActivity({
            pathname: "/advanced-stats",
            currentTab: undefined,
            sessions: sampleSessions,
            showRating: false,
            syncRunning: false,
            syncMessage: "",
        });
        expect(hiddenRating.stateText).toBe("Openings, Tactics & Time Insights");
    });
});
