//! rust-strike-core — deterministic CS2-style FPS simulation shared by the
//! authoritative server and the predicting client.
//!
//! Fixed 128 Hz tick, Source-style movement, CS2 weapon/economy/round values,
//! swept-AABB collision. No I/O — pure simulation + events.

pub mod collision;
pub mod consts;
pub mod events;
pub mod grenades;
pub mod hitbox;
pub mod lagcomp;
pub mod map;
pub mod math;
pub mod movement;
pub mod player;
pub mod round;
pub mod weapons;
pub mod world;

pub use events::GameEvent;
pub use lagcomp::{LagComp, LagEntry, LagHistory};
pub use map::{Map, Team};
pub use player::{PlayerCmd, PlayerState};
pub use round::{Phase, RoundState, WinReason};
pub use weapons::{WeaponDef, WeaponId};
pub use world::{GameConfig, GameWorld};
