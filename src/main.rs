#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod network;
mod protocol;
mod live;
mod world;
mod assets;
mod benchmark;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use world::World;
use std::collections::BTreeMap;
use protocol::{Position, View};

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 660.0])
            .with_min_inner_size([620.0, 460.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("WA Native", options, Box::new(|cc| {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        Ok(Box::new(NativeApp::new()))
    }))
}

struct NativeApp {
    world: World,
    player: (i32, i32),
    remote: bool,
    room: String,
    pusher: String,
    title: String,
    status: String,
    pending: Option<Receiver<Result<network::Preview, String>>>,
    last_step: Instant,
    meter: benchmark::Meter,
    atlases: Vec<assets::Atlas>,
    missing_atlases: usize,
    wam_base_only: bool,
    zoom: f32,
    loaded: Option<(String, String)>,
    session: Option<live::Session>,
    joined: bool,
    player_name: String,
    peers: BTreeMap<i32, protocol::Peer>,
}

impl NativeApp {
    fn new() -> Self {
        Self {
            world: World::demo(), player: (2, 2), remote: false,
            room: String::new(), pusher: String::new(),
            title: "Atelier de démonstration".into(),
            status: "Hors ligne · aucun serveur contacté".into(),
            pending: None,
            last_step: Instant::now(),
            meter: benchmark::Meter::new(), atlases: vec![], missing_atlases: 0, wam_base_only: false, zoom: 1.0,
            loaded: None, session: None, joined: false, player_name: "Visiteur".into(), peers: BTreeMap::new(),
        }
    }

    fn load(&mut self, ctx: &egui::Context) {
        let room = self.room.clone();
        let pusher = self.pusher.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.pending = Some(rx);
        self.status = "Récupération des métadonnées et de la carte…".into();
        std::thread::spawn(move || {
            let _ = tx.send(network::discover(&room, &pusher));
            ctx.request_repaint();
        });
    }

    fn demo(&mut self) {
        self.disconnect();
        self.loaded = None;
        self.atlases.clear();
        self.missing_atlases = 0;
        self.wam_base_only = false;
        self.zoom = 1.0;
        self.world = World::demo();
        self.remote = false;
        self.player = (2, 2);
        self.title = "Atelier de démonstration".into();
        self.status = "Hors ligne · aucun serveur contacté".into();
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let result = self.pending.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(Ok(preview))) => {
                self.title = preview.name;
                self.world = preview.world;
                self.atlases.clear();
                self.atlases = preview.atlases.into_iter().map(|a| a.upload(ctx)).collect();
                self.missing_atlases = preview.missing_atlases;
                self.wam_base_only = preview.wam_base_only;
                self.zoom = 1.0;
                self.player = self.world.spawn;
                self.loaded = Some((preview.room_url, preview.pusher_url));
                self.remote = true;
                self.status = "Carte chargée · aperçu statique, sans connexion multijoueur".into();
                self.pending = None;
            }
            Some(Ok(Err(e))) => {
                self.status = format!("Échec : {e}");
                self.pending = None;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.status = "La tâche réseau s'est interrompue.".into();
                self.pending = None;
            }
            _ => {}
        }
    }

    fn disconnect(&mut self) {
        self.session = None;
        self.joined = false;
        self.peers.clear();
    }

    fn location(&self, direction: i32) -> Position {
        Position { x: self.player.0 * self.world.tile_width + self.world.tile_width / 2,
            y: self.player.1 * self.world.tile_height + self.world.tile_height / 2, direction, moving: false }
    }

    fn join(&mut self, ctx: &egui::Context) {
        if let Some((room, pusher)) = self.loaded.clone() {
            let initial = self.location(2);
            let viewport = View { left: initial.x.saturating_sub(320), top: initial.y.saturating_sub(240),
                right: initial.x.saturating_add(320), bottom: initial.y.saturating_add(240) };
            self.session = Some(live::start(room, pusher, self.player_name.trim().to_owned(), initial, viewport, ctx.clone()));
            self.status = "Connexion native expérimentale…".into();
        }
    }

    fn poll_live(&mut self) {
        let mut ended = None;
        if let Some(session) = self.session.as_ref() {
            for _ in 0..256 {
                match session.inbox.try_recv() {
                    Ok(live::Update::Joined(_id)) => {
                        self.joined = true;
                        self.status = "Connecté au salon · présence uniquement ; média non implémenté".into();
                    }
                    Ok(live::Update::Enter(peer)) => { self.peers.insert(peer.id, peer); }
                    Ok(live::Update::Move(peer)) => {
                        if let Some(old) = self.peers.get_mut(&peer.id) { old.position = peer.position; }
                    }
                    Ok(live::Update::Leave(id)) => { self.peers.remove(&id); }
                    Ok(live::Update::End(reason)) => { ended = Some(reason); break; }
                    Err(mpsc::TryRecvError::Disconnected) => { ended = Some("Connexion terminée.".into()); break; }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        if let Some(reason) = ended { self.disconnect(); self.status = reason; }
    }

    fn move_player(&mut self, ctx: &egui::Context) {
        if (self.remote && !self.joined) || ctx.wants_keyboard_input() {
            return;
        }
        let delta = ctx.input(|i| {
            if i.key_down(egui::Key::ArrowUp) { (0, -1) }
            else if i.key_down(egui::Key::ArrowDown) { (0, 1) }
            else if i.key_down(egui::Key::ArrowLeft) { (-1, 0) }
            else if i.key_down(egui::Key::ArrowRight) { (1, 0) }
            else { (0, 0) }
        });
        if delta != (0, 0) {
            let interval = Duration::from_millis(95);
            if self.last_step.elapsed() >= interval {
                let candidate = (self.player.0 + delta.0, self.player.1 + delta.1);
                if self.world.can_walk(candidate.0, candidate.1) {
                    self.player = candidate;
                    let direction = match delta { (0, -1) => 0, (1, 0) => 1, (0, 1) => 2, _ => 3 };
                    if let Some(session) = &self.session { session.move_to(self.location(direction)); }
                }
                self.last_step = Instant::now();
            }
            ctx.request_repaint_after(Duration::from_millis(32));
        }
    }

    fn render_world(&self, ui: &mut egui::Ui) {
        let available = ui.available_size().max(Vec2::splat(1.0));
        let (_, painter) = ui.allocate_painter(available, egui::Sense::hover());
        let rect = painter.clip_rect();
        let tile = (((rect.width() - 24.0) / self.world.width as f32)
            .min((rect.height() - 24.0) / self.world.height as f32).max(0.1) * self.zoom).max(0.1);
        let extent = Vec2::new(self.world.width as f32 * tile, self.world.height as f32 * tile);
        let origin = if self.zoom <= 1.0 { rect.center() - extent / 2.0 } else {
            rect.center() - Vec2::new((self.player.0 as f32 + 0.5) * tile, (self.player.1 as f32 + 0.5) * tile)
        };
        let x1 = ((rect.left() - origin.x) / tile).floor().max(0.0) as usize;
        let y1 = ((rect.top() - origin.y) / tile).floor().max(0.0) as usize;
        let x2 = (((rect.right() - origin.x) / tile).ceil().max(0.0) as usize).min(self.world.width);
        let y2 = (((rect.bottom() - origin.y) / tile).ceil().max(0.0) as usize).min(self.world.height);
        let shape_stride = (((x2.saturating_sub(x1) * y2.saturating_sub(y1)) as f32 / 40_000.0).sqrt().ceil() as usize).max(1);
        let stride = ((1.0 / tile).ceil() as usize).max(1).max(shape_stride);
        if !self.remote || self.atlases.is_empty() || stride > 1 {
            let mut mesh = egui::Mesh::default();
            for y in (y1..y2).step_by(stride) {
                for x in (x1..x2).step_by(stride) {
                    let gid = self.world.tiles[y*self.world.width+x];
                    let pos = origin + Vec2::new(x as f32 * tile, y as f32 * tile);
                    let size = Vec2::new(stride.min(self.world.width - x) as f32 * tile,
                        stride.min(self.world.height - y) as f32 * tile);
                    mesh.add_colored_rect(Rect::from_min_size(pos,size), tile_color(gid,self.remote));
                }
            }
            painter.add(egui::Shape::mesh(mesh));
        } else {
            // Batch quads per atlas and per visible layer, preserving layer order.
            for layer in &self.world.layers {
                let mut meshes: Vec<egui::Mesh> = self.atlases.iter().map(|atlas|
                    egui::Mesh::with_texture(atlas.texture.id())).collect();
                let mut fallback = egui::Mesh::default();
                for y in y1..y2 {
                    for x in x1..x2 {
                        let raw = layer[y*self.world.width+x];
                        if raw & world::GID_MASK == 0 { continue; }
                        let pos = origin + Vec2::new(x as f32 * tile, y as f32 * tile);
                        let quad = Rect::from_min_size(pos,Vec2::splat(tile));
                        if let Some((index,uv)) = self.atlases.iter().enumerate().rev()
                            .find_map(|(i,atlas)| atlas.layout.uv_corners(raw).map(|uv| (i,uv))) {
                            let mesh = &mut meshes[index];
                            let offset = mesh.vertices.len() as u32;
                            let points = [quad.left_top(), quad.right_top(), quad.right_bottom(), quad.left_bottom()];
                            for (point, uv) in points.into_iter().zip(uv) {
                                mesh.vertices.push(egui::epaint::Vertex { pos: point, uv, color: Color32::WHITE });
                            }
                            mesh.indices.extend([offset,offset+1,offset+2,offset,offset+2,offset+3]);
                        } else { fallback.add_colored_rect(quad,tile_color(raw & world::GID_MASK,true)); }
                    }
                }
                if !fallback.indices.is_empty() { painter.add(egui::Shape::mesh(fallback)); }
                for mesh in meshes {
                    if !mesh.indices.is_empty() { painter.add(egui::Shape::mesh(mesh)); }
                }
            }
        }
        for peer in self.peers.values() {
            if let Some(position) = peer.position {
                let x = position.x as f32 / self.world.tile_width as f32;
                let y = position.y as f32 / self.world.tile_height as f32;
                if x < 0.0 || y < 0.0 || x >= self.world.width as f32 || y >= self.world.height as f32 { continue; }
                let point = origin + Vec2::new(x * tile, y * tile);
                painter.circle_filled(point, (tile * 0.28).max(2.0), Color32::from_rgb(241, 174, 85));
                if tile >= 12.0 { painter.text(point + Vec2::new(0.0, -tile * 0.45), egui::Align2::CENTER_BOTTOM,
                    &peer.name, egui::FontId::proportional(11.0), Color32::WHITE); }
            }
        }
        if !self.remote || self.joined {
            let p = origin + Vec2::new((self.player.0 as f32 + 0.5) * tile, (self.player.1 as f32 + 0.5) * tile);
            let radius = tile * 0.30;
            painter.circle_filled(p, radius, Color32::from_rgb(93, 220, 184));
            painter.circle_stroke(p, radius, Stroke::new(1.5, Color32::WHITE));
        }
    }
}

impl eframe::App for NativeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        self.poll_live();
        self.move_player(ctx);
        let scenario = if self.pending.is_some() { "loading" } else if self.joined { "native-room-no-media" }
            else if self.remote { "map-preview" } else { "local-demo" };
        if self.meter.running() && !self.meter.same_scenario(scenario) {
            self.meter.stop();
        }
        self.meter.tick();
        if self.meter.running() { ctx.request_repaint_after(Duration::from_secs(1)); }

        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.heading("WA Native");
                ui.separator();
                ui.label("Prototype 0.3 · rendu natif et benchmark");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new("SANS WEBVIEW").color(Color32::from_rgb(93, 220, 184)));
                });
            });
            ui.add_space(8.0);
        });

        egui::SidePanel::left("connection").resizable(true).default_width(260.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(12.0);
            ui.heading("Salle");
            ui.label("URL du salon");
            ui.add(egui::TextEdit::singleline(&mut self.room).hint_text("https://…/@/…").desired_width(f32::INFINITY));
            ui.label("Pusher (optionnel)");
            ui.add(egui::TextEdit::singleline(&mut self.pusher).hint_text("https://…/").desired_width(f32::INFINITY));
            ui.label("Laisse vide : détection automatique.");
            let enabled = self.pending.is_none() && self.session.is_none() && !self.room.trim().is_empty();
            if ui.add_enabled(enabled, egui::Button::new("Charger un aperçu")).clicked() {
                self.loaded = None;
                self.load(ctx);
            }
            if ui.add_enabled(self.pending.is_none(), egui::Button::new("Démonstration locale")).clicked() {
                self.demo();
            }
            if self.pending.is_some() { ui.spinner(); }
            if self.remote && self.loaded.is_some() {
                ui.separator();
                ui.label("Nom public de ton avatar");
                ui.add(egui::TextEdit::singleline(&mut self.player_name).char_limit(24));
                if self.session.is_none() {
                    if ui.add_enabled(!self.player_name.trim().is_empty(), egui::Button::new("Rejoindre en natif (expérimental)")).clicked() { self.join(ctx); }
                } else {
                    if ui.button("Déconnecter").clicked() { self.disconnect(); self.status = "Déconnecté.".into(); }
                    ui.label(format!("{} personnes visibles", self.peers.len()));
                }
            }
            ui.add_space(6.0);
            ui.separator();
            ui.heading("Session");
            ui.label(&self.status);
            ui.label(format!("{} × {} tuiles", self.world.width, self.world.height));
            ui.add_space(8.0);
            ui.separator();
            ui.heading("Mémoire");
            if let Some(bytes) = self.meter.current { ui.label(format!("{:.1} Mio (RSS)", benchmark::mib(bytes))); }
            else { ui.label("Mesure indisponible sur ce système."); }
            if ui.button("Actualiser").clicked() { self.meter.refresh(); }
            if self.meter.running() {
                ui.add(egui::ProgressBar::new(self.meter.seconds() as f32 / 60.0).show_percentage());
                if ui.button("Annuler").clicked() { self.meter.stop(); }
            } else if ui.add_enabled(scenario != "loading", egui::Button::new("Mesurer pendant 60 s")).clicked() {
                self.meter.start(scenario.to_owned());
            }
            if let Some((median, peak)) = self.meter.summary() {
                ui.label(format!("Médiane : {:.1} Mio", benchmark::mib(median)));
                ui.label(format!("Pic : {:.1} Mio · {} mesures", benchmark::mib(peak), self.meter.count()));
            }
            if self.meter.finished() && ui.button("Copier CSV").clicked() {
                ctx.copy_text(self.meter.csv());
            }
            ui.label("RSS du seul processus natif, pas la VRAM. Aucun envoi de données.");
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(&self.title);
            if self.remote {
                ui.horizontal(|ui| {
                    ui.label(format!("{} atlas chargés · {} manquants", self.atlases.len(), self.missing_atlases));
                    ui.add(egui::Slider::new(&mut self.zoom, 1.0..=4.0).text("Zoom"));
                });
                if self.wam_base_only { ui.label("WAM : carte de base uniquement (entités et zones non intégrées)."); }
                if self.missing_atlases > 0 { ui.label("Atlas non pris en charge : couleurs de remplacement."); }
                ui.label("Présence expérimentale · collisions simples · pas d’audio/vidéo.");
            } else {
                ui.label("Déplace le point vert avec les flèches du clavier.");
            }
            ui.add_space(6.0);
            self.render_world(ui);
        });
    }
}

fn tile_color(gid: u32, remote: bool) -> Color32 {
    if !remote {
        return match gid {
            1 => Color32::from_rgb(48, 69, 76),
            2 => Color32::from_rgb(20, 35, 44),
            3 => Color32::from_rgb(150, 100, 57),
            4 => Color32::from_rgb(56, 90, 92),
            _ => Color32::from_rgb(30, 40, 50),
        };
    }
    if gid == 0 { return Color32::from_rgb(24, 31, 39); }
    let hash = gid.wrapping_mul(0x9e37_79b9);
    Color32::from_rgb(48 + ((hash >> 16) & 127) as u8, 48 + ((hash >> 8) & 127) as u8, 48 + (hash & 127) as u8)
}

