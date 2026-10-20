//! Round state machine (de_ mode, MR12), bomb state and the economy.

use crate::consts::*;
use crate::map::Team;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Pre-match practice; instant respawn, no economy.
    Warmup,
    Freeze,
    Live,
    PostRound,
    MatchOver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinReason {
    Elimination,
    BombExploded,
    BombDefused,
    Timeout,
}

impl WinReason {
    pub fn text(self) -> &'static str {
        match self {
            WinReason::Elimination => "Elimination",
            WinReason::BombExploded => "Target bombed",
            WinReason::BombDefused => "Bomb defused",
            WinReason::Timeout => "Target saved",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BombState {
    /// Carried by a T (look up `has_bomb` on players).
    Carried,
    Dropped { pos: glam::Vec3 },
    Planted { pos: glam::Vec3, explode_tick: u64, planted_by: u8 },
    Defused { pos: glam::Vec3 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyItem {
    Deagle,
    Ak47,
    M4a1s,
    Awp,
    Kevlar,
    KevlarHelmet,
    DefuseKit,
    He,
    Flash,
    Smoke,
}

impl BuyItem {
    pub fn price(self) -> u32 {
        match self {
            BuyItem::Deagle => PRICE_DEAGLE,
            BuyItem::Ak47 => PRICE_AK47,
            BuyItem::M4a1s => PRICE_M4A1S,
            BuyItem::Awp => PRICE_AWP,
            BuyItem::Kevlar => PRICE_KEVLAR,
            BuyItem::KevlarHelmet => PRICE_KEVLAR_HELMET,
            BuyItem::DefuseKit => PRICE_DEFUSE_KIT,
            BuyItem::He => PRICE_HE,
            BuyItem::Flash => PRICE_FLASH,
            BuyItem::Smoke => PRICE_SMOKE,
        }
    }

    pub fn parse(s: &str) -> Option<BuyItem> {
        Some(match s.to_ascii_lowercase().as_str() {
            "deagle" => BuyItem::Deagle,
            "ak47" | "ak" => BuyItem::Ak47,
            "m4a1s" | "m4" | "m4a1" => BuyItem::M4a1s,
            "awp" => BuyItem::Awp,
            "kevlar" | "vest" => BuyItem::Kevlar,
            "vesthelm" => BuyItem::KevlarHelmet,
            "defuser" | "kit" => BuyItem::DefuseKit,
            "he" | "hegrenade" => BuyItem::He,
            "flash" | "flashbang" => BuyItem::Flash,
            "smoke" => BuyItem::Smoke,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct RoundState {
    pub phase: Phase,
    pub phase_end_tick: u64,
    /// 1-based round number (0 in warmup).
    pub round_num: u32,
    pub score_t: u32,
    pub score_ct: u32,
    pub loss_streak_t: u32,
    pub loss_streak_ct: u32,
    pub bomb: BombState,
    /// Live phase ends here (timeout); unused once the bomb is planted.
    pub live_end_tick: u64,
    /// Last tick players may buy.
    pub buy_end_tick: u64,
    pub winner: Option<Team>,
    pub reason: Option<WinReason>,
    /// Set during PostRound; consumed by start_round.
    pub match_over: bool,
    pub planted_by: Option<u8>,
    pub defused_by: Option<u8>,
}

impl RoundState {
    pub fn warmup() -> RoundState {
        RoundState {
            phase: Phase::Warmup,
            phase_end_tick: 0,
            round_num: 0,
            score_t: 0,
            score_ct: 0,
            loss_streak_t: 0,
            loss_streak_ct: 0,
            bomb: BombState::Carried,
            live_end_tick: 0,
            buy_end_tick: 0,
            winner: None,
            reason: None,
            match_over: false,
            planted_by: None,
            defused_by: None,
        }
    }

    pub fn can_buy(&self, tick: u64) -> bool {
        match self.phase {
            Phase::Warmup => true,
            Phase::Freeze => true,
            Phase::Live => tick < self.buy_end_tick,
            _ => false,
        }
    }
}

/// Payout money at round end. Mutates player money + loss streaks + scores.
/// `players` is indexed by player id.
pub fn payout(
    round: &mut RoundState,
    players: &mut [crate::player::PlayerState],
    winner: Option<Team>,
    reason: WinReason,
    defused_by: Option<u8>,
    planter: Option<u8>,
) {
    let Some(winner) = winner else { return };
    round.score_t += (winner == Team::T) as u32;
    round.score_ct += (winner == Team::CT) as u32;

    // Loss bonus bookkeeping (CS2: winner's streak decays by one).
    let (loser, win_reward) = match (winner, reason) {
        (Team::T, WinReason::BombExploded) => (Team::CT, WIN_BOMB_REWARD),
        (Team::CT, WinReason::BombDefused) => (Team::T, WIN_BOMB_REWARD),
        (Team::CT, WinReason::Timeout) => (Team::T, WIN_TIMEOUT_REWARD),
        (_, _) => (winner.other(), WIN_ELIMINATION_REWARD),
    };
    let streak = match loser {
        Team::T => &mut round.loss_streak_t,
        Team::CT => &mut round.loss_streak_ct,
    };
    *streak = (*streak + 1).min(4);
    let loss_bonus = LOSS_BONUS_BASE + LOSS_BONUS_STEP * streak.saturating_sub(1);
    match winner {
        Team::T => round.loss_streak_ct = round.loss_streak_ct.saturating_sub(1),
        Team::CT => round.loss_streak_t = round.loss_streak_t.saturating_sub(1),
    }

    for p in players.iter_mut() {
        let Some(team) = p.team else { continue };
        let pay = if team == winner { win_reward } else { loss_bonus };
        p.money = (p.money + pay).min(MAX_MONEY);
    }
    // Personal bonuses.
    for (pid, bonus) in [(defused_by, DEFUSER_BONUS), (planter, PLANTER_BONUS)] {
        if let Some(pid) = pid {
            p_money_add(&mut players[pid as usize], bonus);
        }
    }
}

fn p_money_add(p: &mut crate::player::PlayerState, bonus: u32) {
    p.money = (p.money + bonus).min(MAX_MONEY);
}

/// Reset economy at halftime / match start.
pub fn reset_economy(round: &mut RoundState, players: &mut [crate::player::PlayerState]) {
    round.loss_streak_t = 0;
    round.loss_streak_ct = 0;
    for p in players.iter_mut() {
        p.money = START_MONEY;
    }
}
