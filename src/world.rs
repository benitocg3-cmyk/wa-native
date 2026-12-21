//! Native tile data, bounded decoded layers and collision metadata.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use std::io::Read;

const MAX_SIDE: u32 = 512;
const MAX_CELLS: usize = 2_000_000;
pub const GID_MASK: u32 = 0x0fff_ffff;

#[derive(Debug, Clone)]
pub struct World {
    pub width: usize,
    pub height: usize,
    pub tiles: Vec<u32>, // composite fallback
    pub layers: Vec<Vec<u32>>, // ordered layers, flags preserved
    pub layer_info:Vec<LayerInfo>,
    pub script_refs:Vec<String>,
    pub scripts_classic:bool,
    pub obstacles: Vec<bool>,
    pub collision_gids: Vec<u32>,
    pub tilesets: Vec<TilesetRef>,
    pub tile_width: i32,
    pub tile_height: i32,
    pub spawn: (i32, i32),
}

#[derive(Debug,Clone)]
pub struct LayerInfo {pub name:String,pub visible:bool,pub collision:bool,pub properties:Vec<Property>}
#[derive(Debug, Clone, Deserialize)]
pub struct TilesetRef {
    pub firstgid: u32,
    pub source: Option<String>,
    #[serde(flatten)]
    pub definition: TilesetDef,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TilesetDef {
    pub image: Option<String>,
    #[serde(default)] pub tilewidth: u32,
    #[serde(default)] pub tileheight: u32,
    #[serde(default)] pub columns: u32,
    #[serde(default)] pub tilecount: u32,
    #[serde(default)] pub margin: u32,
    #[serde(default)] pub spacing: u32,
    #[serde(default)] pub tiles: Vec<TileDef>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TileDef {
    pub id: u32,
    #[serde(default)] pub properties: Vec<Property>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct Property { pub name: String, pub value: serde_json::Value }

#[derive(Deserialize)]
struct TiledMap {
    width: u32,
    height: u32,
    #[serde(default = "tile_size", rename = "tilewidth")] tile_width: i32,
    #[serde(default = "tile_size", rename = "tileheight")] tile_height: i32,
    #[serde(default)] infinite: bool,
    #[serde(default)] orientation: String,
    #[serde(default)] layers: Vec<Layer>,
    #[serde(default)] tilesets: Vec<TilesetRef>,
    #[serde(default)] properties:Vec<Property>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TileData {
    Array(Vec<u32>),
    Base64(String),
}
#[derive(Deserialize)]
struct Layer {
    #[serde(rename = "type")] kind: String,
    #[serde(default)] name: String,
    #[serde(default = "visible")] visible: bool,
    #[serde(default)] width: u32,
    #[serde(default)] height: u32,
    #[serde(default)] x: i32,
    #[serde(default)] y: i32,
    #[serde(default)] data: Option<TileData>,
    #[serde(default)] compression: String,
    #[serde(default)] layers: Vec<Layer>,
    #[serde(default)] properties: Vec<Property>,
}

fn visible() -> bool { true }
fn tile_size() -> i32 { 32 }
fn property_true(properties: &[Property], name: &str) -> bool {
    properties.iter().any(|p| p.name == name && p.value.as_bool() == Some(true))
}

fn decode(data: &TileData, compression: &str, expected: usize) -> Result<Vec<u32>, String> {
    match data {
        TileData::Array(a) if a.len() == expected => Ok(a.clone()),
        TileData::Array(_) => Err("Taille de couche incohérente.".into()),
        TileData::Base64(b64) => {
            let b64: String = b64.chars().filter(|ch| !ch.is_ascii_whitespace()).collect();
            let raw = STANDARD.decode(b64).map_err(|_| "Couche Base64 invalide.")?;
            let limit = expected.checked_mul(4).ok_or("Taille de couche incohérente.")?;
            let mut out = Vec::new();
            match compression {
                "" => out = raw,
                "zlib" => { flate2::read::ZlibDecoder::new(raw.as_slice()).take(limit as u64 + 1).read_to_end(&mut out).map_err(|_| "Zlib invalide.")?; }
                "gzip" => { flate2::read::GzDecoder::new(raw.as_slice()).take(limit as u64 + 1).read_to_end(&mut out).map_err(|_| "Gzip invalide.")?; }
                _ => return Err("Compression de carte non prise en charge.".into()),
            }
            if out.len() != limit { return Err("Taille de couche décompressée incohérente.".into()); }
            Ok(out.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
        }
    }
}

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
        Self { width, height, tiles, obstacles, layers: vec![],layer_info:vec![],script_refs:vec![],scripts_classic:false, collision_gids: vec![], tilesets: vec![], tile_width: 32, tile_height: 32, spawn: (2, 2) }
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
            layers: vec![],layer_info:vec![],script_refs:map.properties.iter().filter(|p|p.name=="script").filter_map(|p|p.value.as_str()).filter(|s|!s.trim().is_empty()&&s.len()<=2048).take(16).map(str::to_owned).collect(),scripts_classic:property_true(&map.properties,"scriptDisableModuleSupport"), collision_gids: vec![], tilesets: map.tilesets,
            tile_width: map.tile_width, tile_height: map.tile_height, spawn: ((width/2) as i32, (height/2) as i32) };
        let mut budget = 0;
        world.composite(&map.layers, 0, 0, true, "", &mut budget)?;
        if world.layers.is_empty()||!world.layer_info.iter().any(|l|l.visible) {
            return Err("Aucune couche de tuiles visible.".into());
        }
        let initial: Vec<_> = world.tilesets.iter().map(|t| (t.firstgid, t.definition.clone())).collect();
        for (first, def) in initial { world.apply_collisions(first, &def); }
        world.ensure_spawn();
        Ok(world)
    }

    fn composite(&mut self, layers: &[Layer], dx: i64, dy: i64, parent_visible: bool,prefix:&str, budget: &mut usize) -> Result<(), String> {
        for layer in layers {
            let x0 = dx + i64::from(layer.x);
            let y0 = dy + i64::from(layer.y);
            let visible = parent_visible && layer.visible;
            let name=if prefix.is_empty(){layer.name.clone()}else{format!("{prefix}/{}",layer.name)};
            if layer.kind == "group" {
                self.composite(&layer.layers, x0, y0, visible, &name, budget)?;
            } else if layer.kind == "tilelayer" {
                let start = layer.name == "start" || property_true(&layer.properties, "start");
                let collision_layer = property_true(&layer.properties, "collides");
                // Hidden layers remain available to native map scripts and collision rules.
                let data = layer.data.as_ref().ok_or("Couche de tuiles sans données.")?;
                let (w, h) = (layer.width as usize, layer.height as usize);
                if w == 0 || h == 0 || w > MAX_SIDE as usize || h > MAX_SIDE as usize {
                    return Err("Dimensions de couche incohérentes.".into());
                }
                *budget += w * h + self.width * self.height;
                if *budget > MAX_CELLS { return Err("Trop de données de couches (limite mémoire).".into()); }
                let data = decode(data, &layer.compression, w * h)?;
                let mut render_layer = vec![0; self.width * self.height];
                for (idx, &raw_gid) in data.iter().enumerate() {
                    let gid = raw_gid & GID_MASK;
                    let x = x0 + (idx % w) as i64;
                    let y = y0 + (idx / w) as i64;
                    if gid != 0 && x >= 0 && y >= 0 && x < self.width as i64 && y < self.height as i64 {
                        let dst = y as usize * self.width + x as usize;
                        if start { self.spawn = (x as i32, y as i32); }
                        if collision_layer { self.obstacles[dst] = true; }
                        if !start {
                            render_layer[dst] = raw_gid;
                            if visible{self.tiles[dst] = gid;}
                        }
                    }
                }
                if !start { self.layers.push(render_layer);self.layer_info.push(LayerInfo{name,visible,collision:collision_layer,properties:layer.properties.clone()}); }
            }
        }
        Ok(())
    }

    pub fn apply_collisions(&mut self, firstgid: u32, definition: &TilesetDef) {
        let mut blocked: Vec<u32> = definition.tiles.iter().filter(|t| property_true(&t.properties, "collides"))
            .filter_map(|t| firstgid.checked_add(t.id)).collect();
        blocked.sort_unstable();
        blocked.dedup();
        for layer in &self.layers {
            for (idx, gid) in layer.iter().enumerate() {
                if blocked.binary_search(&(gid & GID_MASK)).is_ok() { self.obstacles[idx] = true; }
            }
        }
        self.collision_gids.extend(blocked);
    }

    pub fn set_layer_visible(&mut self,name:&str,visible:bool)->bool{
        let mut changed=false;
        for info in &mut self.layer_info{
            if info.name==name||info.name.rsplit('/').next()==Some(name){
                changed|=info.visible!=visible;info.visible=visible;
            }
        }
        if changed{
            self.tiles.fill(0);
            for (layer,info) in self.layers.iter().zip(&self.layer_info){if info.visible{for (dst,gid) in self.tiles.iter_mut().zip(layer){if *gid&GID_MASK!=0{*dst=*gid&GID_MASK;}}}}
            // Visibility is visual only: collision permissions stay intact.
        }
        changed
    }
    pub fn active_layers(&self,x:i32,y:i32)->Vec<String>{
        if x<0||y<0||x as usize>=self.width||y as usize>=self.height{return vec![];}
        let idx=y as usize*self.width+x as usize;
        self.layers.iter().zip(&self.layer_info).filter(|(layer,_)|layer[idx]&GID_MASK!=0).map(|(_,info)|info.name.clone()).take(128).collect()
    }
    pub fn ensure_spawn(&mut self) {
        if self.can_walk(self.spawn.0, self.spawn.1) { return; }
        if let Some(idx) = self.tiles.iter().enumerate().find(|(i, gid)| **gid != 0 && !self.obstacles[*i]).map(|(i, _)| i) {
            self.spawn = ((idx % self.width) as i32, (idx / self.width) as i32);
        }
    }

    /// Shortest cardinal path, with a bounded search allocation and a 14s walk limit.
    pub fn path(&self,start:(i32,i32),end:(i32,i32))->Option<std::collections::VecDeque<(i32,i32)>>{
        if !self.can_walk(start.0,start.1)||!self.can_walk(end.0,end.1){return None;}
        let idx=|p:(i32,i32)|p.1 as usize*self.width+p.0 as usize;
        let start=idx(start);let end=idx(end);
        let mut pred=vec![u32::MAX;self.width*self.height];
        let mut q=std::collections::VecDeque::from([start]);pred[start]=start as u32;
        while let Some(at)=q.pop_front(){
            if at==end{
                let mut path=std::collections::VecDeque::new();let mut i=end;
                while i!=start{if path.len()>=140{return None;}path.push_front(((i%self.width) as i32,(i/self.width) as i32));i=pred[i] as usize;}
                return Some(path);
            }
            let x=(at%self.width) as i32;let y=(at/self.width) as i32;
            for (dx,dy) in [(0,-1),(1,0),(0,1),(-1,0)]{
                let p=(x+dx,y+dy);
                if self.can_walk(p.0,p.1){let i=idx(p);if pred[i]==u32::MAX{pred[i]=at as u32;q.push_back(i);}}
            }
        }
        None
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
        assert!(w.can_walk(2, 2)); assert!(!w.can_walk(0, 0));
        assert!(!w.can_walk(3, 3)); assert!(!w.can_walk(-1, 2));
    }
    #[test]
    fn preserves_layers_and_flip_bits() {
        let json = br#"{"width":2,"height":2,"orientation":"orthogonal","layers":[{"type":"tilelayer","width":2,"height":2,"data":[1,2,3,4]},{"type":"tilelayer","width":2,"height":2,"data":[0,2147483653,0,0]}]}"#;
        let w = World::from_tiled(json).unwrap();
        assert_eq!(w.tiles, vec![1, 5, 3, 4]);
        assert_eq!(w.layers[1][1], 2147483653);
    }
    #[test]
    fn reads_collision_and_hidden_spawn() {
        let json = br#"{"width":2,"height":2,"orientation":"orthogonal","tilesets":[{"firstgid":1,"tiles":[{"id":1,"properties":[{"name":"collides","value":true}]}]}],"layers":[{"type":"tilelayer","width":2,"height":2,"data":[1,2,1,1]},{"type":"tilelayer","name":"start","visible":false,"width":2,"height":2,"data":[1,0,0,0]}]}"#;
        let w = World::from_tiled(json).unwrap();
        assert_eq!(w.spawn, (0,0)); assert!(!w.can_walk(1,0)); assert!(w.can_walk(0,0));
    }
    #[test]
    fn base64_and_bounded_gzip() {
        let data = TileData::Base64(STANDARD.encode([1,0,0,0,2,0,0,0]));
        assert_eq!(decode(&data,"",2).unwrap(), vec![1,2]);
        assert!(decode(&data,"",1).is_err());
    }
    #[test]
    fn rejects_dimension_and_data_errors() {
        assert!(World::from_tiled(br#"{"width":99999,"height":2,"orientation":"orthogonal"}"#).is_err());
        assert!(World::from_tiled(br#"{"width":2,"height":2,"orientation":"orthogonal","layers":[{"type":"tilelayer","width":2,"height":2,"data":[1]}]}"#).is_err());
    }
}
