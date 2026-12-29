//! Pure plain-English move explanation generator for individual game analysis.
//! Reuses Stage 4/6 `Tactics v2` detectors (24 motifs), Stage 5 SEE sacrifice
//! classification, and ECO opening-book lookup. Runs in <5 ms per game with
//! zero Stockfish re-runs.

use crate::advanced_stats_insights::{classify_sacrifice_type, detect_brilliant_sacrifice};
use crate::advanced_stats_tactics::{detect_geometric_motifs, TacticalMotif};
use crate::engine::parse_fen_to_position;
use crate::opening::lookup_opening_by_fen;
use serde::{Deserialize, Serialize};
use shakmaty::{uci::UciMove, Chess, Color, Move, Position, Role};
use specta::Type;

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExplainMoveInput {
    pub ply: u32,
    pub fen_before: String,
    pub fen_after: String,
    pub played_uci: String,
    pub played_san: String,
    pub classification: String,
    pub best_uci: Option<String>,
    pub best_san: Option<String>,
    pub opp_best_uci: Option<String>,
    pub opp_best_san: Option<String>,
    pub eval_before_cp: Option<i32>,
    pub eval_after_cp: Option<i32>,
    pub mate_after: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExplainMoveOutput {
    pub ply: u32,
    pub explanation: String,
}

fn parse_uci_move(pos: &Chess, uci_str: &str) -> Option<Move> {
    UciMove::from_ascii(uci_str.as_bytes())
        .ok()?
        .to_move(pos)
        .ok()
}

fn motif_phrase(motif: TacticalMotif) -> Option<&'static str> {
    match motif {
        TacticalMotif::Checkmate => Some("delivers checkmate"),
        TacticalMotif::DoubleCheck => Some("delivers a double check"),
        TacticalMotif::PawnFork => Some("creates a pawn fork"),
        TacticalMotif::Fork => Some("creates a fork"),
        TacticalMotif::AbsolutePin => Some("sets up an absolute pin against the king"),
        TacticalMotif::CrossPin => Some("creates a cross-pin"),
        TacticalMotif::RelativePin => Some("creates a relative pin"),
        TacticalMotif::Pin => Some("creates a pin"),
        TacticalMotif::Skewer => Some("sets up a skewer"),
        TacticalMotif::Discovery => Some("unleashes a discovered attack"),
        TacticalMotif::WeakBackRank => Some("exploits a weak back rank"),
        TacticalMotif::FreePiece => Some("wins hanging material"),
        TacticalMotif::RemovesDefender => Some("removes a key defender"),
        TacticalMotif::TrappedPiece => Some("traps an enemy piece"),
        TacticalMotif::Interference => Some("uses interference to cut enemy defense"),
        TacticalMotif::GreekGift => Some("launches a Greek Gift bishop sacrifice"),
        TacticalMotif::Underpromotion => Some("uses a clever underpromotion"),
        TacticalMotif::Clearance => Some("clears a key square with tempo"),
        TacticalMotif::TwoRooksOn7th => Some("doubles rooks on the 7th rank"),
        TacticalMotif::F2F7Weakness => Some("targets the weak f2/f7 square"),
        TacticalMotif::XRay => Some("creates an X-ray along the line"),
        TacticalMotif::Battery => Some("builds a battery"),
        TacticalMotif::AdvancedPawn => Some("pushes a dangerous advanced pawn"),
        TacticalMotif::OtherTactic => None,
    }
}

fn motif_noun(motif: TacticalMotif) -> Option<&'static str> {
    match motif {
        TacticalMotif::Checkmate => Some("checkmate"),
        TacticalMotif::DoubleCheck => Some("a double check"),
        TacticalMotif::PawnFork => Some("a pawn fork"),
        TacticalMotif::Fork => Some("a fork"),
        TacticalMotif::AbsolutePin => Some("an absolute pin"),
        TacticalMotif::CrossPin => Some("a cross-pin"),
        TacticalMotif::RelativePin => Some("a relative pin"),
        TacticalMotif::Pin => Some("a pin"),
        TacticalMotif::Skewer => Some("a skewer"),
        TacticalMotif::Discovery => Some("a discovered attack"),
        TacticalMotif::WeakBackRank => Some("a back-rank threat"),
        TacticalMotif::FreePiece => Some("free material"),
        TacticalMotif::RemovesDefender => Some("removing the defender"),
        TacticalMotif::TrappedPiece => Some("a trapped piece"),
        TacticalMotif::Interference => Some("interference"),
        TacticalMotif::GreekGift => Some("a Greek Gift sacrifice"),
        TacticalMotif::Underpromotion => Some("an underpromotion"),
        TacticalMotif::Clearance => Some("a clearance tactic"),
        TacticalMotif::TwoRooksOn7th => Some("doubled rooks on the 7th"),
        TacticalMotif::F2F7Weakness => Some("f2/f7 pressure"),
        TacticalMotif::XRay => Some("an X-ray"),
        TacticalMotif::Battery => Some("a battery"),
        TacticalMotif::AdvancedPawn => Some("an advanced pawn push"),
        TacticalMotif::OtherTactic => None,
    }
}

/// Choose the highest-impact motif for a concise 1-sentence coaching explanation.
fn pick_top_motif(motifs: &[TacticalMotif]) -> Option<TacticalMotif> {
    const PRIORITY: &[TacticalMotif] = &[
        TacticalMotif::Checkmate,
        TacticalMotif::DoubleCheck,
        TacticalMotif::GreekGift,
        TacticalMotif::Underpromotion,
        TacticalMotif::WeakBackRank,
        TacticalMotif::PawnFork,
        TacticalMotif::Fork,
        TacticalMotif::Skewer,
        TacticalMotif::Discovery,
        TacticalMotif::RemovesDefender,
        TacticalMotif::TrappedPiece,
        TacticalMotif::FreePiece,
        TacticalMotif::CrossPin,
        TacticalMotif::AbsolutePin,
        TacticalMotif::RelativePin,
        TacticalMotif::Pin,
        TacticalMotif::Interference,
        TacticalMotif::Clearance,
        TacticalMotif::TwoRooksOn7th,
        TacticalMotif::F2F7Weakness,
        TacticalMotif::XRay,
        TacticalMotif::Battery,
        TacticalMotif::AdvancedPawn,
    ];
    for &candidate in PRIORITY {
        if motifs.contains(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn fmt_cp(cp: i32) -> String {
    let pawns = cp as f64 / 100.0;
    if pawns > 0.0 {
        format!("+{pawns:.1}")
    } else {
        format!("{pawns:.1}")
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Pawn => "pawn",
        Role::Knight => "knight",
        Role::Bishop => "bishop",
        Role::Rook => "rook",
        Role::Queen => "queen",
        Role::King => "king",
    }
}

fn describe_basic_action(before: &Chess, mv: Move, san: &str) -> String {
    if mv.is_castle() {
        return if san.starts_with("O-O-O") {
            "castles queenside to improve king safety".to_string()
        } else {
            "castles kingside to improve king safety".to_string()
        };
    }
    if let Some(promo) = mv.promotion() {
        return format!("promotes to a {}", role_name(promo));
    }
    if let Some(cap) = mv.capture() {
        return format!("captures the {}", role_name(cap));
    }
    if before.is_check() {
        return "steps out of or blocks the check".to_string();
    }
    format!("develops or repositions the {}", role_name(mv.role()))
}

pub fn explain_one_move(input: &ExplainMoveInput) -> String {
    let before_opt = parse_fen_to_position(&input.fen_before).ok();
    let after_opt = parse_fen_to_position(&input.fen_after).ok();
    let played_mv = before_opt
        .as_ref()
        .and_then(|pos| parse_uci_move(pos, &input.played_uci));
    let mover = before_opt
        .as_ref()
        .map(Position::turn)
        .unwrap_or(Color::White);
    let opp_name = match mover {
        Color::White => "Black",
        Color::Black => "White",
    };

    let played_motifs = match (before_opt.as_ref(), played_mv) {
        (Some(pos), Some(mv)) => detect_geometric_motifs(pos, mv),
        _ => Vec::new(),
    };
    let top_played = pick_top_motif(&played_motifs);

    let best_motifs = match (before_opt.as_ref(), input.best_uci.as_deref()) {
        (Some(pos), Some(uci)) if uci != input.played_uci => {
            parse_uci_move(pos, uci).map(|mv| detect_geometric_motifs(pos, mv)).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let top_best = pick_top_motif(&best_motifs);

    let opp_motifs = match (after_opt.as_ref(), input.opp_best_uci.as_deref()) {
        (Some(pos), Some(uci)) => {
            parse_uci_move(pos, uci).map(|mv| detect_geometric_motifs(pos, mv)).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let top_opp = pick_top_motif(&opp_motifs);

    let eval_delta = match (input.eval_before_cp, input.eval_after_cp) {
        (Some(b), Some(a)) => Some(format!(" ({} → {})", fmt_cp(b), fmt_cp(a))),
        _ => None,
    };

    // Detect sacrifice metadata for brilliant/great explanations.
    let sac_label = match (before_opt.as_ref(), played_mv) {
        (Some(pos), Some(mv)) if detect_brilliant_sacrifice(pos, mv, mover) >= 2 => {
            Some(classify_sacrifice_type(&input.fen_before, &input.played_uci).to_lowercase())
        }
        _ => None,
    };

    // Detect intermediate check (zwischenzug hint) when opponent's reply checks.
    let opp_checks = after_opt
        .as_ref()
        .zip(input.opp_best_uci.as_deref())
        .and_then(|(pos, uci)| {
            let mv = parse_uci_move(pos, uci)?;
            let mut next = pos.clone();
            next.play_unchecked(mv);
            Some(next.is_check())
        })
        .unwrap_or(false);

    match input.classification.as_str() {
        "book" => {
            if let Some((_, name)) = lookup_opening_by_fen(&input.fen_after) {
                if name != "Starting Position" {
                    return format!("Book move in the {name}.");
                }
            }
            "Book move — follows established opening theory.".to_string()
        }
        "brilliant" => {
            let mut parts = Vec::new();
            if let Some(sac) = sac_label {
                parts.push(format!("Brilliant! {sac_cap} with {}", input.played_san, sac_cap = capitalize(&sac)));
            } else {
                parts.push(format!("Brilliant! {} finds a strong tactical resource", input.played_san));
            }
            if let Some(m) = top_played.and_then(motif_phrase) {
                parts.push(format!("that {m}."));
            } else {
                parts.push("that keeps a decisive edge.".to_string());
            }
            parts.join(" ")
        }
        "great" => {
            if let Some(m) = top_played.and_then(motif_phrase) {
                format!("Great move! {} {m} and stands clearly above the alternatives.", input.played_san)
            } else {
                format!("Great move! {} is the only strong move keeping the advantage.", input.played_san)
            }
        }
        "best" => {
            if input.mate_after == Some(0) || top_played == Some(TacticalMotif::Checkmate) {
                format!("Checkmate! {} ends the game.", input.played_san)
            } else if let Some(m) = top_played.and_then(motif_phrase) {
                format!("Best move! {} {m}.", input.played_san)
            } else if let (Some(pos), Some(mv)) = (before_opt.as_ref(), played_mv) {
                let action = describe_basic_action(pos, mv, &input.played_san);
                format!("Best move — {} {action}.", input.played_san)
            } else {
                format!("Best move — {} matches the engine's top choice.", input.played_san)
            }
        }
        "excellent" => {
            if let Some(m) = top_played.and_then(motif_phrase) {
                format!("Excellent move — {} {m}.", input.played_san)
            } else {
                "Excellent move — nearly as strong as the engine's top choice.".to_string()
            }
        }
        "good" => {
            if let Some(m) = top_played.and_then(motif_phrase) {
                format!("Good move — {} {m}.", input.played_san)
            } else if let (Some(pos), Some(mv)) = (before_opt.as_ref(), played_mv) {
                let action = describe_basic_action(pos, mv, &input.played_san);
                format!("Good move — {action}.")
            } else {
                "Solid move.".to_string()
            }
        }
        "inaccuracy" | "mistake" | "miss" | "blunder" => {
            let label = match input.classification.as_str() {
                "inaccuracy" => "Inaccuracy",
                "mistake" => "Mistake",
                "miss" => "Miss",
                _ => "Blunder",
            };
            let delta = eval_delta.unwrap_or_default();
            let mut sentences = vec![format!("{label}{delta}.")];
            if let (Some(best_san), Some(noun)) = (input.best_san.as_deref(), top_best.and_then(motif_noun)) {
                sentences.push(format!("Misses {best_san} ({noun})."));
            } else if let Some(best_san) = input.best_san.as_deref() {
                if input.best_uci.as_deref() != Some(input.played_uci.as_str()) {
                    sentences.push(format!("Better was {best_san}."));
                }
            }
            if let (Some(opp_san), Some(noun)) = (input.opp_best_san.as_deref(), top_opp.and_then(motif_noun)) {
                let zw = if opp_checks && top_opp != Some(TacticalMotif::DoubleCheck) && top_opp != Some(TacticalMotif::Checkmate) {
                    " with check"
                } else {
                    ""
                };
                sentences.push(format!("Allows {opp_name} {opp_san}{zw} ({noun})."));
            }
            sentences.join(" ")
        }
        _ => "Solid move.".to_string(),
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[tauri::command]
#[specta::specta]
pub fn explain_game_moves(moves: Vec<ExplainMoveInput>) -> Vec<ExplainMoveOutput> {
    moves
        .iter()
        .map(|m| ExplainMoveOutput {
            ply: m.ply,
            explanation: explain_one_move(m),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_best_move_with_royal_fork_motif() {
        let input = ExplainMoveInput {
            ply: 20,
            fen_before: "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1".into(),
            fen_after: "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1".into(),
            played_uci: "d5c7".into(),
            played_san: "Nc7+".into(),
            classification: "best".into(),
            best_uci: Some("d5c7".into()),
            best_san: Some("Nc7+".into()),
            opp_best_uci: Some("e8d7".into()),
            opp_best_san: Some("Kd7".into()),
            eval_before_cp: Some(600),
            eval_after_cp: Some(600),
            mate_after: None,
        };
        let text = explain_one_move(&input);
        assert!(text.contains("fork"), "got: {text}");
        assert!(text.contains("Nc7+"), "got: {text}");
    }

    #[test]
    fn explains_blunder_with_missed_motif_and_eval_delta() {
        let input = ExplainMoveInput {
            ply: 20,
            fen_before: "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1".into(),
            fen_after: "r3k3/8/8/3N4/8/8/4K3/8 b - - 1 1".into(),
            played_uci: "e1e2".into(),
            played_san: "Ke2".into(),
            classification: "blunder".into(),
            best_uci: Some("d5c7".into()),
            best_san: Some("Nc7+".into()),
            opp_best_uci: None,
            opp_best_san: None,
            eval_before_cp: Some(600),
            eval_after_cp: Some(100),
            mate_after: None,
        };
        let text = explain_one_move(&input);
        assert!(text.contains("Blunder"), "got: {text}");
        assert!(text.contains("Misses Nc7+"), "got: {text}");
        assert!(text.contains("fork"), "got: {text}");
    }

    #[test]
    fn explains_book_move_with_opening_name() {
        let input = ExplainMoveInput {
            ply: 2,
            fen_before: "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1".into(),
            fen_after: "rnbqkbnr/pp1ppppp/8/2p5/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2".into(),
            played_uci: "c7c5".into(),
            played_san: "c5".into(),
            classification: "book".into(),
            best_uci: None,
            best_san: None,
            opp_best_uci: None,
            opp_best_san: None,
            eval_before_cp: Some(25),
            eval_after_cp: Some(25),
            mate_after: None,
        };
        let text = explain_one_move(&input);
        assert!(text.contains("Sicilian"), "got: {text}");
    }
}
