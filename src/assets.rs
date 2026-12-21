//! Runtime-loaded tile atlases; no bundled assets from an existing world.
use crate::{network, world::{TilesetDef, World, GID_MASK}};
use eframe::egui::{self, Pos2, Rect, TextureHandle};
use reqwest::blocking::Client;
use std::io::Cursor;
use url::Url;

const MAX_RGBA: u64 = 48 * 1024 * 1024;
const MAX_ATLASES: usize = 16;

#[derive(Clone, Debug)]
pub struct AtlasLayout {
    pub first: u32,
    pub count: u32,
    pub columns: u32,
    pub tile_w: u32,
    pub tile_h: u32,
    pub margin: u32,
    pub spacing: u32,
    pub width: u32,
    pub height: u32,
}

impl AtlasLayout {
    fn new(first: u32, def: &TilesetDef, width: u32, height: u32) -> Option<Self> {
        if first == 0 || def.tilewidth == 0 || def.tileheight == 0 { return None; }
        let usable_w = width.checked_sub(def.margin.checked_mul(2)?)?;
        let usable_h = height.checked_sub(def.margin.checked_mul(2)?)?;
        let columns = usable_w.checked_add(def.spacing)? / def.tilewidth.checked_add(def.spacing)?;
        let rows = usable_h.checked_add(def.spacing)? / def.tileheight.checked_add(def.spacing)?;
        if columns == 0 || rows == 0 || (def.columns != 0 && def.columns != columns) { return None; }
        let capacity = columns.checked_mul(rows)?;
        let count = if def.tilecount == 0 { capacity } else { def.tilecount.min(capacity) };
        Some(Self { first, count, columns, tile_w: def.tilewidth, tile_h: def.tileheight,
            margin: def.margin, spacing: def.spacing, width, height })
    }

    fn bounds(&self, gid: u32) -> Option<Rect> {
        let local = (gid & GID_MASK).checked_sub(self.first)?;
        if local >= self.count { return None; }
        let x = self.margin + (local % self.columns) * (self.tile_w + self.spacing);
        let y = self.margin + (local / self.columns) * (self.tile_h + self.spacing);
        Some(Rect::from_min_max(Pos2::new(x as f32 / self.width as f32, y as f32 / self.height as f32),
            Pos2::new((x + self.tile_w) as f32 / self.width as f32, (y + self.tile_h) as f32 / self.height as f32)))
    }

    // Orthogonal Tiled transforms: diagonal swap first, then horizontal/vertical.
    pub fn uv_corners(&self, raw: u32) -> Option<[Pos2; 4]> {
        let r = self.bounds(raw)?;
        let corners = [(0.0,0.0), (1.0,0.0), (1.0,1.0), (0.0,1.0)];
        Some(corners.map(|(mut x, mut y)| {
            if raw & 0x8000_0000 != 0 { x = 1.0 - x; }
            if raw & 0x4000_0000 != 0 { y = 1.0 - y; }
            if raw & 0x2000_0000 != 0 { std::mem::swap(&mut x, &mut y); }
            Pos2::new(r.min.x + r.width() * x, r.min.y + r.height() * y)
        }))
    }
}

pub struct AtlasPayload { pub layout: AtlasLayout, pub rgba: Vec<u8> }
pub struct Atlas { pub layout: AtlasLayout, pub texture: TextureHandle }
impl AtlasPayload {
    pub fn upload(self, ctx: &egui::Context) -> Atlas {
        let size = [self.layout.width as usize, self.layout.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &self.rgba);
        let texture = ctx.load_texture(format!("tiles-{}", self.layout.first), image, egui::TextureOptions::NEAREST);
        Atlas { layout: self.layout, texture }
    }
}

fn asset_url(base: &Url, reference: &str) -> Result<Url, String> {
    let candidate = base.join(reference).map_err(|_| "URL de ressource invalide.")?;
    // Remote maps cannot direct the client to an HTTP loopback service.
    if base.scheme() == "https" && candidate.scheme() != "https" {
        return Err("Ressource distante sans HTTPS refusée.".into());
    }
    network::validated_url(candidate.as_str())
}

fn get(client: &Client, url: &Url) -> Result<Vec<u8>, String> {
    network::bytes(client.get(url.clone()).send().map_err(|_| "Ressource inaccessible.")?)
}

fn decode_atlas(first: u32, def: &TilesetDef, bytes: Vec<u8>, budget: u64) -> Result<AtlasPayload, String> {
    let reader = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format()
        .map_err(|_| "Format d'image inconnu.")?;
    let (width, height) = reader.into_dimensions().map_err(|_| "Dimensions d'image invalides.")?;
    let cost = u64::from(width) * u64::from(height) * 4;
    if width == 0 || height == 0 || width > 4096 || height > 4096 || cost > budget {
        return Err("Budget des textures dépassé.".into());
    }
    let layout = AtlasLayout::new(first, def, width, height).ok_or("Atlas incompatible.")?;
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()
        .map_err(|_| "Image invalide.")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(MAX_RGBA);
    reader.limits(limits);
    let rgba = reader.decode().map_err(|_| "Décodage de texture impossible.")?.to_rgba8().into_raw();
    Ok(AtlasPayload { layout, rgba })
}

pub fn load(client: &Client, map_url: &Url, world: &mut World) -> (Vec<AtlasPayload>, usize) {
    let mut payloads = Vec::new();
    let mut failures = 0;
    let mut remaining = MAX_RGBA;
    let sets = std::mem::take(&mut world.tilesets);
    let mut iter = sets.into_iter();
    for set in iter.by_ref().take(MAX_ATLASES) {
        let result = (|| {
            let (base, definition) = if let Some(source) = set.source.as_deref() {
                let url = asset_url(map_url, source)?;
                let def: TilesetDef = serde_json::from_slice(&get(client, &url)?)
                    .map_err(|_| "Tileset externe non JSON.")?;
                (url, def)
            } else { (map_url.clone(), set.definition) };
            world.apply_collisions(set.firstgid, &definition);
            let image = definition.image.as_deref().ok_or("Atlas sans image unique.")?;
            let url = asset_url(&base, image)?;
            decode_atlas(set.firstgid, &definition, get(client, &url)?, remaining)
        })();
        match result {
            Ok(payload) => {
                remaining = remaining.saturating_sub(payload.rgba.len() as u64);
                payloads.push(payload);
            }
            Err(_) => failures += 1,
        }
    }
    failures += iter.count();
    world.ensure_spawn();
    payloads.sort_by_key(|p| p.layout.first);
    (payloads, failures)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atlas_with_margin_and_spacing_and_flip() {
        let def = TilesetDef { tilewidth: 16, tileheight: 16, columns: 2, tilecount: 2,
            margin: 2, spacing: 1, ..Default::default() };
        let layout = AtlasLayout::new(1, &def, 37, 20).unwrap();
        let base = layout.uv_corners(2).unwrap();
        let flipped = layout.uv_corners(0x8000_0002).unwrap();
        assert_eq!(base[0], flipped[1]);
        assert!(layout.bounds(3).is_none());
    }
    #[test]
    fn image_bytes_are_bounded_and_decoded() {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(16, 16).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let def = TilesetDef { tilewidth: 16, tileheight: 16, columns: 1, ..Default::default() };
        let png = bytes.into_inner();
        assert!(decode_atlas(1, &def, png.clone(), 32).is_err());
        let payload = decode_atlas(1, &def, png, 1024).unwrap();
        assert_eq!(payload.rgba.len(), 1024);
    }
}
