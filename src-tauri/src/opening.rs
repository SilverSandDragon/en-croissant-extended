use log::info;
use serde::{Deserialize, Serialize};
use shakmaty::{fen::Fen, san::San, Chess, EnPassantMode, Position, Setup};
use std::collections::{HashMap, HashSet};

use lazy_static::lazy_static;
use specta::Type;
use strsim::{jaro_winkler, sorensen_dice};

use crate::error::Error;

#[derive(Debug, Clone)]
struct Opening {
    _eco: String,
    name: String,
    setup: Setup,
    pgn: Option<String>,
}

#[derive(Debug, Clone, Type, Serialize)]
pub struct OutOpening {
    name: String,
    fen: String,
}

#[derive(Deserialize)]
struct OpeningRecord {
    eco: String,
    name: String,
    pgn: String,
}

const TSV_DATA: [&[u8]; 5] = [
    include_bytes!("../data/a.tsv"),
    include_bytes!("../data/b.tsv"),
    include_bytes!("../data/c.tsv"),
    include_bytes!("../data/d.tsv"),
    include_bytes!("../data/e.tsv"),
];

const FISCHER_RANDOM_DATA: &[u8] = include_bytes!("../data/frc.tsv");

#[derive(Deserialize)]
struct FischerRandomRecord {
    name: String,
    fen: String,
}

#[tauri::command]
#[specta::specta]
pub fn get_opening_from_fen(fen: &str) -> Result<String, Error> {
    let fen: Fen = fen.parse()?;
    get_opening_from_setup(fen.into_setup())
}

#[tauri::command]
#[specta::specta]
pub fn get_opening_from_name(name: &str) -> Result<String, Error> {
    OPENINGS
        .iter()
        .find(|o| o.name == name)
        .map(|o| o.pgn.clone().expect("opening without pgn"))
        .ok_or_else(|| Error::NoOpeningFound)
}

#[tauri::command]
#[specta::specta]
pub fn get_opening_from_fens(fens: Vec<String>) -> Result<String, Error> {
    for fen in fens.into_iter().rev() {
        if let Ok(opening) = get_opening_from_fen(&fen) {
            return Ok(opening);
        }
    }
    Err(Error::NoOpeningFound)
}

pub fn get_opening_from_setup(setup: Setup) -> Result<String, Error> {
    OPENINGS
        .iter()
        .find(|o| o.setup == setup)
        .map(|o| o.name.clone())
        .ok_or_else(|| Error::NoOpeningFound)
}

fn fen_position_key(fen: &str) -> Option<String> {
    let mut parts = fen.split_whitespace();
    let board = parts.next()?;
    let turn = parts.next().unwrap_or("w");
    let castling = parts.next().unwrap_or("-");
    let ep = parts.next().unwrap_or("-");
    Some(format!("{board} {turn} {castling} {ep}"))
}

/// Fast O(1) lookup of `(eco, opening_name)` by position (ignoring move clocks so transpositions match).
pub fn lookup_opening_by_fen(fen: &str) -> Option<(String, String)> {
    let key = fen_position_key(fen)?;
    OPENING_MAP.get(&key).cloned()
}

/// Fast O(1) check whether a position appears anywhere along any ECO opening line
/// (including intermediate prefix plies like Ruy Lopez `4. Ba4` or Sicilian `4. Nxd4`).
pub fn is_book_position(fen: &str) -> bool {
    let Some(key) = fen_position_key(fen) else {
        return false;
    };
    BOOK_POSITIONS.contains(&key)
}

#[tauri::command]
#[specta::specta]
pub async fn search_opening_name(query: String) -> Result<Vec<OutOpening>, Error> {
    let lower_query = query.to_lowercase();
    let scores = OPENINGS
        .iter()
        .map(|opening| {
            let lower_name = opening.name.to_lowercase();
            let sorenson_score = sorensen_dice(&lower_query, &lower_name);
            let jaro_score = jaro_winkler(&lower_query, &lower_name);
            let score = sorenson_score.max(jaro_score);
            (opening.clone(), score)
        })
        .collect::<Vec<_>>();
    let mut best_matches = scores
        .into_iter()
        .filter(|(_, score)| *score > 0.8)
        .collect::<Vec<_>>();

    best_matches.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());

    let best_matches_names = best_matches
        .iter()
        .map(|(o, _)| o.clone())
        .take(15)
        .map(|o| OutOpening {
            name: o.name,
            fen: Fen::try_from_setup(o.setup.clone()).unwrap().to_string(),
        })
        .collect();
    Ok(best_matches_names)
}

lazy_static! {
    static ref OPENINGS: Vec<Opening> = {
        info!("Initializing openings table...");

        let mut positions = vec![
            Opening {
                _eco: "Extra".to_string(),
                name: "Starting Position".to_string(),
                setup: Setup::default(),
                pgn: None,
            },
            Opening {
                _eco: "Extra".to_string(),
                name: "Empty Board".to_string(),
                setup: Setup::empty(),
                pgn: None,
            },
        ];

        for tsv in TSV_DATA {
            let mut rdr = csv::ReaderBuilder::new().delimiter(b'\t').from_reader(tsv);
            for result in rdr.deserialize() {
                let record: OpeningRecord = result.expect("Failed to deserialize opening");
                let mut pos = Chess::default();
                for token in record.pgn.split_whitespace() {
                    if let Ok(san) = token.parse::<San>() {
                        pos.play_unchecked(san.to_move(&pos).expect("legal move"));
                    }
                }
                positions.push(Opening {
                    _eco: record.eco,
                    name: record.name,
                    setup: pos.to_setup(EnPassantMode::Legal),
                    pgn: Some(record.pgn),
                });
            }
        }
        let mut rdr = csv::ReaderBuilder::new()
            .delimiter(b'\t')
            .from_reader(FISCHER_RANDOM_DATA);
        for result in rdr.deserialize() {
            let record: FischerRandomRecord = result.expect("Failed to deserialize opening");
            let fen: Fen = record.fen.parse().expect("Failed to parse fen");
            positions.push(Opening {
                _eco: "FRC".to_string(),
                name: record.name,
                setup: fen.into_setup(),
                pgn: None,
            });
        }
        positions
    };

    static ref OPENING_MAP: HashMap<String, (String, String)> = {
        let mut map = HashMap::with_capacity(OPENINGS.len());
        for opening in OPENINGS.iter() {
            if opening._eco == "Extra" && opening.name == "Empty Board" {
                continue;
            }
            if let Ok(fen) = Fen::try_from_setup(opening.setup.clone()) {
                if let Some(key) = fen_position_key(&fen.to_string()) {
                    map.entry(key)
                        .or_insert_with(|| (opening._eco.clone(), opening.name.clone()));
                }
            }
        }
        map
    };

    static ref BOOK_POSITIONS: HashSet<String> = {
        let mut set = HashSet::with_capacity(OPENINGS.len() * 4);
        for tsv in TSV_DATA {
            let mut rdr = csv::ReaderBuilder::new().delimiter(b'\t').from_reader(tsv);
            for result in rdr.deserialize() {
                let record: OpeningRecord = result.expect("Failed to deserialize opening");
                let mut pos = Chess::default();
                for token in record.pgn.split_whitespace() {
                    if let Ok(san) = token.parse::<San>() {
                        if let Ok(mv) = san.to_move(&pos) {
                            pos.play_unchecked(mv);
                            let fen = Fen::from_position(&pos, EnPassantMode::Legal);
                            if let Some(key) = fen_position_key(&fen.to_string()) {
                                set.insert(key);
                            }
                        }
                    }
                }
            }
        }
        for key in OPENING_MAP.keys() {
            set.insert(key.clone());
        }
        set
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_opening() {
        let opening =
            get_opening_from_fen("rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPPKPPP/RNBQ1BNR b kq - 1 2")
                .unwrap();
        assert_eq!(opening, "Bongcloud Attack");
    }

    #[test]
    fn prefix_positions_count_as_book_in_ruy_lopez_and_sicilian() {
        // 1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 (intermediate prefix not standalone in c.tsv)
        let mut pos = Chess::default();
        for m in ["e4", "e5", "Nf3", "Nc6", "Bb5", "a6", "Ba4"] {
            let san: San = m.parse().unwrap();
            pos.play_unchecked(san.to_move(&pos).unwrap());
        }
        let ruy_fen = Fen::from_position(&pos, EnPassantMode::Legal).to_string();
        assert!(is_book_position(&ruy_fen));

        // 1. e4 c5 2. Nf3 d6 3. d4 cxd4 4. Nxd4 (intermediate prefix not standalone in b.tsv)
        let mut sic = Chess::default();
        for m in ["e4", "c5", "Nf3", "d6", "d4", "cxd4", "Nxd4"] {
            let san: San = m.parse().unwrap();
            sic.play_unchecked(san.to_move(&sic).unwrap());
        }
        let sic_fen = Fen::from_position(&sic, EnPassantMode::Legal).to_string();
        assert!(is_book_position(&sic_fen));

        // 1. b4 e5 (Polish intermediate prefix not standalone in a.tsv)
        let mut pol = Chess::default();
        for m in ["b4", "e5"] {
            let san: San = m.parse().unwrap();
            pol.play_unchecked(san.to_move(&pol).unwrap());
        }
        let pol_fen = Fen::from_position(&pol, EnPassantMode::Legal).to_string();
        assert!(is_book_position(&pol_fen));
    }
}
