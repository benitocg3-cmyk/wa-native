//! WorkAdventure map document and runtime entity collection adapter.
use crate::{network, world::World};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::BTreeMap;
use url::Url;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub map_url: String,
    #[serde(default)] entities: BTreeMap<String, Entity>,
    #[serde(default)] areas: Vec<Area>,
    #[serde(default)] entity_collections: Vec<CollectionSource>,
}
#[derive(Deserialize)]
struct Entity {
    x: f32, y: f32,
    #[serde(rename = "prefabRef")] prefab_ref: Option<PrefabRef>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrefabRef { collection_name: String, id: String }
#[derive(Deserialize)]
struct CollectionSource { url: String, #[serde(rename = "type")] kind: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Collection { collection_name: String, collection: Vec<Prefab> }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Prefab {
    id: String, image_path: String,
    #[serde(default)] collision_grid: Vec<Vec<u8>>,
    #[serde(default)] depth_offset: f32,
}
#[derive(Deserialize)]
pub struct Area {
    #[serde(default)] pub id:String,
    pub x: f32, pub y: f32, pub width: f32, pub height: f32,
    #[serde(default)] pub name: String,
    #[serde(default)] pub properties: Vec<serde_json::Value>,
}
impl Area {
    pub fn restricted(&self) -> bool {
        self.properties.iter().any(|p| matches!(p.get("type").and_then(|v|v.as_str()),
            Some("restrictedRightsPropertyData" | "personalAreaPropertyData" | "lockableAreaPropertyData" | "maxUsersInAreaPropertyData")))
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}
pub struct Object { pub x: f32, pub y: f32, pub depth_offset: f32, pub url: String }
#[derive(Default)]
pub struct Scene { pub objects: Vec<Object>, pub areas: Vec<Area>, pub unresolved: usize }

fn resource(base: &Url, reference: &str) -> Result<Url, String> {
    let candidate = base.join(reference).map_err(|_| "URL de ressource WAM invalide.")?;
    if base.scheme() == "https" && candidate.scheme() != "https" {
        return Err("Ressource WAM sans HTTPS refusée.".into());
    }
    network::validated_url(candidate.as_str())
}
fn fetch<T: serde::de::DeserializeOwned>(client: &Client, url: &Url) -> Result<T, String> {
    let data = network::bytes(client.get(url.clone()).send().map_err(|_| "Ressource WAM inaccessible.")?)?;
    serde_json::from_slice(&data).map_err(|_| "Document WAM/collection incompatible.".into())
}
impl Document {
    pub fn load(client: &Client, url: &Url) -> Result<Self, String> { fetch(client, url) }
    pub fn tiled_url(&self, base: &Url) -> Result<Url, String> { resource(base, &self.map_url) }
    pub fn instantiate(self, client: &Client, base: &Url, additional_collections: &[String], world: &mut World) -> Scene {
        let mut scene = Scene { areas: self.areas, ..Scene::default() };
        let mut prefabs = BTreeMap::new();
        let declared = self.entity_collections.into_iter().filter(|s| matches!(s.kind.as_str(), "file" | "marketplace")).map(|s| s.url);
        for reference in declared.chain(additional_collections.iter().cloned()).take(32) {
            let Ok(url) = resource(base, &reference) else { continue };
            let Ok(collection) = fetch::<Collection>(client, &url) else { continue };
            for prefab in collection.collection.into_iter().take(5000) {
                if prefabs.len() >= 10_000 { break; }
                let Ok(image) = resource(&url, &prefab.image_path) else { continue };
                prefabs.insert((collection.collection_name.clone(), prefab.id.clone()), (prefab, image.to_string()));
            }
        }
        // Fail closed for access-control areas until server-authorized rights are available.
        for area in &scene.areas {
            if area.restricted() { block_rect(world,area.x,area.y,area.width,area.height); }
        }
        let entity_count = self.entities.len();
        scene.unresolved += entity_count.saturating_sub(10_000);
        for (_, entity) in self.entities.into_iter().take(10_000) {
            let Some(reference) = entity.prefab_ref else { scene.unresolved += 1; continue };
            let Some((prefab, image)) = prefabs.get(&(reference.collection_name, reference.id)) else {
                scene.unresolved += 1; continue;
            };
            if !entity.x.is_finite() || !entity.y.is_finite() { scene.unresolved += 1; continue; }
            for (row, line) in prefab.collision_grid.iter().take(128).enumerate() {
                for (col, value) in line.iter().take(128).enumerate() {
                    if *value == 1 {
                        block_rect(world, entity.x + col as f32 * 32., entity.y + row as f32 * 32., 32., 32.);
                    }
                }
            }
            scene.objects.push(Object { x: entity.x, y: entity.y,
                depth_offset: prefab.depth_offset, url: image.clone() });
        }
        // Prefer a default WAM start area with a walkable tile.
        if let Some(area) = scene.areas.iter().find(|a| a.properties.iter().any(|p|
            p.get("type").and_then(|v| v.as_str()) == Some("start") &&
            p.get("isDefault").and_then(|v| v.as_bool()) == Some(true))) {
            let tw = world.tile_width as f32; let th = world.tile_height as f32;
            'search: for y in 0..world.height as i32 {
                for x in 0..world.width as i32 {
                    if area.contains((x as f32 + 0.5)*tw,(y as f32 + 0.5)*th) && world.can_walk(x,y) {
                        world.spawn = (x,y); break 'search;
                    }
                }
            }
        }
        world.ensure_spawn();
        scene
    }
}
fn block_rect(world: &mut World, x: f32, y: f32, w: f32, h: f32) {
    let tw=world.tile_width as f32; let th=world.tile_height as f32;
    let x0=(x/tw).floor().clamp(0., world.width as f32) as usize;
    let y0=(y/th).floor().clamp(0., world.height as f32) as usize;
    let x1=((x+w)/tw).ceil().clamp(0., world.width as f32) as usize;
    let y1=((y+h)/th).ceil().clamp(0., world.height as f32) as usize;
    for row in y0..y1 { for col in x0..x1 { world.obstacles[row*world.width+col]=true; } }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn access_control_area_is_recognized() {
        let area: Area = serde_json::from_str(r#"{"x":0,"y":0,"width":32,"height":32,"properties":[{"type":"restrictedRightsPropertyData","readTags":["member"]}]}"#).unwrap();
        assert!(area.restricted());
    }
    #[test] fn rectangle_collision_uses_map_tile_dimensions() {
        let mut world = World::demo();
        block_rect(&mut world, 32., 32., 32., 32.);
        assert!(!world.can_walk(1,1));
    }
}
