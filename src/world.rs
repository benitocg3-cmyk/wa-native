//! An original tile preview model; no upstream maps, sprites or engine code.
use serde::Deserialize;

const MAX_SIDE: u32 = 512;
const GID_MASK: u32 = 0x0fff_ffff;

#[derive(Debug, Clone)]
pub struct World {
    pub width: usize,
    pub height: usize,
    pub tiles: Vec<u32>,
    pub obstacles: Vec<bool>,
    pub tile_width: i32,
    pub tile_height: i32,
    pub spawn: (i32, i32),
}

#[derive(Deserialize)]
struct TiledMap {
    width: u32,
    height: u32,
    #[serde(default = "tile_size", rename = "tilewidth")]
    tile_width: i32,
    #[serde(default = "tile_size", rename = "tileheight")]
    tile_height: i32,
    #[serde(default)]
    infinite: bool,
    #[serde(default)]
    orientation: String,
    #[serde(default)]
    layers: Vec<Layer>,
}

#[derive(Deserialize)]
struct Layer {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default = "visible")]
    visible: bool,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    data: Option<Vec<u32>>,
    #[serde(default)]
    layers: Vec<Layer>,
}

fn visible() -> bool { true }
fn tile_size() -> i32 { 32 }

impl World {
    pub fn demo() -> Self {
        let (width, height) = (18, 12);
        let mut tiles = vec![1; width * height];
        let mut obstacles = vec![false; width * height];
        for y in 0..height {
            for x in 0..width {
                let wall = x == 0 || y == 0 || x == width - 1 || y == height - 1;
                let furniture = (3..=5).contains(&x) && (3..=4).contains(&y)
                    || (12..=14).contains(&x) && (2..=3).contains(&y)
                    || (6..=8).contains(&x) && (8..=9).contains(&y);
                let idx = y * width + x;
                if wall { tiles[idx] = 2; obstacles[idx] = true; }
                else if furniture { tiles[idx] = 3; obstacles[idx] = true; }
                else if y == 6 { tiles[idx] = 4; }
            }
        }
        Self { width, height, tiles, obstacles, tile_width: 32, tile_height: 32, spawn: (2, 2) }
    }

    pub fn from_tiled(bytes: &[u8]) -> Result<Self, String> {
        let map: TiledMap = serde_json::from_slice(bytes)
            .map_err(|e| format!("JSON Tiled incompatible : {e}"))?;
        if map.infinite || map.orientation != "orthogonal" {
            return Err("Seules les cartes orthogonales finies sont prises en charge.".into());
        }
        if map.width == 0 || map.height == 0 || map.width > MAX_SIDE || map.height > MAX_SIDE {
            return Err("Dimensions non prises en charge (1 à 512 tuiles par axe).".into());
        }
        let (width, height) = (map.width as usize, map.height as usize);
        if !(1..=512).contains(&map.tile_width) || !(1..=512).contains(&map.tile_height) {
            return Err("Taille de tuile invalide.".into());
        }
        let mut world = Self { width, height, tiles: vec![0; width * height], obstacles: vec![false; width * height],
            tile_width: map.tile_width, tile_height: map.tile_height, spawn: ((width/2) as i32, (height/2) as i32) };
        let mut layer_count = 0;
        world.composite(&map.layers, 0, 0, &mut layer_count)?;
        if layer_count == 0 {
            return Err("Aucune couche de tuiles visible au format tableau JSON.".into());
        }
        Ok(world)
    }

    fn composite(&mut self, layers: &[Layer], dx: i64, dy: i64, count: &mut usize) -> Result<(), String> {
        for layer in layers.iter().filter(|l| l.visible) {
            let x0 = dx + i64::from(layer.x);
            let y0 = dy + i64::from(layer.y);
            if layer.kind == "group" {
                self.composite(&layer.layers, x0, y0, count)?;
            } else if layer.kind == "tilelayer" {
                let data = layer.data.as_ref().ok_or("Couche encodée ou compressée non prise en charge.")?;
                let (w, h) = (layer.width as usize, layer.height as usize);
                if w == 0 || h == 0 || w > MAX_SIDE as usize || h > MAX_SIDE as usize || data.len() != w * h {
                    return Err("Dimensions de couche incohérentes.".into());
                }
                *count += 1;
                for (idx, &raw_gid) in data.iter().enumerate() {
                    let gid = raw_gid & GID_MASK;
                    let x = x0 + (idx % w) as i64;
                    let y = y0 + (idx / w) as i64;
                    if gid != 0 && x >= 0 && y >= 0 && x < self.width as i64 && y < self.height as i64 {
                        if layer.name == "start" {
                            self.spawn = (x as i32, y as i32);
                        } else {
                            self.tiles[y as usize * self.width + x as usize] = gid;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn can_walk(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height
            && !self.obstacles[y as usize * self.width + x as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_boundaries_and_furniture() {
        let w = World::demo();
        assert!(w.can_walk(2, 2));
        assert!(!w.can_walk(0, 0));
        assert!(!w.can_walk(3, 3));
        assert!(!w.can_walk(-1, 2));
    }

    #[test]
    fn reads_visible_layers_and_removes_flip_bits() {
        let json = br#"{"width":2,"height":2,"orientation":"orthogonal","layers":[{"type":"tilelayer","width":2,"height":2,"data":[1,2,3,4]},{"type":"tilelayer","width":2,"height":2,"data":[0,2147483653,0,0]}]}"#;
        let w = World::from_tiled(json).unwrap();
        assert_eq!(w.tiles, vec![1, 5, 3, 4]);
    }

    #[test]
    fn rejects_dimension_and_data_errors() {
        assert!(World::from_tiled(br#"{"width":99999,"height":2,"orientation":"orthogonal"}"#).is_err());
        assert!(World::from_tiled(br#"{"width":2,"height":2,"orientation":"orthogonal","layers":[{"type":"tilelayer","width":2,"height":2,"data":[1]}]}"#).is_err());
    }
}
