//! Map model + text map format.
//!
//! Format (one command per line, `//` comments):
//! ```text
//! map de_bazaar
//! brush floor  -2100 -1500 -64  2100 1500 0
//! zone  siteA  1000 -1200 0  1800 -500 160
//! spawn T   0 1200 0 90
//! spawn CT  0 -1200 0 -90
//! ```

use glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Team {
    T,
    CT,
}

impl Team {
    pub fn other(self) -> Team {
        match self {
            Team::T => Team::CT,
            Team::CT => Team::T,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrushKind {
    Floor,
    Wall,
    Crate,
    Metal,
    Steps,
    Roof,
}

impl BrushKind {
    pub fn parse(s: &str) -> Option<BrushKind> {
        Some(match s {
            "floor" => BrushKind::Floor,
            "wall" => BrushKind::Wall,
            "crate" => BrushKind::Crate,
            "metal" => BrushKind::Metal,
            "steps" => BrushKind::Steps,
            "roof" => BrushKind::Roof,
            _ => return None,
        })
    }

    /// Bullet penetration budget of the material (see `weapons::Penetration`).
    /// Thin cover — wooden crates and sheet metal — can be shot through;
    /// concrete walls, earth floors and roofs stop everything.
    pub fn pen_resist(self) -> f32 {
        match self {
            BrushKind::Crate => 14.0,
            BrushKind::Metal => 20.0,
            _ => f32::INFINITY,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Brush {
    pub min: Vec3,
    pub max: Vec3,
    pub kind: BrushKind,
}

impl Brush {
    /// Length of the chord a ray travelling along unit axis `a` cuts through
    /// this brush (the penetration path length inside the material).
    pub fn thickness_along(&self, a: usize) -> f32 {
        (self.max[a] - self.min[a]).abs()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneKind {
    SiteA,
    SiteB,
    BuyT,
    BuyCT,
}

#[derive(Debug, Clone, Copy)]
pub struct Zone {
    pub kind: ZoneKind,
    pub min: Vec3,
    pub max: Vec3,
}

impl Zone {
    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.z >= self.min.z && p.z <= self.max.z
    }
}

#[derive(Debug, Clone)]
pub struct Spawn {
    pub team: Team,
    pub pos: Vec3,
    pub yaw: f32,
}

#[derive(Debug, Clone)]
pub struct Map {
    pub name: String,
    pub brushes: Vec<Brush>,
    pub zones: Vec<Zone>,
    pub spawns: Vec<Spawn>,
}

impl Map {
    pub fn new(name: &str) -> Map {
        Map { name: name.into(), brushes: Vec::new(), zones: Vec::new(), spawns: Vec::new() }
    }

    pub fn zone_of(&self, p: Vec3, kind: ZoneKind) -> bool {
        self.zones.iter().any(|z| z.kind == kind && z.contains(p))
    }

    pub fn spawns_for(&self, team: Team) -> Vec<&Spawn> {
        self.spawns.iter().filter(|s| s.team == team).collect()
    }

    /// Solids relevant for collision (everything).
    pub fn solids(&self) -> &[Brush] {
        &self.brushes
    }

    pub fn parse(text: &str) -> Result<Map, String> {
        let mut map = Map::new("unnamed");
        for (ln, raw) in text.lines().enumerate() {
            let line = raw.split("//").next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            let toks: Vec<&str> = line.split_whitespace().collect();
            let err = |msg: &str| format!("map line {}: {msg}", ln + 1);
            match toks[0] {
                "map" => map.name = toks.get(1).ok_or_else(|| err("map needs a name"))?.to_string(),
                "brush" => {
                    let kind = BrushKind::parse(toks.get(1).copied().unwrap_or("wall"))
                        .ok_or_else(|| err("bad brush kind"))?;
                    let n: Vec<f32> = toks[2..8]
                        .iter()
                        .map(|v| v.parse().map_err(|_| err("bad number")))
                        .collect::<Result<_, _>>()?;
                    map.brushes.push(Brush {
                        min: Vec3::new(n[0], n[1], n[2]),
                        max: Vec3::new(n[3], n[4], n[5]),
                        kind,
                    });
                }
                "zone" => {
                    let kind = match toks.get(1) {
                        Some(&"siteA") => ZoneKind::SiteA,
                        Some(&"siteB") => ZoneKind::SiteB,
                        Some(&"buyT") => ZoneKind::BuyT,
                        Some(&"buyCT") => ZoneKind::BuyCT,
                        _ => return Err(err("bad zone kind")),
                    };
                    let n: Vec<f32> = toks[2..8]
                        .iter()
                        .map(|v| v.parse().map_err(|_| err("bad number")))
                        .collect::<Result<_, _>>()?;
                    map.zones.push(Zone {
                        kind,
                        min: Vec3::new(n[0], n[1], n[2]),
                        max: Vec3::new(n[3], n[4], n[5]),
                    });
                }
                "spawn" => {
                    let team = match toks.get(1) {
                        Some(&"T") => Team::T,
                        Some(&"CT") => Team::CT,
                        _ => return Err(err("bad team")),
                    };
                    let n: Vec<f32> = toks[2..6]
                        .iter()
                        .map(|v| v.parse().map_err(|_| err("bad number")))
                        .collect::<Result<_, _>>()?;
                    map.spawns.push(Spawn { team, pos: Vec3::new(n[0], n[1], n[2]), yaw: n[3] });
                }
                other => return Err(err(&format!("unknown command '{other}'"))),
            }
        }
        Ok(map)
    }
}

/// Built-in fallback map (same text as assets/maps/de_bazaar.map, kept in sync
/// for headless server use without asset files).
pub const DEFAULT_MAP_TEXT: &str = include_str!("../../../assets/maps/de_bazaar.map");

pub fn default_map() -> Map {
    Map::parse(DEFAULT_MAP_TEXT).expect("built-in map must parse")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_builtin_map() {
        let m = default_map();
        assert!(!m.brushes.is_empty());
        assert!(!m.spawns.is_empty());
        assert!(m.zones.iter().any(|z| z.kind == ZoneKind::SiteA));
    }
}
