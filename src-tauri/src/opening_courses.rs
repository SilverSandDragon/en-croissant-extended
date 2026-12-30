//! Interactive Opening Study Courses (Learn step-by-step with Coach explanations & arrows,
//! then Practice/Memorize from memory until mastered).
//!
//! Combines hand-authored flagship repertoire courses (Sicilian Defense, Ruy Lopez,
//! Italian Game, Caro-Kann Defense, Queen's Gambit, London System, French Defense,
//! King's Indian Defense, Scandinavian Defense, Scotch Game) with automatic `Coach v2`
//! course generation for all 100+ ECO opening families in `a.tsv..e.tsv`.

use crate::move_explain::{
    compute_opening_control_arrows, explain_eco_opening_step, friendly_move_callout,
};
use crate::opening::{get_eco_lines_for_family, list_eco_opening_families};
use serde::Serialize;
use shakmaty::{
    fen::Fen, san::San, san::SanPlus, uci::UciMove, Chess, EnPassantMode, Move, Position,
};
use specta::Type;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpeningCourseSummary {
    pub family: String,
    pub default_color: String, // "white" | "black"
    pub is_curated: bool,
    pub line_count: u32,
    pub tagline: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpeningCourseStep {
    pub ply: u32,
    pub mover: String, // "white" | "black"
    pub fen_before: String,
    pub fen_after: String,
    pub uci: String,
    pub san: String,
    pub callout: String, // e.g. "Pawn to c5"
    pub explanation: String,
    pub control_arrows: Vec<[String; 2]>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpeningCourseLine {
    pub id: String,
    pub eco: String,
    pub title: String,
    pub badge: String, // e.g. "Mainline", "Anti-Sicilian", "Sharp", "Solid"
    pub summary: String,
    pub steps: Vec<OpeningCourseStep>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpeningStudyCourse {
    pub family: String,
    pub player_color: String,
    pub tagline: String,
    pub lines: Vec<OpeningCourseLine>,
}

struct CuratedLineSpec {
    eco: &'static str,
    title: &'static str,
    badge: &'static str,
    summary: &'static str,
    /// Whitespace-separated SAN moves from standard starting position.
    moves_san: &'static str,
    /// Optional bespoke `(ply_1_based, explanation)` overrides for key teaching moments.
    notes: &'static [(u32, &'static str)],
}

struct CuratedCourseSpec {
    family: &'static str,
    default_color: &'static str,
    tagline: &'static str,
    lines: &'static [CuratedLineSpec],
}

const CURATED_COURSES: &[CuratedCourseSpec] = &[
    CuratedCourseSpec {
        family: "Sicilian Defense",
        default_color: "black",
        tagline: "Fight 1. e4 asymmetrically from the wing and counterattack in the center.",
        lines: &[
            CuratedLineSpec {
                eco: "B90",
                title: "Najdorf Mainline (5... a6)",
                badge: "Mainline",
                summary: "The world champions' weapon: deny Nb5/Bb5 and prepare ...e5 or ...b5 expansion.",
                moves_san: "e4 c5 Nf3 d6 d4 cxd4 Nxd4 Nf6 Nc3 a6 Be3 e5 Nb3 Be6",
                notes: &[
                    (2, "White grabbed the middle with 1. e4 and would love d4 next to own all of it. Don't mirror them — hit back from the wing to contest d4 asymmetrically and keep an imbalanced fight."),
                    (4, "White developed Nf3 preparing the d4 break. Tuck a support pawn onto d6 to control e5 and keep your c8-bishop's diagonal flexible."),
                    (6, "White broke in the center with d4! Trade your wing c-pawn for their central d-pawn so you gain a permanent central pawn majority (d + e vs e) and half-open the c-file."),
                    (8, "Develop with tempo! Attacking the undefended e4-pawn forces White to spend a move defending it instead of attacking you."),
                    (10, "The signature Najdorf move! Taking away b5 stops pesky Bb5+ checks and Nb5 jumps, while preparing queenside expansion with ...b5 and central counterplay."),
                    (12, "Strike directly in the center! Even though d6 becomes backward, kicking the d4-knight away wins huge central space and frees your pieces."),
                    (14, "Develop the bishop to its prime post on e6, controlling d5 and eyeing b3 while preparing ...Be7 and kingside safety."),
                ],
            },
            CuratedLineSpec {
                eco: "B70",
                title: "Dragon Variation (5... g6)",
                badge: "Sharp",
                summary: "Fianchetto the dark-squared bishop on g7 to breathe fire down the long diagonal.",
                moves_san: "e4 c5 Nf3 d6 d4 cxd4 Nxd4 Nf6 Nc3 g6 Be3 Bg7 f3 O-O",
                notes: &[
                    (2, "Contest d4 from the c-file rather than copying 1... e5, creating dynamic winning chances for Black."),
                    (6, "Trade your flank c5-pawn for White's central d4-pawn and open the half-open c-file for your rooks."),
                    (8, "Develop Nf6 with immediate pressure on White's e4-pawn."),
                    (10, "Prepare the Dragon bishop! Fianchettoing onto g7 lets your bishop laser straight across the center toward b2 and the queenside."),
                    (12, "Place the Dragon bishop on g7, dominating the h8–a1 diagonal and reinforcing d4 and e5."),
                    (14, "Tuck your king safely away while White prepares the Yugoslav Attack — next comes ...Nc6 and counterplay down the c-file!"),
                ],
            },
            CuratedLineSpec {
                eco: "B22",
                title: "Alapin Counter (2. c3 d5)",
                badge: "Anti-Sicilian",
                summary: "Punish 2. c3 immediately by striking in the center before White builds a d4+e4 duo.",
                moves_san: "e4 c5 c3 d5 exd5 Qxd5 d4 Nf6 Nf3 Bg4 Be2 e6",
                notes: &[
                    (2, "Fight for d4 asymmetrically against 1. e4."),
                    (4, "White played 2. c3 hoping for an easy d4 center — strike d5 right now! Because c3 took away the natural Nc3 square, your queen won't be chased with tempo after ...Qxd5."),
                    (6, "Recapture confidently in the center! With c3 occupied by a pawn, White cannot gain tempo with Nc3."),
                    (8, "Develop Nf6 to pressure d4 and prepare smooth kingside development."),
                    (10, "Pin the f3-knight BEFORE playing ...e6! That keeps your light-squared bishop active outside the pawn chain and increases pressure on d4."),
                    (12, "Solidify d5 and open the diagonal for ...Be7 or ...Bb4+ with an equal, active game."),
                ],
            },
            CuratedLineSpec {
                eco: "B20",
                title: "Crushing the Bowdler (2. Bc4 / 3. Bc4)",
                badge: "Club Killer",
                summary: "Refute the most common club-level Anti-Sicilian where White aims lazily at f7.",
                moves_san: "e4 c5 Nf3 d6 Bc4 e6 O-O Nf6 Re1 a6 c3 b5 Bb3 Bb7",
                notes: &[
                    (2, "Open the Sicilian fight by controlling d4 from the wing."),
                    (4, "Control e5 and prepare flexible piece development."),
                    (6, "Blunt the c4-bishop like a brick wall! Playing ...e6 shuts down White's diagonal toward f7 and prepares a future ...d5 break with tempo."),
                    (8, "Develop with tempo against White's undefended e4-pawn!"),
                    (10, "Prepare ...b5 to kick the misplaced c4-bishop and expand on the queenside."),
                    (12, "Gain space with tempo! Chasing the bishop off c4 wins time for your long-diagonal bishop."),
                    (14, "Fianchetto on b7, aiming straight through White's e4-pawn and kingside!"),
                ],
            },
            CuratedLineSpec {
                eco: "B23",
                title: "Closed Sicilian & Grand Prix Setup",
                badge: "Solid",
                summary: "Build a rock-solid kingside fianchetto fortress and expand smoothly on the queenside.",
                moves_san: "e4 c5 Nc3 Nc6 g3 g6 Bg2 Bg7 d3 d6 f4 e6 Nf3 Nge7",
                notes: &[
                    (2, "Stake your claim on d4 from the c-file."),
                    (4, "White chose the Closed Sicilian (2. Nc3), keeping d4 closed — develop Nc6 to Clamp down even harder on d4 and d5."),
                    (6, "Match White's fianchetto! Your g7-bishop will dominate the dark squares and shield your castled king."),
                    (8, "Plant the bishop on g7, controlling d4 and e5."),
                    (10, "Support e5 and keep central flexibility."),
                    (12, "White played f4 signaling kingside expansion — play ...e6 + ...Nge7 so your f6 square stays unblocked and your g7-bishop keeps an open diagonal!"),
                    (14, "Develop the knight to e7 rather than f6, avoiding e5 pawn kicks and keeping d5 ready to strike!"),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "Ruy Lopez",
        default_color: "white",
        tagline: "Apply long-term pressure to Black's e5 defender and build an ideal classical center.",
        lines: &[
            CuratedLineSpec {
                eco: "C84",
                title: "Morphy Closed Mainline",
                badge: "Mainline",
                summary: "Keep the tension, safeguard e4 with Re1, and build the classic c3 + d4 pawn center.",
                moves_san: "e4 e5 Nf3 Nc6 Bb5 a6 Ba4 Nf6 O-O Be7 Re1 b5 Bb3 d6 c3 O-O",
                notes: &[
                    (1, "Claim the center immediately and open lines for both your queen and light-squared bishop."),
                    (3, "Develop with tempo! Attacking Black's undefended e5-pawn forces them to defend before counterattacking."),
                    (5, "The Ruy Lopez! Pin or pressure the c6-knight — the sole defender of Black's e5-pawn."),
                    (7, "Drop back to a4 to keep the annoying pressure on c6 while staying ready to tuck onto b3 if Black pushes ...b5."),
                    (9, "Castle early! Note that 4... Nxe4 isn't scary because Re1 and d4 recover the pawn with wide-open lines."),
                    (11, "Protect your e4-pawn directly! Now your threat to win e5 (Bxc6 followed by Nxe5) is completely real, forcing Black to react."),
                    (13, "Slide neatly to b3 where your bishop switches onto the golden a2–g8 diagonal targeting f7!"),
                    (15, "Prepare the dream d4 center break while giving your b3-bishop a cozy retreat square on c2."),
                ],
            },
            CuratedLineSpec {
                eco: "C65",
                title: "Beating the Berlin Defense (3... Nf6)",
                badge: "Mainline",
                summary: "Castle smoothly, fight back with d4 against ...Nxe4, and seize central initiative.",
                moves_san: "e4 e5 Nf3 Nc6 Bb5 Nf6 O-O Nxe4 d4 Nd6 Bxc6 dxc6 dxe5 Nf5",
                notes: &[
                    (1, "Control d5 and f5 in the center."),
                    (3, "Attack e5 while developing your kingside knight."),
                    (5, "Challenge e5's defender on c6."),
                    (7, "Ignore the e4-pawn bait and castle! Trying to cling passively to e4 surrenders initiative, whereas castling sets up deadly e-file pressure."),
                    (9, "Strike immediately in the center with d4! Opening the e-file while Black's king is still uncastled forces the e4-knight to retreat."),
                    (11, "Eliminate the c6-knight to shatter Black's queenside pawns before grabbing your pawn back in the center."),
                    (13, "Win back the e5-pawn with tempo, chasing the d6-knight and establishing a healthy kingside pawn majority!"),
                ],
            },
            CuratedLineSpec {
                eco: "C68",
                title: "Exchange Variation (4. Bxc6)",
                badge: "Practical",
                summary: "Inflict permanent doubled c-pawns and steer toward a winning king-and-pawn endgame.",
                moves_san: "e4 e5 Nf3 Nc6 Bb5 a6 Bxc6 dxc6 O-O f6 d4 exd4 Nxd4 c5 Nb3",
                notes: &[
                    (5, "Pressure the c6-knight."),
                    (7, "Trade bishop for knight right away! You give up the bishop pair in return for damaging Black's queenside structure and creating a clean 4-vs-3 kingside pawn majority."),
                    (9, "Tuck the king to safety — Note that Nxe5 right away allows ...Qd4 forking your knight and e4-pawn!"),
                    (11, "Challenge Black's center immediately! Trading off Black's healthy e5-pawn leaves their doubled c-pawns permanently crippled in endgames."),
                    (13, "Recapture centrally on d4 with an active, centralized knight."),
                    (15, "Sidestep to b3, eyeing c5 and preparing Nc3 + Bf4 with harmonious development."),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "Italian Game",
        default_color: "white",
        tagline: "Target the vulnerable f7 square and build a rock-solid c3 + d4 central attack.",
        lines: &[
            CuratedLineSpec {
                eco: "C54",
                title: "Giuoco Piano Center (c3 & d4)",
                badge: "Mainline",
                summary: "Use c3 to launch d4 with tempo against Black's c5-bishop.",
                moves_san: "e4 e5 Nf3 Nc6 Bc4 Bc5 c3 Nf6 d4 exd4 cxd4 Bb4+ Nc3 Nxe4 O-O",
                notes: &[
                    (1, "Occupy the center and open the f1–a6 diagonal."),
                    (3, "Develop Nf3 with tempo on e5."),
                    (5, "Aim straight at Black's weakest starting square — f7, defended only by the king!"),
                    (7, "Prepare the classical d4 pawn break so you can recapture with a pawn and keep two proud pawns side-by-side in the center."),
                    (9, "Blast open the center with tempo against Black's c5-bishop!"),
                    (11, "Recapture on d4 to build the ideal e4+d4 pawn duo, kicking the c5-bishop again."),
                    (13, "Block the check ambitiously with Nc3 (Greco Gambit) — sacrificing a pawn for rapid development!"),
                    (15, "Castle kingside! With Black's king stuck in the center and Re1 coming next, your lead in development is tremendous."),
                ],
            },
            CuratedLineSpec {
                eco: "C57",
                title: "Two Knights: 4. Ng5 Attack",
                badge: "Sharp",
                summary: "Punish 3... Nf6 by piling two attackers onto f7 and winning pawn or initiative.",
                moves_san: "e4 e5 Nf3 Nc6 Bc4 Nf6 Ng5 d5 exd5 Na5 Bb5+ c6 dxc6 bxc6 Be2",
                notes: &[
                    (5, "Point the bishop directly at f7."),
                    (7, "3... Nf6 blocked Black's queen from guarding g5 — jump in with Ng5! Both your bishop and knight now threaten f7, and there is no comfortable passive defense."),
                    (9, "Capture the d5 pawn blocking your bishop's diagonal! Watch out: don't fall into 5... Nxd5?! traps blindly — stay sharp against ...Na5!"),
                    (11, "Check on b5 first instead of retreating passively! That forces Black to weaken their queenside with ...c6."),
                    (13, "Grab another pawn and shatter Black's queenside structure before dropping back safely."),
                    (15, "Tuck the bishop smoothly onto e2 — you're a clean pawn up with a rock-solid kingside and zero weaknesses!"),
                ],
            },
            CuratedLineSpec {
                eco: "C51",
                title: "Evans Gambit (4. b4)",
                badge: "Gambit",
                summary: "Offer a wing pawn to deflect Black's bishop and seize total control of the center.",
                moves_san: "e4 e5 Nf3 Nc6 Bc4 Bc5 b4 Bxb4 c3 Ba5 d4 exd4 O-O d6 cxd4",
                notes: &[
                    (5, "Develop the Italian bishop to c4."),
                    (7, "The legendary Evans Gambit! Sacrifice the b4-pawn to deflect Black's bishop away from controlling d4 and gain a free tempo for c3 + d4."),
                    (9, "Hit the bishop with tempo while preparing d4!"),
                    (11, "Strike in the center before Black can castle! Lines rip wide open toward f7 and e8."),
                    (13, "Castle first rather than rushing cxd4 — keeping maximum flexibility and preparing Qb3 / Ba3!"),
                    (15, "Complete your towering e4 + d4 center with sweeping diagonals for both bishops!"),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "Caro-Kann Defense",
        default_color: "black",
        tagline: "Build an unbreakable d5 foothold while keeping your light-squared bishop free.",
        lines: &[
            CuratedLineSpec {
                eco: "B18",
                title: "Classical Variation (4... Bf5)",
                badge: "Mainline",
                summary: "Develop your light-squared bishop actively outside the pawn chain before playing ...e6.",
                moves_san: "e4 c6 d4 d5 Nc3 dxe4 Nxe4 Bf5 Ng3 Bg6 h4 h6 Nf3 Nd7",
                notes: &[
                    (2, "Prepare ...d5 safely! Unlike the French Defense (1... e6), 1... c6 leaves your c8–h3 diagonal wide open for your light-squared bishop."),
                    (4, "Challenge White's e4-pawn immediately in the center!"),
                    (6, "Release the central tension so White cannot push e5 with tempo later."),
                    (8, "The golden rule of the Caro-Kann: bring your bishop out to f5 with tempo on the e4-knight BEFORE locking the chain with ...e6!"),
                    (10, "Drop calmly back to g6, dominating the h7–b1 diagonal where your bishop stays safe and influential."),
                    (12, "Crucial prophylaxis! White pushed h4 threatening h5 to trap your g6-bishop — play ...h6 right now to create a Permanent escape pocket on h7!"),
                    (14, "Develop Nd7 FIRST so that if White plays Ne5, you don't allow annoying pins, and ...Ngf6 won't be hit by e5/Ne5 forks!"),
                ],
            },
            CuratedLineSpec {
                eco: "B12",
                title: "Advance Variation (3. e5 Bf5)",
                badge: "Mainline",
                summary: "Get the bishop out to f5, lock down light squares, and undermine White's chain with ...c5.",
                moves_san: "e4 c6 d4 d5 e5 Bf5 Nf3 e6 Be2 c5 Be3 Nc6 O-O cxd4",
                notes: &[
                    (2, "Prepare the ...d5 central strike."),
                    (4, "Contest the center directly."),
                    (6, "White locked the center with 3. e5 — immediately develop your bishop outside to f5 BEFORE playing ...e6!"),
                    (8, "Now close the door with ...e6! Your bishop is happily outside the pawn chain while White's dark squares are vulnerable."),
                    (10, "Strike at the base of White's pawn chain with ...c5! Even spending a second move with the c-pawn is well worth undermining d4."),
                    (12, "Pile more pressure onto d4 with Nc6!"),
                    (14, "Liquidate the d4 support point and enjoy effortless queenside activity."),
                ],
            },
            CuratedLineSpec {
                eco: "B13",
                title: "Exchange Variation (3. exd5 cxd5)",
                badge: "Solid",
                summary: "Recapture symmetrically for an open c-file, easy bishop development, and a minority attack.",
                moves_san: "e4 c6 d4 d5 exd5 cxd5 Bd3 Nc6 c3 Nf6 Bf4 Bg4 Qb3 Qc8",
                notes: &[
                    (6, "Recapture toward the center! The symmetrical structure gives you a half-open c-file and complete freedom for every piece."),
                    (8, "Develop Nc6 right away with pressure on d4 (forcing White to defend d4 with c3)."),
                    (10, "Develop Nf6 cleanly, controlling e4 and d5."),
                    (12, "Pin the f3-knight and get your light-squared bishop out before playing ...e6!"),
                    (14, "Meet Qb3 calmly with ...Qc8 (or ...Qd7), defending b7 while keeping rooks ready for the c-file!"),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "Queen's Gambit",
        default_color: "white",
        tagline: "Pressure d5 with c4 to gain central dominance and superior piece activity.",
        lines: &[
            CuratedLineSpec {
                eco: "D53",
                title: "QGD Classical (Bg5 Pin)",
                badge: "Mainline",
                summary: "Pin Black's f6-knight to pile relentless pressure onto the d5 center.",
                moves_san: "d4 d5 c4 e6 Nc3 Nf6 Bg5 Be7 e3 O-O Nf3 Nbd7 Rc1 c6",
                notes: &[
                    (1, "Control e5 and c5 with your queen's pawn, protected from move 1 by your queen!"),
                    (3, "The Queen's Gambit! Offer the c4-pawn (not a real sacrifice, since you easily recover it) to pull Black's d5-pawn out of the center."),
                    (5, "Add immediate central pressure onto d5 with Nc3."),
                    (7, "Pin the f6-knight — Black's key defender of d5 — before closing your dark-squared bishop inside with e3!"),
                    (9, "Now play e3 safely: your dark-squared bishop is already active outside the chain, and your f1-bishop opens toward d3!"),
                    (11, "Develop Nf3 to control e5 and d4."),
                    (13, "Place your rook on the c-file early, peering straight through c4 toward Black's queenside!"),
                ],
            },
            CuratedLineSpec {
                eco: "D20",
                title: "Queen's Gambit Accepted (3. e4!)",
                badge: "Punish",
                summary: "When Black grabs c4, seize the entire center with e4 and recover the pawn smoothly.",
                moves_san: "d4 d5 c4 dxc4 Nf3 Nf6 e3 e6 Bxc4 c5 O-O a6 Qe2 b5 Bb3",
                notes: &[
                    (3, "Challenge d5 from the flank."),
                    (5, "Play Nf3 first to prevent Black from equalizing with an immediate ...e5 counter-strike!"),
                    (7, "Open your f1-bishop toward the stray c4-pawn while solidifying d4."),
                    (9, "Win back your gambit pawn cleanly with an active Italian-style bishop on c4!"),
                    (11, "Castle kingside to complete safety."),
                    (13, "Centralize the queen on e2, preparing Rd1 and the thematic e4 central expansion!"),
                    (15, "Drop back to b3 where your bishop keeps firing down the a2–g8 diagonal."),
                ],
            },
            CuratedLineSpec {
                eco: "D15",
                title: "Against the Slav Defense (2... c6)",
                badge: "Solid",
                summary: "Develop both knights first to avoid early ...dxc4 + ...b5 traps while keeping central grip.",
                moves_san: "d4 d5 c4 c6 Nf3 Nf6 Nc3 dxc4 a4 Bf5 e3 e6 Bxc4 Bb4",
                notes: &[
                    (5, "Develop Nf3 calmly."),
                    (7, "Bring out Nc3 to pressure d5 and fight for e4."),
                    (9, "Essential move! Black finally took on c4 and wants ...b5 to hold the extra pawn — play a4 immediately to stop ...b5 cold in its tracks!"),
                    (11, "Open the f1-bishop to recapture on c4 while cementing d4."),
                    (13, "Recover your pawn smoothly with full central control!"),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "London System",
        default_color: "white",
        tagline: "A universal, ultra-reliable setup: active Bf4 outside a granite c3–d4–e3 pawn pyramid.",
        lines: &[
            CuratedLineSpec {
                eco: "D02",
                title: "Classical London Pyramid",
                badge: "Mainline",
                summary: "Build the unbreakable pyramid, plant Ne5, and launch a kingside attack.",
                moves_san: "d4 d5 Bf4 Nf6 e3 c5 c3 Nc6 Nd2 e6 Ngf3 Bd6 Bg3 O-O",
                notes: &[
                    (1, "Claim d4 and control e5 right from move 1."),
                    (3, "The trademark London move! Develop your dark-squared bishop to f4 BEFORE playing e3 so it never gets locked inside."),
                    (5, "Support d4 and open your light-squared bishop."),
                    (7, "Complete the famous London pawn pyramid (c3–d4–e3)! Black's ...c5 pressure bounces harmlessly off your granite d4 point."),
                    (9, "Develop the b1-knight to d2 (not c3!) so c3 stays defended and you preserve a future c4 break while supporting e4 and f3."),
                    (11, "Bring the second knight to f3, eyeing the dream outpost on e5!"),
                    (13, "Sidestep Black's ...Bd6 challenge to g3! If Black ever trades ...Bxg3, recapturing hxg3 opens your h1-rook straight down the h-file!"),
                ],
            },
            CuratedLineSpec {
                eco: "D02",
                title: "Handling Early ...Bf5 & ...Qb6",
                badge: "Practical",
                summary: "Neutralize Black's queen raid on b2 cleanly with Qb3 without weakening your structure.",
                moves_san: "d4 d5 Bf4 c5 e3 Nc6 c3 Qb6 Qb3 c4 Qc2 Bf5 Qc1 e6",
                notes: &[
                    (3, "Develop Bf4 outside the chain."),
                    (7, "Reinforce d4 with c3."),
                    (9, "Black rushed ...Qb6 targeting your unguarded b2-pawn — meet it coolly with Qb3! If Black trades queens, axb3 opens your a1-rook down the a-file!"),
                    (11, "Black pushed ...c4 to avoid opening your a-file — slide to c2 where you eye e4 and threat-check ...Bf5!"),
                    (13, "Neatly step to c1 (avoiding ...Bxc2) while preparing Nd2, Ngf3, and an eventual b3 break against Black's overextended c4-pawn!"),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "French Defense",
        default_color: "black",
        tagline: "Invite White forward in the center, then systematically tear down their pawn chain.",
        lines: &[
            CuratedLineSpec {
                eco: "C02",
                title: "Advance Variation Counterattack",
                badge: "Mainline",
                summary: "Hammer White's d4 base with ...c5, ...Nc6, and ...Qb6 until the center cracks.",
                moves_san: "e4 e6 d4 d5 e5 c5 c3 Nc6 Nf3 Qb6 a3 Nh6 b4 cxd4",
                notes: &[
                    (2, "Prepare ...d5 with solid pawn support so you fight for the center on move 2."),
                    (4, "Strike d5 immediately to challenge White's e4-pawn!"),
                    (6, "Nimzowitsch's rule: attack a pawn chain at its BASE! With e5 locked, hit d4 immediately with ...c5."),
                    (8, "Develop Nc6 to add a second attacker onto d4!"),
                    (10, "Bring the queen to b6 — piling a THIRD attacker onto d4 while simultaneously pinning down White's b2-pawn so their c1-bishop can't leave!"),
                    (12, "Develop the knight to h6 (heading for f5 to become a FOURTH attacker on d4!) while leaving the f-pawn free for a future ...f6 break!"),
                    (14, "Liquidate c5xd4 right as White overextends with b4, exposing soft squares across their queenside!"),
                ],
            },
            CuratedLineSpec {
                eco: "C11",
                title: "Classical Variation (3. Nc3 Nf6)",
                badge: "Solid",
                summary: "Pressure e4 and d4 flexibly, then strike back with ...c5.",
                moves_san: "e4 e6 d4 d5 Nc3 Nf6 Bg5 Be7 e5 Nfd7 Bxe7 Qxe7 f4 a6",
                notes: &[
                    (4, "Challenge e4 in the center."),
                    (6, "Attack e4 while developing kingside."),
                    (8, "Unpin smoothly with ...Be7, preparing kingside castling."),
                    (10, "Retreat the knight to d7 where it immediately prepares ...c5 to undermine White's d4 base!"),
                    (12, "Recapture with the queen, getting rid of White's good dark-squared bishop while keeping your position compact."),
                    (14, "Play ...a6 before ...c5 so White has no annoying Nb5 forks onto c7!"),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "King's Indian Defense",
        default_color: "black",
        tagline: "Let White build a big center, then detonate it with ...e5 and launch a kingside storm.",
        lines: &[
            CuratedLineSpec {
                eco: "E97",
                title: "Classical Mainline (...e5 Strike)",
                badge: "Mainline",
                summary: "Complete your fianchetto fortress, strike ...e5, and race on the kingside.",
                moves_san: "d4 Nf6 c4 g6 Nc3 Bg7 e4 d6 Nf3 O-O Be2 e5 O-O Nc6 d5 Ne7",
                notes: &[
                    (2, "Develop flexibly while preventing White from playing an immediate 2. e4."),
                    (4, "Prepare the signature King's Indian fianchetto on g7."),
                    (6, "Fianchetto the dark-squared monster on g7 — it will power your entire central and kingside counterattack."),
                    (8, "Play ...d6 (never ...d5 here — that's the Grünfeld!) to stop e5 and prepare your own ...e5 strike."),
                    (10, "Tuck your king safely away before launching central combat."),
                    (12, "Strike at the heart of White's center with ...e5!"),
                    (14, "Pile pressure onto d4 with Nc6, virtually tempting White to lock the center with d5!"),
                    (16, "Once d5 locks the center, retreat Ne7 — clearing the f-file for ...f5 and rerouting your knight toward g6/f4 for a ferocious kingside attack!"),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "Scandinavian Defense",
        default_color: "black",
        tagline: "Challenge 1. e4 on move 1, open the center, and build a super-solid Caro-Slav shell.",
        lines: &[
            CuratedLineSpec {
                eco: "B01",
                title: "Classical 3... Qa5 Setup",
                badge: "Mainline",
                summary: "Park the queen safely on a5, bring out Bf5 before ...e6, and tuck the queen back to c7.",
                moves_san: "e4 d5 exd5 Qxd5 Nc3 Qa5 d4 Nf6 Nf3 Bf5 Bd3 Bxd3 Qxd3 e6",
                notes: &[
                    (2, "Cut across White's plans on move 1! 1... d5 forces immediate clarification of the center and bypasses Ruy Lopez/Italian theory completely."),
                    (4, "Recapture centrally — White has only Nc3 to chase your queen, and a5 is already waiting!"),
                    (6, "Slide to the safe haven on a5, pinning Nc3 if d2 moves and eyeing e1."),
                    (8, "Develop Nf6 to control d5 and e4."),
                    (10, "Develop your light-squared bishop actively to f5 BEFORE playing ...e6 — giving you a dream Caro-Kann structure without passive pieces!"),
                    (12, "Trade off White's active light-squared bishop on d3."),
                    (14, "Solidify with ...e6 (next comes ...c6, ...Nbd7, and ...Qc7 with zero weaknesses!)."),
                ],
            },
        ],
    },
    CuratedCourseSpec {
        family: "Scotch Game",
        default_color: "white",
        tagline: "Open the center on move 3 to seize immediate space and open lines before Black settles.",
        lines: &[
            CuratedLineSpec {
                eco: "C45",
                title: "Classical Scotch (4... Bc5)",
                badge: "Mainline",
                summary: "Support your centralized d4-knight with Be3 and c3, keeping an active spatial edge.",
                moves_san: "e4 e5 Nf3 Nc6 d4 exd4 Nxd4 Bc5 Be3 Qf6 c3 Nge7 Bc4 O-O O-O",
                notes: &[
                    (5, "Strike d4 on move 3! Unlike the Ruy Lopez, the Scotch forces Black to release central tension immediately."),
                    (7, "Recapture centrally on d4 with an active, dominating knight."),
                    (9, "Defend d4 with tempo-ready coordination! Be3 neutralizes ...Bc5 pressure and eyes a7."),
                    (11, "Cement d4 with c3! Notice how 6... Qf6 piled three attackers onto d4 — c3 holds everything like concrete."),
                    (13, "Develop Bc4 onto the aggressive a2–g8 diagonal."),
                    (15, "Castle kingside with a harmonious space advantage and easy plans (f4 or Nd2–f3)."),
                ],
            },
        ],
    },
];

fn build_line_from_san_sequence(
    id: String,
    eco: &str,
    title: &str,
    badge: &str,
    summary: &str,
    moves_san: &str,
    notes: &[(u32, &str)],
) -> Option<OpeningCourseLine> {
    let note_map: HashMap<u32, &str> = notes.iter().copied().collect();
    let mut pos = Chess::default();
    let mut steps: Vec<OpeningCourseStep> = Vec::new();
    let mut prev_pos: Option<Chess> = None;
    let mut prev_mv_san: Option<(Move, String)> = None;

    for token in moves_san.split_whitespace() {
        if token.ends_with('.') || token == "1-0" || token == "0-1" || token == "1/2-1/2" || token == "*" {
            continue;
        }
        let Ok(san) = token.parse::<San>() else {
            return None;
        };
        let Ok(mv) = san.to_move(&pos) else {
            return None;
        };
        let ply = (steps.len() + 1) as u32;
        let mover = if pos.turn().is_white() {
            "white"
        } else {
            "black"
        }
        .to_string();
        let fen_before = Fen::from_position(&pos, EnPassantMode::Legal).to_string();
        let canonical_san = SanPlus::from_move(pos.clone(), mv).to_string();
        let uci = UciMove::from_standard(mv).to_string();
        let callout = friendly_move_callout(mv, &canonical_san);
        let control_arrows: Vec<[String; 2]> = compute_opening_control_arrows(&pos, mv)
            .into_iter()
            .map(|(a, b)| [a, b])
            .collect();

        let explanation = if let Some(&custom) = note_map.get(&ply) {
            custom.to_string()
        } else {
            explain_eco_opening_step(
                &pos,
                mv,
                &canonical_san,
                prev_pos.as_ref(),
                prev_mv_san.as_ref().map(|(m, s)| (*m, s.as_str())),
            )
        };

        let before_clone = pos.clone();
        pos.play_unchecked(mv);
        let fen_after = Fen::from_position(&pos, EnPassantMode::Legal).to_string();

        steps.push(OpeningCourseStep {
            ply,
            mover,
            fen_before,
            fen_after,
            uci,
            san: canonical_san.clone(),
            callout,
            explanation,
            control_arrows,
        });

        prev_pos = Some(before_clone);
        prev_mv_san = Some((mv, canonical_san));
    }

    if steps.len() < 4 {
        return None;
    }

    Some(OpeningCourseLine {
        id,
        eco: eco.to_string(),
        title: title.to_string(),
        badge: badge.to_string(),
        summary: summary.to_string(),
        steps,
    })
}

#[tauri::command]
#[specta::specta]
pub fn list_opening_courses() -> Vec<OpeningCourseSummary> {
    let eco_families = list_eco_opening_families();
    let eco_map: HashMap<String, (&'static str, u32)> = eco_families
        .iter()
        .map(|(f, c, cnt)| (f.to_ascii_lowercase(), (*c, *cnt)))
        .collect();

    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<OpeningCourseSummary> = Vec::new();

    // 1. Flagship curated courses first.
    for spec in CURATED_COURSES {
        let lower = spec.family.to_ascii_lowercase();
        seen.insert(lower.clone());
        let eco_cnt = eco_map.get(&lower).map(|(_, cnt)| *cnt).unwrap_or(0);
        let line_count = (spec.lines.len() as u32 + eco_cnt.min(4)).max(spec.lines.len() as u32);
        out.push(OpeningCourseSummary {
            family: spec.family.to_string(),
            default_color: spec.default_color.to_string(),
            is_curated: true,
            line_count,
            tagline: spec.tagline.to_string(),
        });
    }

    // 2. All remaining ECO families (dynamically explained by Coach v2!).
    for (family, default_color, count) in eco_families {
        let lower = family.to_ascii_lowercase();
        if seen.contains(&lower) {
            continue;
        }
        let line_count = count.min(8);
        out.push(OpeningCourseSummary {
            tagline: format!(
                "Master the essential ECO book variations of the {family} as {}.",
                if default_color == "black" { "Black" } else { "White" }
            ),
            family,
            default_color: default_color.to_string(),
            is_curated: false,
            line_count,
        });
    }

    out
}

#[tauri::command]
#[specta::specta]
pub fn get_opening_course(
    family: String,
    player_color: Option<String>,
) -> std::result::Result<OpeningStudyCourse, String> {
    let trimmed = family.trim();
    if trimmed.is_empty() {
        return Err("Opening family cannot be empty.".into());
    }

    let curated_opt = CURATED_COURSES
        .iter()
        .find(|c| c.family.eq_ignore_ascii_case(trimmed));

    let default_color = curated_opt
        .map(|c| c.default_color)
        .or_else(|| {
            list_eco_opening_families()
                .into_iter()
                .find(|(f, _, _)| f.eq_ignore_ascii_case(trimmed))
                .map(|(_, c, _)| c)
        })
        .unwrap_or("white");

    let chosen_color = match player_color.as_deref() {
        Some("black") => "black",
        Some("white") => "white",
        _ => default_color,
    };

    let mut lines: Vec<OpeningCourseLine> = Vec::new();
    let mut existing_uci_prefixes: Vec<Vec<String>> = Vec::new();

    if let Some(spec) = curated_opt {
        for (idx, line_spec) in spec.lines.iter().enumerate() {
            let id = format!(
                "{}::curated::{}",
                spec.family.to_ascii_lowercase().replace(' ', "-"),
                idx + 1
            );
            if let Some(built) = build_line_from_san_sequence(
                id,
                line_spec.eco,
                line_spec.title,
                line_spec.badge,
                line_spec.summary,
                line_spec.moves_san,
                line_spec.notes,
            ) {
                existing_uci_prefixes.push(built.steps.iter().map(|s| s.uci.clone()).collect());
                lines.push(built);
            }
        }
    }

    // Supplement with clean non-duplicate ECO TSV variations (up to 8 total lines).
    let target_total = if curated_opt.is_some() { 8 } else { 8 };
    if lines.len() < target_total {
        let eco_lines = get_eco_lines_for_family(trimmed, 16);
        for (eco, full_name, pgn) in eco_lines {
            if lines.len() >= target_total {
                break;
            }
            let short_title = full_name
                .split_once(':')
                .map(|(_, sub)| sub.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{full_name} Mainline"));
            let id = format!(
                "{}::eco::{}",
                trimmed.to_ascii_lowercase().replace(' ', "-"),
                lines.len() + 1
            );
            let summary = format!("Key theoretical ECO {eco} line in the {full_name}.");
            if let Some(built) = build_line_from_san_sequence(
                id,
                &eco,
                &short_title,
                "ECO Theory",
                &summary,
                &pgn,
                &[],
            ) {
                let ucis: Vec<String> = built.steps.iter().map(|s| s.uci.clone()).collect();
                let dup = existing_uci_prefixes.iter().any(|ex| {
                    let m = ex.len().min(ucis.len());
                    m >= 6 && ex[..m] == ucis[..m]
                });
                if !dup {
                    existing_uci_prefixes.push(ucis);
                    lines.push(built);
                }
            }
        }
    }

    if lines.is_empty() {
        return Err(format!("No opening book lines found for '{trimmed}'."));
    }

    let canonical_family = curated_opt
        .map(|c| c.family.to_string())
        .unwrap_or_else(|| trimmed.to_string());
    let tagline = curated_opt
        .map(|c| c.tagline.to_string())
        .unwrap_or_else(|| {
            format!(
                "Step-by-step theoretical lines and memory drills for the {canonical_family}."
            )
        });

    Ok(OpeningStudyCourse {
        family: canonical_family,
        player_color: chosen_color.to_string(),
        tagline,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_curated_courses_parse_legally_and_produce_explanations() {
        for spec in CURATED_COURSES {
            let course =
                get_opening_course(spec.family.to_string(), None).expect("course must build");
            assert!(
                !course.lines.is_empty(),
                "course {} had no lines",
                spec.family
            );
            for line in &course.lines {
                assert!(
                    line.steps.len() >= 6,
                    "line {} in {} too short",
                    line.title,
                    spec.family
                );
                for step in &line.steps {
                    assert!(!step.uci.is_empty());
                    assert!(!step.san.is_empty());
                    assert!(!step.callout.is_empty());
                    assert!(!step.explanation.is_empty());
                }
            }
        }
    }

    #[test]
    fn dynamic_eco_course_builds_for_non_curated_family() {
        let summaries = list_opening_courses();
        assert!(summaries.len() >= 20, "expected >=20 ECO families");
        let course =
            get_opening_course("English Opening".to_string(), Some("white".to_string()))
                .expect("English Opening should build from ECO TSV");
        assert!(!course.lines.is_empty());
        assert!(course.lines[0].steps.len() >= 6);
    }
}
