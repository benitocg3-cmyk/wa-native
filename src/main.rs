#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod network;
mod world;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use world::World;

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
    memory: String,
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
            memory: memory_usage(),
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
        self.world = World::demo();
        self.remote = false;
        self.player = (2, 2);
        self.title = "Atelier de démonstration".into();
        self.status = "Hors ligne · aucun serveur contacté".into();
    }

    fn poll(&mut self) {
        let result = self.pending.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(Ok(preview))) => {
                self.title = preview.name;
                self.world = preview.world;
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

    fn move_player(&mut self, ctx: &egui::Context) {
        if self.remote || ctx.wants_keyboard_input() {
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
                if self.world.can_walk(candidate.0, candidate.1) { self.player = candidate; }
                self.last_step = Instant::now();
            }
            ctx.request_repaint_after(Duration::from_millis(32));
        }
    }

    fn render_world(&self, ui: &mut egui::Ui) {
        let available = ui.available_size().max(Vec2::splat(1.0));
        let (_, painter) = ui.allocate_painter(available, egui::Sense::hover());
        let rect = painter.clip_rect();
        let tile = ((rect.width() - 24.0) / self.world.width as f32)
            .min((rect.height() - 24.0) / self.world.height as f32).max(0.1);
        let extent = Vec2::new(self.world.width as f32 * tile, self.world.height as f32 * tile);
        let origin = rect.center() - extent / 2.0;
        // For tiny previews, draw a bounded subsampling grid instead of hundreds
        // of thousands of individual shapes every time the window is repainted.
        let pixel_stride = ((1.0 / tile).ceil() as usize).max(1);
        let shape_stride = ((self.world.tiles.len() as f32 / 40_000.0).sqrt().ceil() as usize).max(1);
        let stride = pixel_stride.max(shape_stride);
        for y in (0..self.world.height).step_by(stride) {
            for x in (0..self.world.width).step_by(stride) {
                let gid = self.world.tiles[y * self.world.width + x];
                let pos = origin + Vec2::new(x as f32 * tile, y as f32 * tile);
                let w = (stride.min(self.world.width - x)) as f32 * tile;
                let h = (stride.min(self.world.height - y)) as f32 * tile;
                let gap = if tile >= 10.0 { 0.6 } else { 0.0 };
                let color = tile_color(gid, self.remote);
                painter.rect_filled(Rect::from_min_size(pos, Vec2::new(w - gap, h - gap)), if tile > 10.0 { 2.0 } else { 0.0 }, color);
            }
        }
        if !self.remote {
            let p = origin + Vec2::new((self.player.0 as f32 + 0.5) * tile, (self.player.1 as f32 + 0.5) * tile);
            let radius = tile * 0.30;
            painter.circle_filled(p, radius, Color32::from_rgb(93, 220, 184));
            painter.circle_stroke(p, radius, Stroke::new(1.5, Color32::WHITE));
        }
    }
}

impl eframe::App for NativeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.move_player(ctx);

        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.heading("WA Native");
                ui.separator();
                ui.label("Prototype 0.1 · moteur de rendu Rust");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new("SANS WEBVIEW").color(Color32::from_rgb(93, 220, 184)));
                });
            });
            ui.add_space(8.0);
        });

        egui::SidePanel::left("connection").resizable(true).default_width(260.0).show(ctx, |ui| {
            ui.add_space(12.0);
            ui.heading("Salle");
            ui.label("URL du salon");
            ui.add(egui::TextEdit::singleline(&mut self.room).hint_text("https://…/@/…").desired_width(f32::INFINITY));
            ui.label("URL du pusher");
            ui.add(egui::TextEdit::singleline(&mut self.pusher).hint_text("https://…/").desired_width(f32::INFINITY));
            ui.label("Adresse de base du service HTTP de ton instance.");
            let enabled = self.pending.is_none() && !self.room.trim().is_empty() && !self.pusher.trim().is_empty();
            if ui.add_enabled(enabled, egui::Button::new("Charger un aperçu")).clicked() {
                self.load(ctx);
            }
            if ui.add_enabled(self.pending.is_none(), egui::Button::new("Démonstration locale")).clicked() {
                self.demo();
            }
            if self.pending.is_some() { ui.spinner(); }
            ui.add_space(6.0);
            ui.separator();
            ui.heading("Session");
            ui.label(&self.status);
            ui.label(format!("{} × {} tuiles", self.world.width, self.world.height));
            ui.add_space(8.0);
            ui.separator();
            ui.heading("Mémoire");
            ui.label(&self.memory);
            if ui.button("Actualiser la mesure").clicked() { self.memory = memory_usage(); }
            ui.label("Objectif à vérifier : moins de 400 Mo à scénario identique.");
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(&self.title);
            if self.remote {
                ui.label("Aperçu des identifiants de tuiles. Textures et collisions distantes non intégrées.");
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

fn memory_usage() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            if let Some(kib) = status.lines().find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse::<f64>().ok()) {
                return format!("RSS du processus : {:.1} Mio", kib / 1024.0);
            }
        }
    }
    "Mesurer la mémoire du processus avec les outils du système.".into()
}
