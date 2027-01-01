use anyhow::{Result, ensure};

/// A monitor in logical desktop pixels, after scale and rotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Tile {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Tile {
    fn in_bounds(self) -> bool {
        (-1_000_000..=1_000_000).contains(&self.x)
            && (-1_000_000..=1_000_000).contains(&self.y)
            && (1..=65_536).contains(&self.w)
            && (1..=65_536).contains(&self.h)
    }

    fn intersection(self, other: Self) -> (i32, i32) {
        (
            (self.x + self.w).min(other.x + other.w) - self.x.max(other.x),
            (self.y + self.h).min(other.y + other.h) - self.y.max(other.y),
        )
    }

    fn overlaps(self, other: Self) -> bool {
        let (w, h) = self.intersection(other);
        w > 0 && h > 0
    }

    fn adjacent(self, other: Self, minimum: i32) -> bool {
        let (w, h) = self.intersection(other);
        (w == 0 && h >= minimum.min(self.h).min(other.h))
            || (h == 0 && w >= minimum.min(self.w).min(other.w))
    }
}

pub fn validate(tiles: &[Tile]) -> Result<()> {
    ensure!(!tiles.is_empty(), "No displays to arrange");
    ensure!(
        tiles.iter().all(|t| t.in_bounds()),
        "Invalid display dimensions or coordinates"
    );
    for (i, tile) in tiles.iter().enumerate() {
        ensure!(
            !tiles[..i].iter().any(|other| tile.overlaps(*other)),
            "Displays cannot overlap"
        );
    }
    let mut reached = vec![false; tiles.len()];
    reached[0] = true;
    let mut pending = vec![0];
    while let Some(i) = pending.pop() {
        for (j, other) in tiles.iter().enumerate() {
            if !reached[j] && tiles[i].adjacent(*other, 1) {
                reached[j] = true;
                pending.push(j);
            }
        }
    }
    ensure!(
        reached.into_iter().all(|v| v),
        "Join all displays along their edges so the pointer can reach them"
    );
    Ok(())
}

// Keep enough of the edge available to cross comfortably, even near a corner.
const CROSSING: i32 = 64;

fn align(wanted: i32, size: i32, start: i32, span: i32) -> i32 {
    let margin = CROSSING.min(size).min(span);
    let end = start + span - size;
    let nearest = [start, start + (span - size) / 2, end]
        .into_iter()
        .min_by_key(|p| p.abs_diff(wanted))
        .unwrap();
    if nearest.abs_diff(wanted) <= margin as u32 {
        nearest
    } else {
        wanted.clamp(start - size + margin, start + span - margin)
    }
}

/// Project the requested top-left corner onto the closest free monitor edge.
/// Other tiles may temporarily be disconnected while the user is rearranging them.
pub fn snap(tiles: &[Tile], index: usize, x: i32, y: i32) -> Option<Tile> {
    let moving = *tiles.get(index)?;
    if !tiles.iter().all(|t| t.in_bounds()) {
        return None;
    }
    let fixed = || tiles[..index].iter().chain(&tiles[index + 1..]).copied();
    let mut best = None;
    let mut consider = |left, top| {
        let tile = Tile {
            x: left,
            y: top,
            ..moving
        };
        if !tile.in_bounds()
            || fixed().any(|t| tile.overlaps(t))
            || !fixed().any(|t| tile.adjacent(t, CROSSING))
        {
            return;
        }
        let distance = u64::from(x.abs_diff(left)).pow(2) + u64::from(y.abs_diff(top)).pow(2);
        if best.is_none_or(|(d, _)| distance < d) {
            best = Some((distance, tile));
        }
    };
    for t in fixed() {
        for top in [t.y - moving.h, t.y + t.h] {
            consider(align(x, moving.w, t.x, t.w), top);
        }
        for left in [t.x - moving.w, t.x + t.w] {
            consider(left, align(y, moving.h, t.y, t.h));
            // If another display blocks the projection, try the corner between them.
            for other in fixed() {
                consider(left, other.y - moving.h);
                consider(left, other.y + other.h);
            }
        }
    }
    best.map(|(_, tile)| tile)
}

/// A setup and each of its members are keyed by physical identity, never by port.
pub type Arrangement = std::collections::BTreeMap<String, Tile>;

pub fn key(monitor: &super::Monitor) -> String {
    super::setup_key(std::slice::from_ref(monitor)).expect("a single identity is unique")
}

pub fn tile(rule: &super::Rule) -> Result<Tile> {
    let (w, h) = super::logical_size(&rule.mode, rule.scale, rule.transform)?;
    Ok(Tile {
        x: rule.x,
        y: rule.y,
        w,
        h,
    })
}

pub fn capture(monitors: &[super::Monitor], rules: &[super::Rule]) -> Result<Arrangement> {
    monitors
        .iter()
        .map(|m| {
            let rule = rules
                .iter()
                .find(|r| r.output == m.name)
                .ok_or_else(|| anyhow::anyhow!("Missing output {}", m.name))?;
            Ok((key(m), tile(rule)?))
        })
        .collect()
}

/// Only positions are editable. Reject stale dimensions before changing any output.
pub fn place(
    monitors: &[super::Monitor],
    rules: &mut [super::Rule],
    layout: &Arrangement,
) -> Result<()> {
    ensure!(
        monitors.len() == layout.len() && rules.len() == monitors.len(),
        "Displays changed. Reopen Arrange."
    );
    let tiles: Vec<_> = layout.values().copied().collect();
    validate(&tiles)?;
    let min_x = tiles.iter().map(|t| t.x).min().unwrap();
    let min_y = tiles.iter().map(|t| t.y).min().unwrap();
    for m in monitors {
        let saved = layout
            .get(&key(m))
            .ok_or_else(|| anyhow::anyhow!("Displays changed. Reopen Arrange."))?;
        let rule = rules
            .iter_mut()
            .find(|r| r.output == m.name)
            .ok_or_else(|| anyhow::anyhow!("Missing output {}", m.name))?;
        let size = tile(rule)?;
        ensure!(
            (saved.w, saved.h) == (size.w, size.h),
            "Display size changed. Reopen Arrange."
        );
        rule.x = saved.x - min_x;
        rule.y = saved.y - min_y;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Tile = Tile {
        x: 0,
        y: 0,
        w: 2560,
        h: 1440,
    };
    const LAPTOP: Tile = Tile {
        x: 0,
        y: 0,
        w: 1600,
        h: 900,
    };

    #[test]
    fn laptop_snaps_to_either_end_or_below_the_row() {
        let tiles = [LAPTOP, SCREEN, Tile { x: 2560, ..SCREEN }];
        for (x, y, expected) in [
            (5060, 298, (5120, 270)),
            (-1590, 530, (-1600, 540)),
            (1750, 1480, (1750, 1440)),
            (460, -940, (480, -900)),
        ] {
            let tile = snap(&tiles, 0, x, y).unwrap();
            assert_eq!((tile.x, tile.y), expected);
            validate(&[tiles[1], tile, tiles[2]]).unwrap();
        }
    }

    #[test]
    fn blocked_projections_slide_to_the_inner_corner() {
        let tiles = [
            SCREEN,
            Tile {
                x: 2560,
                h: 800,
                ..SCREEN
            },
            LAPTOP,
        ];
        let tile = snap(&tiles, 2, 2490, 750).unwrap();
        assert_eq!((tile.x, tile.y), (2560, 800));
        validate(&[tiles[0], tiles[1], tile]).unwrap();
    }

    #[test]
    fn disconnected_clusters_corners_gaps_and_overlaps_are_rejected() {
        let other = Tile { x: 2560, ..SCREEN };
        validate(&[SCREEN, other]).unwrap();
        assert!(
            validate(&[
                SCREEN,
                other,
                Tile { x: 6000, ..SCREEN },
                Tile { x: 8560, ..SCREEN }
            ])
            .is_err()
        );
        assert!(validate(&[SCREEN, Tile { y: 1440, ..other }]).is_err());
        assert!(validate(&[SCREEN, Tile { x: 2561, ..other }]).is_err());
        assert!(validate(&[SCREEN, Tile { x: 2559, ..other }]).is_err());
    }

    #[test]
    fn malformed_geometry_cannot_overflow() {
        assert!(validate(&[]).is_err());
        for bad in [
            Tile { w: 0, ..SCREEN },
            Tile {
                y: i32::MIN,
                ..SCREEN
            },
            Tile {
                h: i32::MAX,
                ..SCREEN
            },
        ] {
            assert!(validate(&[SCREEN, bad]).is_err());
            assert_eq!(snap(&[SCREEN, bad], 0, 0, 0), None);
        }
        assert!(snap(&[SCREEN, LAPTOP], 1, i32::MIN, i32::MAX).is_some());
        assert_eq!(snap(&[SCREEN], 1, 0, 0), None);
    }
}
