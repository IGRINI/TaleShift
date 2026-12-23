use std::cmp::Reverse;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet, BinaryHeap, VecDeque};

use super::{generator::lattice, paths, AtlasHex, Biome, RoadSegment, SiteKind, WorldAtlas};

fn settlements(atlas: &WorldAtlas) -> BTreeSet<AtlasHex> {
    atlas
        .sites
        .iter()
        .filter(|s| matches!(s.kind, SiteKind::City | SiteKind::Village))
        .map(|s| s.hex())
        .filter(|&hex| atlas.tile(hex).is_some_and(|t| t.biome.is_land()))
        .collect()
}

fn terrain_cost(biome: Biome) -> u32 {
    match biome {
        Biome::Plains => 10,
        Biome::Forest => 16,
        Biome::Hills | Biome::Desert | Biome::Tundra => 21,
        Biome::Wetlands => 32,
        Biome::Mountains => 56,
        Biome::Ocean | Biome::Coast => 0,
    }
}

fn component(components: &mut [usize], mut at: usize) -> usize {
    while components[at] != at {
        components[at] = components[components[at]];
        at = components[at];
    }
    at
}

fn connect(atlas: &WorldAtlas) -> Vec<RoadSegment> {
    let towns = settlements(atlas);
    if towns.len() < 2 {
        return Vec::new();
    }
    let tiles = &atlas.tiles;
    let (width, height) = (atlas.settings.width, atlas.settings.height);
    let river_edges: BTreeSet<_> = atlas
        .geography
        .rivers
        .iter()
        .map(|e| RoadSegment::between(e.from, e.to))
        .collect();
    let cost = |i: usize, j: usize| {
        let edge = RoadSegment::between(tiles[i].hex(), tiles[j].hex());
        let jitter = lattice(atlas.seed ^ 341, i.min(j) as i32, i.max(j) as i32);
        terrain_cost(tiles[i].biome)
            + terrain_cost(tiles[j].biome)
            + (9.0 * jitter) as u32
            + if river_edges.contains(&edge) { 300 } else { 0 }
    };
    let mut distance = vec![u32::MAX; tiles.len()];
    let mut owner = vec![usize::MAX; tiles.len()];
    let mut previous = vec![None; tiles.len()];
    let mut frontier = BinaryHeap::new();
    let mut components: Vec<_> = (0..towns.len()).collect();
    for (id, town) in towns.into_iter().enumerate() {
        let i = town.index(width);
        distance[i] = 0;
        owner[i] = id;
        frontier.push(Reverse((0, i)));
    }
    while let Some(Reverse((so_far, i))) = frontier.pop() {
        if distance[i] != so_far {
            continue;
        }
        for hex in tiles[i].hex().neighbors(width, height) {
            let j = hex.index(width);
            if tiles[j].biome.is_land() {
                let total = so_far + cost(i, j);
                if total < distance[j] {
                    distance[j] = total;
                    owner[j] = owner[i];
                    previous[j] = Some(i);
                    frontier.push(Reverse((total, j)));
                }
            }
        }
    }
    let mut links = Vec::new();
    for (i, tile) in tiles
        .iter()
        .enumerate()
        .filter(|(i, _)| owner[*i] != usize::MAX)
    {
        for hex in tile.hex().neighbors(width, height) {
            let j = hex.index(width);
            if j > i && owner[j] != usize::MAX && owner[i] != owner[j] {
                links.push((distance[i] + cost(i, j) + distance[j], i, j));
            }
        }
    }
    links.sort_unstable();
    let mut roads = BTreeSet::new();
    let edge = |i: usize, j: usize| RoadSegment::between(tiles[i].hex(), tiles[j].hex());
    for (_, i, j) in links {
        let left = component(&mut components, owner[i]);
        let right = component(&mut components, owner[j]);
        if left == right {
            continue;
        }
        components[left] = right;
        roads.insert(edge(i, j));
        for mut at in [i, j] {
            while let Some(next) = previous[at] {
                if !roads.insert(edge(at, next)) {
                    break;
                }
                at = next;
            }
        }
    }
    roads.into_iter().collect()
}

impl WorldAtlas {
    /// Shortest mapped road distance in kilometers to each connected hex.
    pub fn road_distances_from(&self, hex: AtlasHex) -> BTreeMap<AtlasHex, u32> {
        self.traverse_roads(hex, |_, _| {})
    }

    pub(super) fn road_path(&self, from: AtlasHex, to: AtlasHex) -> Option<Vec<AtlasHex>> {
        let mut next = BTreeMap::new();
        self.traverse_roads(to, |at, neighbor| {
            next.insert(neighbor, at);
        });
        let mut path = vec![from];
        let mut current = from;
        while current != to {
            current = *next.get(&current)?;
            path.push(current);
        }
        Some(path)
    }

    fn traverse_roads(
        &self,
        hex: AtlasHex,
        mut discover: impl FnMut(AtlasHex, AtlasHex),
    ) -> BTreeMap<AtlasHex, u32> {
        let mut neighbors = BTreeMap::<_, Vec<_>>::new();
        for road in &self.geography.roads {
            neighbors.entry(road.from).or_default().push(road.to);
            neighbors.entry(road.to).or_default().push(road.from);
        }
        let mut distances = BTreeMap::new();
        if !neighbors.contains_key(&hex) {
            return distances;
        }
        let mut pending = VecDeque::from([hex]);
        distances.insert(hex, 0);
        while let Some(at) = pending.pop_front() {
            let next_km = distances[&at] + u32::from(self.settings.km_per_hex);
            for &next in &neighbors[&at] {
                if let Entry::Vacant(entry) = distances.entry(next) {
                    entry.insert(next_km);
                    discover(at, next);
                    pending.push_back(next);
                }
            }
        }
        distances
    }

    pub(super) fn rebuild_roads(&mut self) {
        self.geography.roads = connect(self);
        self.geography.bridges = paths::bridges(&self.geography.roads, &self.geography.rivers);
    }
}

pub(super) fn repair(previous: &WorldAtlas, next: &mut WorldAtlas) {
    let terrain_changed = previous
        .tiles
        .iter()
        .zip(&next.tiles)
        .any(|(a, b)| a.biome != b.biome);
    if terrain_changed || settlements(previous) != settlements(next) {
        next.rebuild_roads();
    }
}

pub(super) fn validate(atlas: &WorldAtlas) -> Result<(), String> {
    let roads = &atlas.geography.roads;
    let land = |hex| atlas.tile(hex).is_some_and(|tile| tile.biome.is_land());
    if roads.windows(2).any(|pair| pair[0] >= pair[1])
        || roads
            .iter()
            .any(|e| e.from >= e.to || e.from.distance(e.to) != 1 || !land(e.from) || !land(e.to))
    {
        return Err(
            "Road segments must be unique, sorted connections between adjacent land hexes".into(),
        );
    }
    if paths::bridges(roads, &atlas.geography.rivers) != atlas.geography.bridges {
        return Err("Bridges must mark the intersections of the map's roads and rivers".into());
    }
    Ok(())
}
