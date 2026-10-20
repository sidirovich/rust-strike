//! Player state, input commands (CS2-compatible button model) and inventory.

use crate::map::Team;
use crate::weapons::{WeaponId, WeaponInst};
use glam::{Vec3, Vec3Swizzles};

/// Input buttons — same semantics as CS2's IN_* flags.
pub mod btn {
    pub const FORWARD: u16 = 1 << 0;
    pub const BACK: u16 = 1 << 1;
    pub const MOVELEFT: u16 = 1 << 2;
    pub const MOVERIGHT: u16 = 1 << 3;
    pub const JUMP: u16 = 1 << 4;
    pub const DUCK: u16 = 1 << 5;
    pub const WALK: u16 = 1 << 6;
    pub const USE: u16 = 1 << 7;
    pub const RELOAD: u16 = 1 << 8;
    pub const ATTACK: u16 = 1 << 9;
    pub const ATTACK2: u16 = 1 << 10;
}

/// Events attached to a tick's input command (sub-tick actions).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CmdEvent {
    /// Fire button pressed at fraction `frac` (0..1) through the tick (sub-tick shot).
    Shoot { frac: f32 },
    /// Secondary fire pressed (knife heavy attack).
    AltShoot { frac: f32 },
    /// Secondary fire press on a scoped weapon (AWP zoom toggle).
    ZoomToggle,
    /// Number-key weapon selection.
    SelectSlot { slot: u8 },
    /// G — drop handled as delete for MVP (no ground items yet).
    DropWeapon,
    /// Purchase attempt (validated by the sim).
    Buy { item: crate::round::BuyItem },
}

/// One tick of player input (a "usercmd").
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerCmd {
    pub tick: u64,
    pub buttons: u16,
    pub yaw: f32,
    pub pitch: f32,
    pub events: Vec<CmdEvent>,
}

impl PlayerCmd {
    pub fn empty(tick: u64) -> PlayerCmd {
        PlayerCmd { tick, buttons: 0, yaw: 0.0, pitch: 0.0, events: Vec::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveSlot {
    Primary,
    Secondary,
    Knife,
    Grenade(usize),
    C4,
}

#[derive(Debug, Clone)]
pub struct Inventory {
    pub primary: Option<WeaponInst>,
    pub secondary: Option<WeaponInst>,
    pub grenades: Vec<WeaponInst>, // max 4 total (1 HE + 2 flash + 1 smoke)
    pub c4: bool,
    pub defuse_kit: bool,
    pub active: ActiveSlot,
}

impl Inventory {
    pub fn default_for(team: Team) -> Inventory {
        Inventory {
            primary: None,
            secondary: Some(match team {
                Team::T => WeaponInst::new(WeaponId::Glock),
                Team::CT => WeaponInst::new(WeaponId::UspS),
            }),
            grenades: Vec::new(),
            c4: false,
            defuse_kit: false,
            active: ActiveSlot::Secondary,
        }
    }

    pub fn reset_to_default(&mut self, team: Team) {
        *self = Inventory::default_for(team);
    }

    pub fn active_inst(&self) -> Option<&WeaponInst> {
        match self.active {
            ActiveSlot::Primary => self.primary.as_ref(),
            ActiveSlot::Secondary => self.secondary.as_ref(),
            ActiveSlot::Knife => None, // knife is implicit
            ActiveSlot::Grenade(i) => self.grenades.get(i),
            ActiveSlot::C4 => None,
        }
    }

    pub fn active_inst_mut(&mut self) -> Option<&mut WeaponInst> {
        match self.active {
            ActiveSlot::Primary => self.primary.as_mut(),
            ActiveSlot::Secondary => self.secondary.as_mut(),
            ActiveSlot::Knife => None,
            ActiveSlot::Grenade(i) => self.grenades.get_mut(i),
            ActiveSlot::C4 => None,
        }
    }

    pub fn active_id(&self) -> WeaponId {
        match self.active {
            ActiveSlot::Primary => self.primary.as_ref().map_or(WeaponId::Knife, |w| w.id),
            ActiveSlot::Secondary => self.secondary.as_ref().map_or(WeaponId::Knife, |w| w.id),
            ActiveSlot::Knife | ActiveSlot::C4 => WeaponId::Knife,
            ActiveSlot::Grenade(i) => self.grenades.get(i).map_or(WeaponId::Knife, |w| w.id),
        }
    }

    pub fn select_slot(&mut self, slot: u8) {
        let target = match slot {
            1 => Some(ActiveSlot::Primary),
            2 => Some(ActiveSlot::Secondary),
            3 => Some(ActiveSlot::Knife),
            4 => None, // cycle grenades
            5 => Some(ActiveSlot::C4),
            _ => None,
        };
        match (slot, target) {
            (1, Some(_)) => {
                if self.primary.is_some() {
                    self.active = ActiveSlot::Primary;
                }
            }
            (2, Some(_)) => {
                if self.secondary.is_some() {
                    self.active = ActiveSlot::Secondary;
                }
            }
            (3, _) => self.active = ActiveSlot::Knife,
            (4, _) => {
                if !self.grenades.is_empty() {
                    match self.active {
                        ActiveSlot::Grenade(i) => {
                            self.active = ActiveSlot::Grenade((i + 1) % self.grenades.len());
                        }
                        _ => self.active = ActiveSlot::Grenade(0),
                    }
                }
            }
            (5, _) => {
                if self.c4 {
                    self.active = ActiveSlot::C4;
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone)]
pub struct FireState {
    /// Tick when the weapon may fire again (cycle time).
    pub next_fire_tick: u64,
    /// Tick when reload completes.
    pub reload_end_tick: u64,
    /// Tick when deploy (switch) animation completes.
    pub deploy_end_tick: u64,
    /// Current spray pattern index.
    pub spray_index: u32,
    pub last_fire_tick: u64,
    /// Accumulated fire inaccuracy (degrees).
    pub inaccuracy_fire: f32,
    /// Aim recoil punch applied to view & bullets (degrees, pitch up positive).
    pub punch_pitch: f32,
    pub punch_yaw: f32,
    /// AWP zoom level 0..2.
    pub zoom: u8,
    /// Attack2 toggle lock (avoid re-trigger while held).
    pub attack2_locked: bool,
}

impl Default for FireState {
    fn default() -> Self {
        FireState {
            next_fire_tick: 0,
            reload_end_tick: 0,
            deploy_end_tick: 0,
            spray_index: 0,
            last_fire_tick: 0,
            inaccuracy_fire: 0.0,
            punch_pitch: 0.0,
            punch_yaw: 0.0,
            zoom: 0,
            attack2_locked: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayerState {
    pub id: u8,
    pub name: String,
    pub team: Option<Team>,
    /// Feet position (center of hull bottom).
    pub origin: Vec3,
    pub velocity: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// 0 = standing, 1 = fully ducked.
    pub duck_amount: f32,
    pub ducking: bool,
    pub on_ground: bool,
    pub jump_stamina: f32,
    pub alive: bool,
    pub health: i32,
    pub armor: i32,
    pub helmet: bool,
    pub money: u32,
    pub kills: u32,
    pub deaths: u32,
    pub has_bomb: bool,
    pub inv: Inventory,
    pub fire: FireState,
    /// Progress of bomb plant / defuse in seconds.
    pub plant_progress: f32,
    pub defuse_progress: f32,
    /// Blind: full until `blind_until`, then fades over fade ticks.
    pub blind_until_tick: u64,
    pub blind_fade_ticks: u64,
    pub last_attacker: Option<u8>,
    pub last_attacker_tick: u64,
    /// Spawn index rotation.
    pub spawn_idx: usize,
    pub next_footstep_tick: u64,
}

impl PlayerState {
    pub fn new(id: u8, name: String) -> PlayerState {
        PlayerState {
            id,
            name,
            team: None,
            origin: Vec3::ZERO,
            velocity: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            duck_amount: 0.0,
            ducking: false,
            on_ground: false,
            jump_stamina: 0.0,
            alive: false,
            health: 100,
            armor: 0,
            helmet: false,
            money: crate::consts::START_MONEY,
            kills: 0,
            deaths: 0,
            has_bomb: false,
            inv: Inventory::default_for(Team::T),
            fire: FireState::default(),
            plant_progress: 0.0,
            defuse_progress: 0.0,
            blind_until_tick: 0,
            blind_fade_ticks: 60,
            last_attacker: None,
            last_attacker_tick: 0,
            spawn_idx: 0,
            next_footstep_tick: 0,
        }
    }

    pub fn eye_height(&self) -> f32 {
        crate::consts::EYE_STAND
            + (crate::consts::EYE_DUCK - crate::consts::EYE_STAND) * self.duck_amount
    }

    pub fn eye_pos(&self) -> Vec3 {
        self.origin + Vec3::new(0.0, self.eye_height(), 0.0)
    }

    pub fn hull_height(&self) -> f32 {
        crate::consts::HULL_STAND_HEIGHT
            + (crate::consts::HULL_DUCK_HEIGHT - crate::consts::HULL_STAND_HEIGHT) * self.duck_amount
    }

    pub fn hull_half(&self) -> Vec3 {
        Vec3::new(
            crate::consts::HULL_WIDTH * 0.5,
            self.hull_height() * 0.5,
            crate::consts::HULL_WIDTH * 0.5,
        )
    }

    pub fn hull_center(&self) -> Vec3 {
        self.origin + Vec3::new(0.0, self.hull_height() * 0.5, 0.0)
    }

    pub fn max_speed(&self, buttons: u16) -> f32 {
        let w = self.inv.active_id().def();
        let mut s = w.move_speed.min(crate::consts::MAX_SPEED);
        if self.duck_amount > 0.5 {
            s *= crate::consts::DUCK_FACTOR;
        } else if buttons & crate::player::btn::WALK != 0 {
            s *= crate::consts::WALK_FACTOR;
        }
        s
    }

    pub fn is_blind(&self, tick: u64) -> f32 {
        if tick >= self.blind_until_tick {
            0.0
        } else {
            let remain = self.blind_until_tick - tick;
            let fade = self.blind_fade_ticks.max(1);
            if remain >= fade {
                1.0
            } else {
                remain as f32 / fade as f32
            }
        }
    }

    pub fn horizontal_speed(&self) -> f32 {
        self.velocity.xz().length()
    }
}
