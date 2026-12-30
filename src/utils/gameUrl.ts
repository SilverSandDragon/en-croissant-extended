export const chesscomGamePath =
    /\/(?:(?:analysis\/)?game\/(?:(live|daily)\/)?|(live|daily)\/game\/|play\/(online|daily)\/game\/)(\d+)(?:\/|$)/;

const lichessGamePath =
    /^\/(?:game\/(?:export\/)?)?([a-zA-Z0-9]{8})(?:[a-zA-Z0-9]{4})?(?:\/(?:white|black)?(?:\/analysis)?)?\/?$/;
const lichessPages = new Set([
    "analysis",
    "training",
    "practice",
    "featured",
    "features",
    "insights",
    "password",
    "streamer",
    "timeline",
    "patron",
    "signup",
    "account",
    "security",
]);

export function extractChesscomGameRef(
    rawUrl: string,
): { gameId: string; gameType: "live" | "daily"; explicitType: boolean } | null {
    let url: URL;
    try {
        url = new URL(rawUrl);
    } catch {
        return null;
    }
    const pathMatch = url.pathname.match(chesscomGamePath);
    if (pathMatch) {
        const rawType = pathMatch[1] || pathMatch[2] || pathMatch[3];
        const gameType = rawType === "daily" ? "daily" : "live";
        return {
            gameId: pathMatch[4],
            gameType,
            explicitType: Boolean(rawType),
        };
    }
    const queryGameId = url.searchParams.get("gameId");
    if (queryGameId && /^\d+$/.test(queryGameId)) {
        const isDaily =
            url.pathname.includes("daily") || url.searchParams.get("gameType") === "daily";
        return {
            gameId: queryGameId,
            gameType: isDaily ? "daily" : "live",
            explicitType: isDaily || url.searchParams.has("gameType"),
        };
    }
    return null;
}

export function parseGameUrl(text: string) {
    const input = text
        .trim()
        .replace(/^(?=(?:www\.)?(?:chess\.com|lichess\.org)\/)/i, "https://");
    if (!/^https?:\/\/\S+$/i.test(input)) return;
    let url: URL;
    try {
        url = new URL(input);
    } catch {
        return;
    }
    const host = url.hostname.replace(/^www\./, "").toLowerCase();
    if (host === "chess.com") {
        const ref = extractChesscomGameRef(url.href);
        return {
            site: "chess.com",
            url: url.href,
            isGame: ref !== null,
        } as const;
    }
    if (host === "lichess.org") {
        const gameId = url.pathname.match(lichessGamePath)?.[1];
        if (gameId && !lichessPages.has(gameId.toLowerCase())) {
            return { site: "lichess.org", gameId, isGame: true } as const;
        }
    }
}
