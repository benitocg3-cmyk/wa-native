//! Lazy, bounded runtime texture loading for WAM entities and layered avatars.
use crate::network;
use eframe::egui::{self, TextureHandle};
use std::{collections::{HashMap, HashSet}, io::Cursor, sync::mpsc::{self, Receiver, SyncSender}};
const BUDGET: usize = 24 * 1024 * 1024;
const MAX_TEXTURES: usize = 256;
struct Image { size: [usize; 2], rgba: Vec<u8> }
struct Entry { texture: TextureHandle, bytes: usize, touched: u64 }
pub struct Cache {
    request: SyncSender<String>, response: Receiver<(String, Option<Image>)>,
    pending: HashSet<String>, failed: HashSet<String>,
    entries: HashMap<String, Entry>, bytes: usize, frame: u64,
}
impl Cache {
    pub fn new(ctx: egui::Context) -> Self {
        let (request, work) = mpsc::sync_channel::<String>(16);
        let (result, response) = mpsc::sync_channel(2);
        std::thread::spawn(move || {
            let client = network::asset_client().ok();
            while let Ok(url) = work.recv() {
                let image = client.as_ref().and_then(|client| load(client, &url).ok());
                if result.send((url,image)).is_err() { break; }
                ctx.request_repaint();
            }
        });
        Self { request, response, pending: HashSet::new(), failed: HashSet::new(),
            entries: HashMap::new(), bytes: 0, frame: 0 }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        while let Ok((url, image)) = self.response.try_recv() {
            if !self.pending.remove(&url) { continue; }
            let Some(image) = image else {
                if self.failed.len() < 1024 { self.failed.insert(url); }
                continue;
            };
            let bytes = image.rgba.len();
            while self.bytes + bytes > BUDGET || self.entries.len() >= MAX_TEXTURES {
                let Some(key) = self.entries.iter().min_by_key(|(_, entry)| entry.touched).map(|(key,_)| key.clone()) else { break; };
                if let Some(old) = self.entries.remove(&key) { self.bytes -= old.bytes; }
            }
            if self.bytes + bytes > BUDGET { continue; }
            let color = egui::ColorImage::from_rgba_unmultiplied(image.size, &image.rgba);
            let texture = ctx.load_texture(&url, color, egui::TextureOptions::NEAREST);
            self.entries.insert(url, Entry { texture, bytes, touched: self.frame });
            self.bytes += bytes;
        }
    }
    pub fn failed(&self,url:&str)->bool{self.failed.contains(url)}
    pub fn failed_count(&self)->usize{self.failed.len()}
    pub fn get(&mut self, url: &str) -> Option<&TextureHandle> {
        if let Some(entry) = self.entries.get_mut(url) {
            entry.touched = self.frame;
            return Some(&entry.texture);
        }
        if !self.pending.contains(url) && !self.failed.contains(url) && self.pending.len() < 18
            && self.request.try_send(url.to_owned()).is_ok() { self.pending.insert(url.to_owned()); }
        None
    }
}
fn load(client: &reqwest::blocking::Client, url: &str) -> Result<Image, String> {
    let url = network::validated_url(url)?;
    let bytes = network::bytes(client.get(url).send().map_err(|_| "Image inaccessible.")?)?;
    let reader = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format().map_err(|_| "Image invalide.")?;
    let (w,h) = reader.into_dimensions().map_err(|_| "Dimensions invalides.")?;
    if w == 0 || h == 0 || w > 2048 || h > 2048 || u64::from(w)*u64::from(h)*4 > 8*1024*1024 {
        return Err("Texture hors budget.".into());
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| "Image invalide.")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048); limits.max_image_height = Some(2048); limits.max_alloc = Some(16*1024*1024);
    reader.limits(limits);
    let rgba = reader.decode().map_err(|_| "Image non décodable.")?.to_rgba8().into_raw();
    Ok(Image { size: [w as usize,h as usize], rgba })
}
