//! Cross-variant evaluation: the nine pairings driven end to end through
//! [`expected_verdict`] (Statuses — Sanki §Verdict resolution), on the armies
//! of `sashite.sanki.kernel/2`.
//!
//! Sanki is a **cross-variant** family: kind `3422` assigns each player a
//! variant through the initial position's SIN styles, so chess, ōgi and xiongqi
//! meet on one 8×8 board in nine possible pairings. Every session below was
//! played through the engine before being written down — from the pairing's
//! initial position where the test says so, from a position written for the
//! rule it shows otherwise — and every asserted chain, status and result was
//! observed.
//!
//! The file exists because a pairing is not a cosmetic parameter. Four rules
//! only ever fire cross-variant, and each of them can decide a verdict:
//!
//! - the **capture mutation** (*Kernel — Sanki* §I.6): an ōgi capturer turns
//!   what it takes into a piece of its own case — a Fu, a genuinely droppable
//!   reserve — while a chess or xiongqi capturer keeps the piece's *original*
//!   case, so its hand fills with an **inert tray** it can never drop, cased
//!   as the side it took them from;
//! - between ōgi and xiongqi the **Cannon changes camp at each capture**: a
//!   Prisoner (`F'`) the ōgi player drops, a Cannon again the xiongqi player
//!   drops — the one pairing in which both players drop;
//! - **drops** otherwise belong to the ōgi side alone, whatever the opponent
//!   plays, and uchifuzume applies whether the mated royal is an ōgi King, a
//!   chess King or a xiongqi King;
//! - **castling** is chess's alone, its conditions judged against the
//!   *opponent's* movement rules — and against the **face** of a xiongqi King,
//!   which threatens every square of an open line it stands on.
//!
//! [`inert_tray_checkmate_binds_the_verdict`] is a **pinned regression** for the
//! `sashite-sanki-engine` 0.8.0 fix: below engine 0.8 a session of this shape
//! was evaluated as a `resignation` **against the player who had just
//! delivered checkmate**. See that test.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sashite_sanki_engine::domain::side::Side;
use sashite_sanki_engine::domain::status::{Outcome3, Status};
use sashite_sanki_engine::domain::time::{Duration, Timestamp};
use sashite_sanki_engine::domain::time_control::{Period, TimeControl};
use sashite_sanki_engine::position::Position;
use sashite_sanki_session::event::{Attestation, Conclusion, EventId, Ply, PublicKey};
use sashite_sanki_session::natural_state::{natural_state, ChainEnd, NaturalState};
use sashite_sanki_session::session::{Seats, SessionParams};
use sashite_sanki_session::verdict::{check, expected_verdict, Check, Verdict};

const FIRST: u8 = 10;
const SECOND: u8 = 20;
const TIMESTAMPER: u8 = 99;
const SESSION: u8 = 50;
const CONCLUSION: u8 = 170;

/// The canonical spacing between successive half-moves. Every half-move is
/// informed (each is timed at or after its slot's boundary, the predecessor's
/// timing), so the two-window rule never reorders these chains — they pin the
/// cross-variant *rules*, not the selection, which `selection.json` owns.
const TICK: i64 = 100;

/// A generous bank: the chains below terminate on the board, never on the clock.
const BANK: u64 = 3_600;

fn pk(byte: u8) -> PublicKey {
    PublicKey::from_bytes([byte; 32])
}

fn eid(byte: u8) -> EventId {
    EventId::from_bytes([byte; 32])
}

fn ts(secs: i64) -> Timestamp {
    Timestamp::from_unix(secs)
}

/// A session under evaluation: the founding parameters plus the published
/// Plies and their canonical attestations.
struct Session {
    params: SessionParams,
    plies: Vec<Ply>,
    attestations: Vec<Attestation>,
    cutoff: i64,
}

impl Session {
    /// Builds a session from `position` and a play order of `line` contents:
    /// `line[i]` is the half-move at play-order position `i + 1`, signed by the
    /// side Sanki's strict alternation puts on move there and attested at
    /// `(i + 1) * TICK`.
    fn new(position: &str, line: &[&str]) -> Self {
        let parsed = Position::parse(position).expect("valid FEEN");
        assert_eq!(
            parsed.to_feen(),
            position,
            "the fixture FEEN is not canonical"
        );
        let period = Period::new(Duration::from_secs(BANK), None, None).expect("valid period");
        let params = SessionParams::new(
            eid(SESSION),
            Some(pk(TIMESTAMPER)),
            Seats::new(pk(FIRST), pk(SECOND)).expect("distinct players"),
            TimeControl::new(period, Vec::new()),
            parsed,
            ts(0),
        )
        .expect("first to move");

        let mut plies = Vec::with_capacity(line.len());
        let mut attestations = Vec::with_capacity(line.len() + 1);
        for (index, content) in line.iter().enumerate() {
            let half_move = u32::try_from(index).expect("small") + 1;
            let id = u8::try_from(half_move).expect("short line");
            let at = i64::from(half_move) * TICK;
            plies.push(Ply::new(
                eid(id),
                params.player_at(half_move),
                eid(SESSION),
                params.step_at(half_move),
                false,
                (*content).to_owned(),
                ts(at),
            ));
            attestations.push(Attestation::new(
                eid(100 + id),
                pk(TIMESTAMPER),
                eid(id),
                ts(at),
            ));
        }
        // The Conclusion's own canonical attestation, well after the last half-move.
        let cutoff = (i64::try_from(line.len()).expect("small") + 10) * TICK;
        attestations.push(Attestation::new(
            eid(171),
            pk(TIMESTAMPER),
            eid(CONCLUSION),
            ts(cutoff),
        ));

        Self {
            params,
            plies,
            attestations,
            cutoff,
        }
    }

    /// A Conclusion by `invoker` claiming `status`/`outcome`.
    fn conclusion(&self, invoker: u8, status: Status, outcome: Outcome3) -> Conclusion {
        Conclusion::new(
            eid(CONCLUSION),
            pk(invoker),
            eid(SESSION),
            Verdict::new(status, outcome).expect("a coherent claim"),
            ts(0),
        )
    }

    /// A Conclusion by `invoker` whose claim is a placeholder (not read by the
    /// replay).
    fn probe(&self, invoker: u8) -> Conclusion {
        self.conclusion(invoker, Status::Resignation, Outcome3::SecondWins)
    }

    /// The natural-state replay (the chain builder and legality authority),
    /// at a cutoff late enough to admit every published half-move.
    fn replay(&self) -> NaturalState<'_> {
        let natural = natural_state(
            &self.params,
            &self.plies,
            &self.attestations,
            ts(self.cutoff),
        );
        assert_eq!(natural.cutoff, ts(self.cutoff));
        natural
    }

    /// The verdict expected of a Conclusion by `invoker` — and, on the way,
    /// the binding-by-correctness check: a Conclusion claiming exactly that
    /// verdict conforms, one claiming another outcome of the same status (the
    /// flipped winner, or the status's other kind — refused at construction)
    /// does not.
    fn rule(&self, invoker: u8) -> Verdict {
        let verdict = expected_verdict(
            &self.params,
            &self.plies,
            &self.attestations,
            &self.probe(invoker),
        )
        .expect("a canonically timed Conclusion by a player always has a verdict");
        // Binding by correctness, round-tripped through a real Conclusion: the
        // one claiming exactly this verdict is Conforming; the flipped one is
        // Wrong and names this same verdict as `expected`.
        let right = self.conclusion(invoker, verdict.status(), verdict.outcome());
        assert_eq!(
            check(&self.params, &self.plies, &self.attestations, &right),
            Check::Conforming(verdict)
        );
        match verdict.outcome() {
            Outcome3::FirstWins | Outcome3::SecondWins => {
                let flipped = match verdict.outcome() {
                    Outcome3::FirstWins => Outcome3::SecondWins,
                    _ => Outcome3::FirstWins,
                };
                let wrong = self.conclusion(invoker, verdict.status(), flipped);
                match check(&self.params, &self.plies, &self.attestations, &wrong) {
                    Check::Wrong { claimed, expected } => {
                        assert_eq!(claimed, wrong.claim);
                        assert_eq!(expected, verdict);
                    }
                    other => panic!("expected a wrong claim, got {other:?}"),
                }
            }
            Outcome3::Draw => {
                // A draw status admits no other outcome: a decisive claim under
                // it is not a wrong Conclusion, it is no verdict value at all.
                assert!(Verdict::new(verdict.status(), Outcome3::FirstWins).is_none());
                // The wrong claim is then another draw status, if the vocabulary
                // has one.
                let other = if verdict.status() == Status::Stalemate {
                    Status::Agreement
                } else {
                    Status::Stalemate
                };
                let wrong = self.conclusion(invoker, other, Outcome3::Draw);
                match check(&self.params, &self.plies, &self.attestations, &wrong) {
                    Check::Wrong { claimed, expected } => {
                        assert_eq!(claimed, wrong.claim);
                        assert_eq!(expected, verdict);
                    }
                    other => panic!("expected a wrong claim, got {other:?}"),
                }
            }
        }
        verdict
    }
}

/// The replay's terminal status, or `None` for a still-ongoing end position.
fn termination(natural: &NaturalState<'_>) -> Option<Status> {
    match &natural.end {
        ChainEnd::Terminal { verdict, .. } => Some(verdict.status()),
        ChainEnd::Ongoing(_) => None,
        ChainEnd::Inconsistent => panic!("inconsistent replay"),
    }
}

/// The FEEN of a still-ongoing end position.
fn ongoing_feen(natural: &NaturalState<'_>) -> String {
    match &natural.end {
        ChainEnd::Ongoing(state) => state.position().to_feen(),
        ChainEnd::Terminal { verdict, .. } => {
            panic!("expected an ongoing end position, got {verdict:?}")
        }
        ChainEnd::Inconsistent => panic!("expected an ongoing end position, got an inconsistency"),
    }
}

/// One pairing's end-to-end case: `(label, initial position, play order,
/// invoker, expected status, expected result)`.
type Pairing<'a> = (&'a str, &'a str, &'a [&'a str], u8, Status, Outcome3);

/// The chess/ōgi pairing from its initial position: against chess the ōgi
/// Gold General starts promoted (`+g`, the Free Gold).
const MIXED_START: &str = "lns+gk^snl/1r4b1/ffffffff/8/8/8/+P+P+P+P+P+P+P+P/-RNBQK^BN-R / W/j";

/// The position after the second half-move of [`INERT_TRAY_GAME`]: both hands
/// are empty.
const INERT_TRAY_WINDOW: &str =
    "lns+gk^1nl/1r3sb1/ffffffff/8/8/2P5/+P+P1+P+P+P+P+P/-RNBQK^BN-R / W/j";

/// The last five half-moves of [`INERT_TRAY_GAME`]: two captures fill first's
/// inert tray, the second of them mating — `Qe6xc8#`.
const INERT_TRAY_WINDOW_LINE: [&str; 5] = [
    r#"["d1","b3",null]"#,
    r#"["b6","b5",null]"#,
    r#"["b3","e6",null]"#,
    r#"["d8","e7",null]"#,
    r#"["e6","c8",null]"#,
];

/// A complete seven-half-move chess-versus-ōgi game, played out from
/// [`MIXED_START`] through the engine: `1.c2-c3 Sf8-f7 2.Qd1-b3 b6-b5
/// 3.Qb3xe6+ +Gd8-e7 4.Qe6xc8#`. Every captured ōgi piece keeps its own
/// (second) case in first's hand, so first ends with an inert tray of two
/// second-cased tokens — a Fu and a Silver — while second's own hand stays
/// empty, and the mate is given along the rank with d8 empty between the Queen
/// and the King: the shape the checkmate below turns on.
const INERT_TRAY_GAME: [&str; 7] = [
    r#"["c2","c3",null]"#,
    r#"["f8","f7",null]"#,
    r#"["d1","b3",null]"#,
    r#"["b6","b5",null]"#,
    r#"["b3","e6",null]"#,
    r#"["d8","e7",null]"#,
    r#"["e6","c8",null]"#,
];

#[test]
fn inert_tray_checkmate_binds_the_verdict() {
    // PINNED REGRESSION for `sashite-sanki-engine` 0.8.0.
    //
    // The capture mutation keeps a captured piece's ORIGINAL case when the
    // capturer is chess or xiongqi: the token can then never satisfy
    // `belongs_to` for the capturer, so the tray is dead material. Below engine
    // 0.8 the kernel's terminal classification built its droppable-move probe
    // from the UNION of both hands, and that same token does satisfy
    // `belongs_to` for the side it was taken from — so first's inert, ōgi-cased
    // tray read as second's own reserve, a phantom drop appeared to interpose
    // on the checking line, and a genuine checkmate classified as `Ongoing`.
    //
    // The kernel applies each selected Ply through `kernel::step`, so the
    // misclassification reached the verdict directly. On the session of
    // `kernel/1` this test then held, it was observed, published crates, no
    // other change:
    //
    //   engine 0.7.0  chain = 5, conclusion = Ongoing
    //                 invoker `first`  -> resignation, SecondWins
    //                 invoker `second` -> resignation, FirstWins
    //   engine 0.8.2  chain = 5, conclusion = Terminal(checkmate)
    //                 invoker `first`  -> checkmate, FirstWins
    //                 invoker `second` -> checkmate, FirstWins
    //
    // The first row is the damaging one: with the mating player as the invoker,
    // the residual-resignation fallback (Statuses — Sanki §Verdict resolution)
    // awarded the game to the side that had just been mated.
    //
    // The session below is its counterpart on the armies of `kernel/2`, and it
    // has the shape the defect needs: the mating check runs along the rank
    // with d8 empty, and were first's tray second's reserve, a drop on d8
    // would parry it — the position with the two hands exchanged is ongoing.
    let session = Session::new(INERT_TRAY_WINDOW, &INERT_TRAY_WINDOW_LINE);
    let natural = session.replay();
    assert_eq!(natural.chain.len(), 5);
    assert_eq!(natural.next_half_move(), 6);
    assert_eq!(termination(&natural), Some(Status::Checkmate));
    match natural.end {
        ChainEnd::Terminal { at, .. } => assert_eq!(at, ts(5 * TICK)),
        ChainEnd::Ongoing(_) | ChainEnd::Inconsistent => {
            panic!("expected the mate to terminate the chain")
        }
    }

    // The verdict is play-derived, so it does not depend on who invoked.
    for invoker in [FIRST, SECOND] {
        let result = session.rule(invoker);
        assert_eq!(result.status(), Status::Checkmate);
        assert_eq!(result.outcome(), Outcome3::FirstWins);
        assert_eq!(result.score(Side::First), 100);
        assert_eq!(result.score(Side::Second), 0);
    }

    // The shape, stated on the engine: the mated position with first's tray
    // in first's hand has no legal ply; the same board with those two tokens
    // as second's own reserve has one — the phantom drop.
    let mated = "lnQ1-k^1nl/1r2+gsb1/f1ff1fff/1f6/8/2P5/+P+P1+P+P+P+P+P/-RNB1K^BN-R fs/ j/W";
    let phantom = "lnQ1-k^1nl/1r2+gsb1/f1ff1fff/1f6/8/2P5/+P+P1+P+P+P+P+P/-RNB1K^BN-R /fs j/W";
    let plies = |feen: &str| {
        sashite_sanki_engine::engine::legal_moves(&Position::parse(feen).expect("valid FEEN")).len()
    };
    assert_eq!(plies(mated), 0);
    assert_eq!(plies(phantom), 1);
}

#[test]
fn inert_tray_checkmate_from_the_standard_mixed_start() {
    // The same ending, evaluated over the WHOLE game rather than a window.
    let session = Session::new(MIXED_START, &INERT_TRAY_GAME);
    let natural = session.replay();
    assert_eq!(natural.chain.len(), 7);
    assert_eq!(termination(&natural), Some(Status::Checkmate));

    let result = session.rule(FIRST);
    assert_eq!(result.status(), Status::Checkmate);
    assert_eq!(result.outcome(), Outcome3::FirstWins);
}

#[test]
fn every_pairing_is_evaluated_end_to_end() {
    // The nine pairings kind `3422` can assign, each replayed from its initial
    // position and ruled on. Eight terminate on the board; the chess-second
    // xiongqi session (`C/w`) is still ongoing at the cutoff and resolves
    // through the residual-resignation branch instead, so both arms of
    // `verdict::resolve_play` are exercised cross-variant.
    //
    // `(label, initial position, play order, invoker, status, result)`.
    let cases: &[Pairing<'_>] = &[
        (
            "W/w chess vs chess — the Queen mates on e5",
            "-rnbqk^bn-r/+p+p+p+p+p+p+p+p/8/8/8/8/+P+P+P+P+P+P+P+P/-RNBQK^BN-R / W/w",
            &[
                r#"["e2","e3",null]"#,
                r#"["e7","e5",null]"#,
                r#"["d1","h5",null]"#,
                r#"["e8","e7",null]"#,
                r#"["h5","e5",null]"#,
            ],
            SECOND,
            Status::Checkmate,
            Outcome3::FirstWins,
        ),
        (
            "W/j chess vs ōgi — the ōgi Free Gold mates the chess King on h4",
            MIXED_START,
            &[
                r#"["f2","f3",null]"#,
                r#"["f6","f5",null]"#,
                r#"["g2","g4",null]"#,
                r#"["d8","h4",null]"#,
            ],
            FIRST,
            Status::Checkmate,
            Outcome3::SecondWins,
        ),
        (
            "W/c chess vs xiongqi — the chess Knight mates the King its Cannons wall in",
            "rhbek^bhr/1c4c1/s1ssss1s/8/8/8/+P+P+P+P+P+P+P+P/-RNBQK^BN-R / W/c",
            &[
                r#"["b1","c3",null]"#,
                r#"["b7","d7",null]"#,
                r#"["c3","e4",null]"#,
                r#"["g7","e7",null]"#,
                r#"["e4","d6",null]"#,
            ],
            SECOND,
            Status::Checkmate,
            Outcome3::FirstWins,
        ),
        (
            "J/w ōgi vs chess — the ōgi Free Gold mates on h5",
            "-rnbqk^bn-r/+p+p+p+p+p+p+p+p/8/8/8/FFFFFFFF/1B4R1/LNS+GK^SNL / J/w",
            &[
                r#"["f3","f4",null]"#,
                r#"["g7","g5",null]"#,
                r#"["b3","b4",null]"#,
                r#"["f7","f5",null]"#,
                r#"["d1","h5",null]"#,
            ],
            SECOND,
            Status::Checkmate,
            Outcome3::FirstWins,
        ),
        (
            "J/j ōgi vs ōgi — the Fu promotes on d6 with mate",
            "lnsgk^snl/1r4b1/ffffffff/8/8/FFFFFFFF/1B4R1/LNSGK^SNL / J/j",
            &[
                r#"["d3","d4",null]"#,
                r#"["b7","e7",null]"#,
                r#"["d4","d5",null]"#,
                r#"["e8","d7",null]"#,
                r#"["g2","d2",null]"#,
                r#"["e7","e8",null]"#,
                r#"["d5","d6","tokin"]"#,
            ],
            SECOND,
            Status::Checkmate,
            Outcome3::FirstWins,
        ),
        (
            "J/c ōgi vs xiongqi — a Prisoner dropped with check, the Bishop promotes on f6 with mate",
            "rhbek^bhr/1c4c1/s1ssss1s/8/8/FFFFFFFF/1B4R1/LNS+GK^SNL / J/c",
            &[
                r#"["c3","c4",null]"#,
                r#"["b7","b4",null]"#,
                r#"["f1","f2",null]"#,
                r#"["d8","c7",null]"#,
                r#"["b3","b4",null]"#,
                r#"["h6","h5",null]"#,
                r#"[null,"e7","prisoner"]"#,
                r#"["e8","f7",null]"#,
                r#"["b2","f6","horse"]"#,
            ],
            SECOND,
            Status::Checkmate,
            Outcome3::FirstWins,
        ),
        (
            "C/w xiongqi vs chess — ongoing at the cutoff, residual resignation",
            "-rnbqk^bn-r/+p+p+p+p+p+p+p+p/8/8/8/S1SSSS1S/1C4C1/RHBEK^BHR / C/w",
            &SIDEWAYS_EN_PASSANT_LINE,
            SECOND,
            Status::Resignation,
            Outcome3::FirstWins,
        ),
        (
            "C/j xiongqi vs ōgi — the Fu promotes on d3 with mate",
            "lns+gk^snl/1r4b1/ffffffff/8/8/S1SSSS1S/1C4C1/RHBEK^BHR / C/j",
            &[
                r#"["b2","b4",null]"#,
                r#"["f6","f5",null]"#,
                r#"["b4","b5",null]"#,
                r#"["d6","d5",null]"#,
                r#"["g2","f2",null]"#,
                r#"["g7","c3","horse"]"#,
                r#"["e1","e2",null]"#,
                r#"["d5","d4",null]"#,
                r#"["b5","b4",null]"#,
                r#"["d4","d3","tokin"]"#,
            ],
            FIRST,
            Status::Checkmate,
            Outcome3::SecondWins,
        ),
        (
            "C/c xiongqi vs xiongqi — the Empress mates on c6",
            "rhbek^bhr/1c4c1/s1ssss1s/8/8/S1SSSS1S/1C4C1/RHBEK^BHR / C/c",
            &[
                r#"["a1","a2",null]"#,
                r#"["d8","c7",null]"#,
                r#"["d1","a4",null]"#,
                r#"["e8","d8",null]"#,
                r#"["a4","c6",null]"#,
            ],
            SECOND,
            Status::Checkmate,
            Outcome3::FirstWins,
        ),
    ];

    for (label, position, line, invoker, status, result) in cases {
        let session = Session::new(position, line);
        let natural = session.replay();
        assert_eq!(
            natural.chain.len(),
            line.len(),
            "{label}: every published half-move must join the chain"
        );
        let ruled = session.rule(*invoker);
        assert_eq!(ruled.status(), *status, "{label}: status");
        assert_eq!(ruled.outcome(), *result, "{label}: result");
    }
}

#[test]
fn castling_is_the_chess_kings_alone_and_the_face_forbids_it() {
    // Under `kernel/2` castling is a move of the chess King and of no other
    // royal, and its conditions — not in check, not through a threatened
    // square, not onto one — are judged with the OPPONENT's movement rules: a
    // cross-variant board is where the rule is least like its single-variant
    // self. Against xiongqi the face is such a rule: the xiongqi King
    // threatens every square of an open file it stands on.
    //
    // `(label, position, content, the position after — or `None` where the
    // half-move is illegal, is skipped, and the chain stays empty)`.
    let cases: &[(&str, &str, &str, Option<&str>)] = &[
        (
            "chess castles kingside against an ōgi opponent",
            "4k^3/8/8/8/8/8/8/4K^2+R / W/j",
            r#"["e1","g1",null]"#,
            Some("4k^3/8/8/8/8/8/8/5RK^1 / j/W"),
        ),
        (
            "chess castles kingside against a xiongqi King off the transit's files",
            "3k^4/8/8/8/8/8/8/4K^2+R / W/c",
            r#"["e1","g1",null]"#,
            Some("3k^4/8/8/8/8/8/8/5RK^1 / c/W"),
        ),
        (
            "the face of the xiongqi King on the f-file forbids the same castling",
            "5k^2/8/8/8/8/8/8/4K^2-R / W/c",
            r#"["e1","g1",null]"#,
            None,
        ),
        (
            "an ōgi King two squares toward its Rook is no castling",
            "4k^3/8/8/8/8/8/8/R3K^3 / J/w",
            r#"["e1","c1",null]"#,
            None,
        ),
        (
            "a xiongqi King two squares toward its Chariot is no castling",
            "3k^4/8/8/8/8/8/8/R3K^3 / C/w",
            r#"["e1","c1",null]"#,
            None,
        ),
    ];

    for (label, position, content, expected) in cases {
        let session = Session::new(position, &[content]);
        let natural = session.replay();
        assert_eq!(termination(&natural), None, "{label}");
        match expected {
            Some(after) => {
                assert_eq!(natural.chain.len(), 1, "{label}: the castling is applied");
                assert_eq!(ongoing_feen(&natural), *after, "{label}");
            }
            None => {
                assert!(natural.is_empty(), "{label}: an illegal Ply is skipped");
                assert_eq!(ongoing_feen(&natural), *position, "{label}");
            }
        }
    }
}

#[test]
fn cross_variant_capture_feeds_the_ogi_hand_and_the_drop_is_played() {
    // ōgi (first) versus chess (second), from the pairing's initial position:
    //
    //   1. F d3-d4   d7-d5      the two foot soldiers meet
    //   2. F d4xd5              a Fu takes straight ahead, and an ŌGI capturer
    //                           turns the chess Pawn into a piece of its OWN
    //                           case: first's hand gains a droppable Fu
    //   2. …  Q d8xd5           a CHESS capturer keeps the Fu's original case:
    //                           second's hand gains an inert, first-cased token
    //   3. F*d3                 first drops the Fu it gained, on the file its
    //                           own Fu has left — the drop belongs to the ōgi
    //                           side, whatever the opponent's variant
    let session = Session::new(
        "-rnbqk^bn-r/+p+p+p+p+p+p+p+p/8/8/8/FFFFFFFF/1B4R1/LNS+GK^SNL / J/w",
        &[
            r#"["d3","d4",null]"#,
            r#"["d7","d5",null]"#,
            r#"["d4","d5",null]"#,
            r#"["d8","d5",null]"#,
            r#"[null,"d3","fu"]"#,
        ],
    );
    let natural = session.replay();
    assert_eq!(natural.chain.len(), 5, "the drop must join the chain");
    assert_eq!(termination(&natural), None);
    // The end position: the dropped Fu stands on d3, first's hand is spent, and
    // second holds the single first-cased token it can never play.
    assert_eq!(
        ongoing_feen(&natural),
        "-rnb1k^bn-r/+p+p+p1+p+p+p+p/8/3q4/8/FFFFFFFF/1B4R1/LNS+GK^SNL /F w/J"
    );

    // Still ongoing at the cutoff, both clocks healthy: the invocation resolves
    // as the residual resignation, against whoever invoked.
    assert_eq!(session.rule(SECOND).status(), Status::Resignation);
    assert_eq!(session.rule(SECOND).outcome(), Outcome3::FirstWins);
    assert_eq!(session.rule(FIRST).outcome(), Outcome3::SecondWins);
}

#[test]
fn the_cannon_changes_camp_twice_and_both_players_drop() {
    // ōgi (first) versus xiongqi (second), from the pairing's initial
    // position — the one pairing in which a captured piece changes camp and
    // keeps its style (*Kernel — Sanki* §I.6):
    //
    //   1. F c3-c4   C b7-b4    the Cannon comes down its open file
    //   2. F b3xb4              the Fu takes it: a PRISONER (F') in first's hand
    //   2. …  S h6-h5
    //   3. F'*a5                first drops the Prisoner before a Soldier
    //   3. …  S a6xa5           the Soldier takes it: a CANNON again, in
    //                           second's hand and in second's own case
    //   4. F h3-h4   C*e5+      second drops the Cannon, with check over the
    //                           Fu on e3
    //
    // Each drop is hand availability read on the position the chain has
    // reached: the two names, `prisoner` and `cannon`, are one piece.
    let session = Session::new(
        "rhbek^bhr/1c4c1/s1ssss1s/8/8/FFFFFFFF/1B4R1/LNS+GK^SNL / J/c",
        &[
            r#"["c3","c4",null]"#,
            r#"["b7","b4",null]"#,
            r#"["b3","b4",null]"#,
            r#"["h6","h5",null]"#,
            r#"[null,"a5","prisoner"]"#,
            r#"["a6","a5",null]"#,
            r#"["h3","h4",null]"#,
            r#"[null,"e5","cannon"]"#,
        ],
    );
    let natural = session.replay();
    assert_eq!(natural.chain.len(), 8, "both drops must join the chain");
    assert_eq!(termination(&natural), None);
    assert_eq!(
        ongoing_feen(&natural),
        "rhbek^bhr/6c1/2ssss2/s3c2s/1FF4F/F2FFFF1/1B4R1/LNS+G-K^SNL / J/c"
    );

    // A name is dropped from the hand that holds it: before the capture the
    // ōgi hand holds no Prisoner, and the Ply is skipped.
    let early = Session::new(
        "rhbek^bhr/1c4c1/s1ssss1s/8/8/FFFFFFFF/1B4R1/LNS+GK^SNL / J/c",
        &[r#"[null,"a5","prisoner"]"#],
    );
    assert!(early.replay().is_empty());
}

#[test]
fn cross_variant_uchifuzume_is_skipped_never_a_loss() {
    // ōgi (first) versus chess (second): first's only published half-move is a
    // Fu drop that would mate the CHESS King — the Knight holds g8, the Free
    // Gold g7 and the Fu itself. Uchifuzume is a rule of the dropper's variant,
    // not the mated side's, so the drop is illegal here just as it is against
    // an ōgi King. An illegal candidate is skipped, never sanctioned
    // (Statuses — Sanki §Verdict resolution: there is no `illegalmove`), so
    // the slot stays unfilled and the chain is empty.
    let position = "7k^/+p7/5N+G1/8/8/8/8/4K^3 F/ J/w";
    let session = Session::new(position, &[r#"[null,"h7","fu"]"#]);
    let natural = session.replay();
    assert!(natural.is_empty());
    assert_eq!(natural.next_half_move(), 1);
    assert_eq!(termination(&natural), None);
    assert_eq!(ongoing_feen(&natural), position);

    // The illegal drop costs first nothing: it is second's invocation that
    // resolves, as a residual resignation against second.
    let result = session.rule(SECOND);
    assert_eq!(result.status(), Status::Resignation);
    assert_eq!(result.outcome(), Outcome3::FirstWins);
}

/// Seven half-moves from the xiongqi/chess initial position: the Soldier walks
/// `a3-a4-a5-a6`, crossing its river on a5, and answers `b7-b5` with `a6xb6` —
/// the **sideways** en passant only a Soldier past the river has. The captured
/// Pawn keeps its own (second) case in first's inert tray.
const SIDEWAYS_EN_PASSANT_LINE: [&str; 7] = [
    r#"["a3","a4",null]"#,
    r#"["g8","f6",null]"#,
    r#"["a4","a5",null]"#,
    r#"["f6","g8",null]"#,
    r#"["a5","a6",null]"#,
    r#"["b7","b5",null]"#,
    r#"["a6","b6",null]"#,
];

#[test]
fn xiongqi_sideways_en_passant_is_played_in_a_cross_variant_session() {
    let session = Session::new(
        "-rnbqk^bn-r/+p+p+p+p+p+p+p+p/8/8/8/S1SSSS1S/1C4C1/RHBEK^BHR / C/w",
        &SIDEWAYS_EN_PASSANT_LINE,
    );
    let natural = session.replay();
    assert_eq!(
        natural.chain.len(),
        7,
        "the sideways en-passant capture must be selected and applied"
    );
    assert_eq!(termination(&natural), None);
    // b5 is empty and the Soldier stands on b6, past its river (`+S`): the
    // victim was taken on the square it had skipped past, and it sits in
    // first's hand still cased as second — a xiongqi capturer keeps the
    // original case.
    assert_eq!(
        ongoing_feen(&natural),
        "-rnbqk^bn-r/+p1+p+p+p+p+p+p/1+S6/8/8/2SSSS1S/1C4C1/RHBEK^BHR p/ w/C"
    );

    // The ōgi mirror of the same opening: an ōgi Fu on a6 has no en passant at
    // all (neither sideways nor diagonally), so the seventh half-move is
    // illegal, is skipped, and the chain stops one short.
    let mirrored = Session::new(
        "-rnbqk^bn-r/+p+p+p+p+p+p+p+p/8/8/8/FFFFFFFF/1B4R1/LNS+GK^SNL / J/w",
        &SIDEWAYS_EN_PASSANT_LINE,
    );
    let natural = mirrored.replay();
    assert_eq!(natural.chain.len(), 6);
    assert_eq!(natural.next_half_move(), 7);
    assert_eq!(termination(&natural), None);
}
