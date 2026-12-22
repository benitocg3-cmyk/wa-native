#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod network;
mod protocol;
mod live;
mod world;
mod assets;
mod benchmark;
mod wam;
mod sprites;
mod auth;
mod vault;
mod space;
mod social;
mod matrix;
mod matrix_media;
mod matrix_relations;
mod matrix_verify;
mod media;
mod p2p;
mod capture;
mod zones;
mod mapedit;
mod script;
mod map_audio;
mod presence;
mod objects;
mod files;
mod dialog;
mod property_edit;
mod zone_features;
mod desktop;
mod notifications;
mod avatar_ui;
mod companion;
mod invitations;
mod moderation;
mod icons;
mod meeting;
mod activities;
mod annotation;
mod broadcast;
mod recordings;
mod preferences;
mod personal;
mod directory;

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use world::World;
use std::collections::BTreeMap;
use protocol::{Position, View};

fn main() -> eframe::Result<()> {
    let _=rustls::crypto::ring::default_provider().install_default();
    let automated=std::env::args().skip(1).any(|s|s=="--benchmark-local");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 660.0])
            .with_min_inner_size([620.0, 460.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("WA Native", options, Box::new(move |cc| {
        desktop::theme(&cc.egui_ctx);
        let mut app=NativeApp::new(cc.egui_ctx.clone());
        app.automated_benchmark=automated;
        Ok(Box::new(app))
    }))
}

struct Walk{request:Option<u64>,following:bool,cells:std::collections::VecDeque<(i32,i32)>,deadline:Instant,end:(f32,f32),speed:f32}
struct NativeApp {
    shell:desktop::Shell,
    avatar_picker:avatar_ui::Picker,
    companion_picker:companion::Picker,
    followers:companion::Followers,
    companion_id:Option<String>,
    companion_texture:Option<protocol::CharacterTexture>,
    companion_dirty:bool,
    meetings:meeting::Meetings,
    invitations:invitations::Invitations,
    moderation:moderation::Moderation,
    recordings:recordings::Library,
    preferences:preferences::Preferences,
    settings_dirty:Option<Instant>,
    features:desktop::Features,
    world: World,
    script:script::Host,
    map_audio:map_audio::AudioUi,
    map_url:String,
    raw_map:Option<std::sync::Arc<str>>,
    account_connected:bool,
    account_uuid:Option<String>,
    account_avatar:Option<Vec<String>>,
    use_account_avatar:bool,
    account_name:Option<String>,
    profile_caps:network::ProfileCapabilities,
    save_profile_on_join:bool,
    profile_notice:String,
    desks:personal::Desks,
    directory:directory::Directory,
    walk_path:Option<Walk>,
    presence:presence::Presence,
    selected_object:Option<String>,
    files:files::Files,
    last_view:Option<View>,
    last_follow_plan:Option<Instant>,
    outline:Option<u32>,
    player: (i32, i32),
    player_px:(f32,f32),
    motion_clock:Instant,
    remote: bool,
    room: String,
    pusher: String,
    title: String,
    status: String,
    pending: Option<Receiver<Result<network::Preview, String>>>,
    auth_pending: Option<Receiver<Result<(auth::SignIn, network::Preview, Option<Result<vault::SessionHint,String>>), String>>>,
    vault_pending:Option<Receiver<Result<(),String>>>,
    auth_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    identity: Option<auth::Identity>,
    catalogue_pending: Option<Receiver<Result<live::Catalogue,String>>>,
    catalogue: Option<live::Catalogue>,
    selection: BTreeMap<String,String>,
    custom_avatar: bool,
    last_step: Instant,
    meter: benchmark::Meter,
    automated_benchmark:bool,
    benchmark_reported:bool,
    atlases: Vec<assets::Atlas>,
    missing_atlases: usize,
    scene: wam::Scene,
    cache: sprites::Cache,
    textures: Vec<protocol::CharacterTexture>,
    direction: i32,
    moving: bool,
    animation_start: Instant,
    zoom: f32,
    loaded: Option<(String, String)>,
    session: Option<live::Session>,
    joined: bool,
    reconnect_at:Option<Instant>,
    reconnect_attempt:u8,
    joined_at:Option<Instant>,
    player_name: String,
    peers: BTreeMap<i32, protocol::Peer>,
    social: social::Social,
    matrix: matrix::MatrixUi,
    media: media::MediaUi,
    matrix_announced:Option<String>,
    teleport: Option<String>,
    zones:zones::Zones,
    zone_controls:zone_features::Controls,
    editor:mapedit::Editor,
    travel_area:Option<String>,
    join_after_load:bool,
    travel_selection:Option<BTreeMap<String,String>>,
}

impl NativeApp {
    fn new(ctx: egui::Context) -> Self {
        let preferences=preferences::Preferences::load();
        let initial_room=preferences.rooms.first().map(|r|r.url.clone()).or_else(||preferences.session.as_ref().map(|s|s.room.clone())).unwrap_or_default();
        let initial_settings=preferences.settings.clone();
        let mut shell=desktop::Shell::new();shell.attention=initial_settings.attention;shell.invite_sound=initial_settings.invite_sound;shell.bubble_sound=initial_settings.bubble_sound;shell.notification_volume=initial_settings.notification_volume;shell.duplicate_dont_remind=initial_settings.duplicate_dont_remind;
        let mut media=media::MediaUi::default();media.restore_preferences(&initial_settings);
        let mut map_audio=map_audio::AudioUi::default();map_audio.enabled=initial_settings.map_audio;map_audio.volume=initial_settings.map_volume;
        let initial_name=if preferences.name.is_empty(){"Visiteur".into()}else{preferences.name.clone()};
        Self {
            shell,avatar_picker:avatar_ui::Picker::default(),companion_picker:companion::Picker::default(),followers:companion::Followers::default(),companion_id:None,companion_texture:None,companion_dirty:false,meetings:meeting::Meetings::default(),invitations:invitations::Invitations::default(),moderation:moderation::Moderation::default(),recordings:recordings::Library::default(),preferences,settings_dirty:None,features:desktop::Features::default(),
            world: World::demo(),script:script::Host::default(),map_audio,map_url:String::new(),raw_map:None,account_connected:false,account_uuid:None,account_avatar:None,use_account_avatar:false,account_name:None,profile_caps:network::ProfileCapabilities::default(),save_profile_on_join:false,profile_notice:String::new(),desks:personal::Desks::default(),directory:directory::Directory::default(),walk_path:None,presence:presence::Presence::default(),selected_object:None,files:files::Files::default(),last_view:None,last_follow_plan:None,outline:None, player: (2, 2),player_px:(80.,80.),motion_clock:Instant::now(), remote: false,
            room: initial_room, pusher: String::new(),
            title: "Atelier de démonstration".into(),
            status: "Hors ligne · aucun serveur contacté".into(),
            pending: None, auth_pending: None, vault_pending:None, auth_cancel: None, identity: None, catalogue_pending: None, catalogue: None, selection: BTreeMap::new(), custom_avatar: false,
            last_step: Instant::now(),
            meter: benchmark::Meter::new(),automated_benchmark:false,benchmark_reported:false, atlases: vec![], missing_atlases: 0, scene: wam::Scene::default(), cache: sprites::Cache::new(ctx), textures: vec![], direction: 2, moving: false, animation_start: Instant::now(), zoom: initial_settings.zoom,
            loaded: None, session: None, joined: false,reconnect_at:None,reconnect_attempt:0,joined_at:None, player_name: initial_name, peers: BTreeMap::new(), social: social::Social::default(), matrix:matrix::MatrixUi::default(),media,matrix_announced:None,teleport: None,zones:zones::Zones::default(),zone_controls:zone_features::Controls::default(),editor:mapedit::Editor::default(),travel_area:None,join_after_load:false,travel_selection:None,
        }
    }

    fn current_settings(&self)->preferences::Settings{
        let mut settings=self.preferences.settings.clone();self.media.preferences(&mut settings);
        settings.map_audio=self.map_audio.enabled;settings.map_volume=self.map_audio.volume;settings.zoom=self.zoom;
        settings.attention=self.shell.attention;settings.invite_sound=self.shell.invite_sound;settings.bubble_sound=self.shell.bubble_sound;settings.notification_volume=self.shell.notification_volume;settings.duplicate_dont_remind=self.shell.duplicate_dont_remind;settings
    }
    fn autosave_settings(&mut self,ctx:&egui::Context){
        if self.automated_benchmark{return;}
        let current=self.current_settings();
        if self.preferences.settings==current{self.settings_dirty=None;return;}
        let since=*self.settings_dirty.get_or_insert_with(Instant::now);
        if since.elapsed()<Duration::from_millis(650){ctx.request_repaint_after(Duration::from_millis(650)-since.elapsed().min(Duration::from_millis(650)));return;}
        let old=std::mem::replace(&mut self.preferences.settings,current);
        if let Err(e)=self.preferences.save(){self.preferences.settings=old;self.shell.preferences_notice=e;}
        self.settings_dirty=None;
    }
    fn clear_catalogue(&mut self) {
        self.catalogue_pending=None;
        self.avatar_picker.reset();self.companion_picker.reset();
        self.catalogue=None;
        self.selection.clear();
    }
    fn load_catalogue(&mut self,ctx:&egui::Context) {
        self.clear_catalogue();
        let Some((room,pusher))=self.loaded.clone() else { return };
        let token=self.identity.as_ref().filter(|id|id.room==room && id.pusher==pusher).map(|id|id.token.clone());
        let (tx,rx)=mpsc::channel();
        self.catalogue_pending=Some(rx);
        let ctx=ctx.clone();
        std::thread::spawn(move || {
            let _=tx.send(live::catalogue(&room,&pusher,token));
            ctx.request_repaint();
        });
    }
    fn poll_catalogue(&mut self) {
        match self.catalogue_pending.as_ref().map(Receiver::try_recv) {
            Some(Ok(Ok(catalogue))) => {
                self.selection=catalogue.default_selection();
                if let Some(previous)=self.travel_selection.take(){
                    let ids:Vec<_>=previous.values().cloned().collect();
                    if let Some(exact)=catalogue.selection_from_ids(&ids){self.selection=exact;}
                }else if let Some(saved)=self.account_avatar.as_ref().and_then(|ids|catalogue.selection_from_ids(ids)){
                    self.selection=saved;
                }
                self.custom_avatar=!self.selection.contains_key("woka");
                self.identity=Some(catalogue.identity.clone());
                self.catalogue=Some(catalogue);
                self.catalogue_pending=None;
            }
            Some(Ok(Err(e)))=>{self.status=e;self.catalogue_pending=None;}
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.catalogue_pending=None;}
            _=>{}
        }
    }
    fn sign_in(&mut self,ctx:&egui::Context){self.start_auth(ctx,None);}
    fn resume_session(&mut self,ctx:&egui::Context){
        let Some(hint)=self.preferences.session.clone().filter(|h|h.valid())else{return;};
        self.room=hint.room.clone();self.pusher=hint.pusher.clone();
        self.start_auth(ctx,Some(hint));
    }
    fn start_auth(&mut self, ctx: &egui::Context, resume:Option<vault::SessionHint>) {
        self.reconnect_at=None;self.reconnect_attempt=0;
        self.clear_catalogue();
        self.join_after_load=false;self.travel_selection=None;
        self.matrix.clear();
        self.matrix_announced=None;
        let room = self.room.clone();
        let pusher = self.pusher.clone();
        let (tx,rx)=mpsc::channel();
        let cancel=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.auth_cancel=Some(cancel.clone());
        self.auth_pending=Some(rx);
        self.identity=None;self.account_connected=false;self.account_uuid=None;self.account_avatar=None;self.use_account_avatar=false;self.companion_id=None;self.companion_dirty=false;self.account_name=None;self.profile_caps=network::ProfileCapabilities::default();self.profile_notice.clear();self.save_profile_on_join=false;
        self.loaded=None;
        self.status=if resume.is_some(){"Reconnexion au compte mémorisé…".into()}else{"Connexion dans le navigateur système…".into()};
        let ctx=ctx.clone();
        let profiles=if self.preferences.remember{self.preferences.avatars.clone()}else{Vec::new()};
        let remember=self.preferences.remember_session&&!self.automated_benchmark;
        std::thread::spawn(move || {
            let auth=if let Some(hint)=resume{auth::resume(&hint,profiles)}else{auth::sign_in(&room,&pusher,cancel.clone(),profiles)};
            let result=auth.and_then(|sign_in| {
                let preview=network::discover_authenticated(&sign_in.identity)?;
                if cancel.load(std::sync::atomic::Ordering::Acquire){return Err("Connexion annulée.".into());}
                let saved=(remember&&sign_in.user_uuid.is_some()).then(||vault::remember(&sign_in.identity,&preview.room_url,&preview.pusher_url));
                if cancel.load(std::sync::atomic::Ordering::Acquire){if let Some(Ok(hint))=saved{let _=hint.delete();}return Err("Connexion annulée.".into());}
                Ok((sign_in,preview,saved))
            });
            if let Err(mpsc::SendError(Ok((_,_,Some(Ok(hint))))))=tx.send(result){let _=hint.delete();}
            ctx.request_repaint();
        });
    }

    fn forget_session(&mut self,ctx:&egui::Context){
        if self.vault_pending.is_some()||self.auth_pending.is_some(){return;}
        let Some(hint)=self.preferences.session.clone()else{return;};
        let (tx,rx)=mpsc::channel();self.vault_pending=Some(rx);
        let ctx=ctx.clone();std::thread::spawn(move||{let _=tx.send(hint.delete());ctx.request_repaint();});
    }
    fn poll_vault(&mut self){
        match self.vault_pending.as_ref().map(Receiver::try_recv){
            Some(Ok(Ok(())))=>{self.preferences.session=None;self.vault_pending=None;self.shell.preferences_notice=match self.preferences.save(){Ok(())=>"Connexion mémorisée effacée.".into(),Err(e)=>e};}
            Some(Ok(Err(e)))=>{self.vault_pending=None;self.shell.preferences_notice=e;}
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.vault_pending=None;self.shell.preferences_notice="Effacement de la connexion interrompu.".into();}
            _=>{}
        }
    }
    fn session_settings(&mut self,ui:&mut egui::Ui,enabled:bool){
        let enabled=enabled&&self.vault_pending.is_none()&&self.auth_pending.is_none();
        let mut remember=self.preferences.remember_session;
        if ui.add_enabled(enabled,egui::Checkbox::new(&mut remember,"Mémoriser la connexion sur cet appareil")).changed(){
            self.preferences.remember_session=remember;
            if let Err(e)=self.preferences.save(){self.shell.preferences_notice=e;}
            if !remember{self.forget_session(ui.ctx());}
        }
        if self.preferences.session.is_some()&&ui.add_enabled(enabled,egui::Button::new("Oublier la connexion mémorisée")).clicked(){self.forget_session(ui.ctx());}
        if self.vault_pending.is_some(){ui.spinner();}
    }
    fn poll_auth(&mut self, ctx: &egui::Context) {
        let result=self.auth_pending.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(Ok((mut sign_in,preview,saved)))) => {
                match saved{
                    Some(Ok(hint))=>{
                        let previous=self.preferences.session.replace(hint.clone());
                        match self.preferences.save(){
                            Ok(())=>{self.shell.preferences_notice="Connexion mémorisée dans le coffre système.".into();if let Some(old)=previous{std::thread::spawn(move||{let _=old.delete();});}},
                            Err(e)=>{self.preferences.session=previous;self.shell.preferences_notice=e;std::thread::spawn(move||{let _=hint.delete();});}
                        }
                    }
                    Some(Err(e))=>self.shell.preferences_notice=e,
                    None=>{}
                }
                sign_in.identity.room=preview.room_url.clone();
                self.identity=Some(sign_in.identity);self.account_connected=true;self.account_uuid=sign_in.user_uuid;
                self.account_avatar=sign_in.avatar;self.use_account_avatar=self.account_avatar.is_some();
                self.companion_id=sign_in.companion;self.companion_dirty=false;
                self.account_name=sign_in.username;self.profile_caps=sign_in.profile_caps;
                if let Some(name)=&self.account_name{self.player_name=name.clone();}
                self.join_after_load=self.use_account_avatar&&!self.player_name.trim().is_empty();
                if preview.features.chat&&preview.features.matrix{if let Some(login)=sign_in.matrix{self.matrix.start(login,ctx.clone());}}
                if let Some(notice)=sign_in.matrix_notice{self.matrix.note(notice);}
                self.room=preview.room_url.clone();
                self.accept_preview(ctx,preview);
                self.status=if self.use_account_avatar{"Compte connecté · avatar enregistré retrouvé.".into()}else{"Compte connecté · sélection d’avatar nécessaire.".into()};
                self.auth_pending=None;
                self.auth_cancel=None;
            }
            Some(Ok(Err(e))) => {
                self.status=e;
                self.auth_pending=None;
                self.auth_cancel=None;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.status="Connexion interrompue.".into();
                self.auth_pending=None;
                self.auth_cancel=None;
            }
            _=>{}
        }
    }
    fn load(&mut self, ctx: &egui::Context) {
        self.reconnect_at=None;self.reconnect_attempt=0;
        self.join_after_load=false;self.travel_area=None;self.travel_selection=None;
        self.clear_catalogue();
        self.identity=None;self.account_connected=false;self.account_uuid=None;self.account_avatar=None;self.use_account_avatar=false;self.companion_id=None;self.companion_dirty=false;self.account_name=None;self.profile_caps=network::ProfileCapabilities::default();self.profile_notice.clear();self.save_profile_on_join=false;
        self.matrix.clear();
        self.matrix_announced=None;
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

    fn demo(&mut self,ctx:&egui::Context) {
        self.disconnect();
        self.join_after_load=false;self.travel_selection=None;
        self.loaded = None;
        self.clear_catalogue();
        self.matrix.clear();
        self.matrix_announced=None;
        self.identity = None;self.account_connected=false;self.account_uuid=None;self.account_avatar=None;self.use_account_avatar=false;self.companion_id=None;self.companion_dirty=false;self.account_name=None;self.profile_caps=network::ProfileCapabilities::default();self.profile_notice.clear();self.save_profile_on_join=false;self.features=desktop::Features::default();self.map_url.clear();self.raw_map=None;
        self.atlases.clear();
        self.cache=sprites::Cache::new(ctx.clone());
        self.missing_atlases = 0;
        self.scene = wam::Scene::default();
        self.world = World::demo();
        self.remote = false;
        self.player = (2, 2);self.player_px=tile_center(&self.world,self.player);
        self.title = "Atelier de démonstration".into();
        self.status = "Hors ligne · aucun serveur contacté".into();
    }

    fn accept_preview(&mut self,ctx: &egui::Context,preview: network::Preview) {
                self.features=preview.features;
                if self.features.force_name{if let Some(name)=&self.account_name{self.player_name=name.clone();}}
                self.room=preview.room_url.clone();
                self.map_url=preview.map_url;self.raw_map=preview.raw_map;
                self.title = preview.name;
                self.world = preview.world;
                self.atlases.clear();
                self.atlases = preview.atlases.into_iter().map(|a| a.upload(ctx)).collect();
                self.missing_atlases = preview.missing_atlases;
                self.scene = preview.scene;
                if let Some(area)=self.travel_area.take(){if let Some(spawn)=zones::spawn_at(&self.scene,&self.world,&area){self.world.spawn=spawn;}}
                if let Some(identity)=&mut self.identity{if identity.pusher==preview.pusher_url{identity.room=preview.room_url.clone();}}
                self.cache = sprites::Cache::new(ctx.clone());
                self.last_view=None;
                self.player = self.world.spawn;self.player_px=tile_center(&self.world,self.player);
                self.loaded = Some((preview.room_url, preview.pusher_url));
                self.remote = true;
                self.status = "Carte chargée · aperçu statique, sans connexion multijoueur".into();
                // A server-confirmed avatar does not need a catalogue request.
                // Its IDs remain authoritative, even for private account skins.
                if !self.account_avatar_ready(){self.load_catalogue(ctx);}
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let result = self.pending.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(Ok(preview))) => {
                self.accept_preview(ctx,preview);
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

    fn travel(&mut self,ctx:&egui::Context,target:&str){
        let Some((current,pusher))=self.loaded.clone() else{return};
        let Ok(base)=url::Url::parse(&current) else{return};
        let Ok(mut destination)=base.join(target) else{self.status="Destination invalide.".into();return};
        if destination.query().is_some()||network::validated_url(destination.as_str()).is_err(){self.status="Destination refusée.".into();return;}
        let area=destination.fragment().map(|f|{
            if f.starts_with("moveTo="){url::form_urlencoded::parse(f.as_bytes()).find(|(k,_)|k=="moveTo").map(|(_,v)|v.into_owned()).unwrap_or_default()}
            else{f.to_owned()}
        });destination.set_fragment(None);
        if destination.as_str()==base.as_str(){
            if let Some(spawn)=area.as_deref().and_then(|a|zones::spawn_at(&self.scene,&self.world,a)){
                self.player=spawn;self.player_px=tile_center(&self.world,self.player);let pos=self.location(self.direction);
                self.zones.prime(&self.scene,&self.world,&current,&self.map_url,pos.x as f32,pos.y as f32);
                if let Some(session)=&self.session{session.move_to(pos);}
            }
            self.teleport=None;return;
        }
        let same_origin=destination.origin()==base.origin();
        let selection=self.selection.clone();
        let identity=if same_origin{
            self.identity.as_ref().filter(|id|id.room==current&&id.pusher==pusher).map(|id|auth::Identity{room:destination.to_string(),pusher:pusher.clone(),token:id.token.clone()})
        }else{None};
        self.disconnect();self.clear_catalogue();
        if !same_origin{self.matrix.clear();self.account_connected=false;self.account_uuid=None;self.account_avatar=None;self.use_account_avatar=false;self.companion_id=None;self.companion_dirty=false;self.account_name=None;self.profile_caps=network::ProfileCapabilities::default();self.profile_notice.clear();self.save_profile_on_join=false;}
        self.identity=identity.clone();
        self.room=destination.to_string();
        self.pusher=if same_origin{pusher}else{String::new()};
        self.loaded=None;self.travel_area=area;self.travel_selection=Some(selection);self.join_after_load=true;
        let (tx,rx)=mpsc::channel();self.pending=Some(rx);
        let room=self.room.clone();let pusher=self.pusher.clone();let ui=ctx.clone();
        self.status="Déplacement vers un autre salon…".into();
        std::thread::spawn(move||{
            let result=if let Some(id)=identity{network::discover_authenticated(&id)}else{network::discover(&room,&pusher)};
            let _=tx.send(result);ui.request_repaint();
        });
    }
    fn disconnect(&mut self) {
        self.save_profile_on_join=false;
        self.session = None;
        self.shell.leave();self.invitations.clear();self.moderation.clear();self.matrix.visible=false;self.meetings=meeting::Meetings::default();self.recordings.clear();
        self.reconnect_at=None;self.reconnect_attempt=0;self.joined_at=None;
        self.script.clear();self.walk_path=None;self.outline=None;self.map_audio.clear();self.files.clear();
        self.joined = false;
        self.peers.clear();
        self.presence=presence::Presence::default();self.last_follow_plan=None;self.selected_object=None;
        self.social.reset();
        self.media.clear();
        self.matrix_announced=None;
        self.teleport=None;
        self.desks=personal::Desks::default();self.directory=directory::Directory::default();self.zones=zones::Zones::default();self.zone_controls=zone_features::Controls::default();self.editor=mapedit::Editor::default();
        self.scene.clear_access(&mut self.world);
        self.textures.clear();self.companion_texture=None;self.followers.clear();
        self.moving = false;
    }

    fn location(&self, direction: i32) -> Position {
        Position { x: self.player_px.0.floor() as i32,y:self.player_px.1.floor() as i32,direction,moving:self.moving }
    }

    fn account_avatar_ready(&self)->bool{
        self.account_connected&&self.use_account_avatar&&self.account_avatar.is_some()&&
            self.loaded.as_ref().zip(self.identity.as_ref()).is_some_and(|((room,pusher),id)|id.room==*room&&id.pusher==*pusher)
    }
    fn choose_avatar(&mut self,ctx:&egui::Context){
        let was_saved=self.use_account_avatar;
        self.join_after_load=false;self.use_account_avatar=false;
        if self.catalogue.is_none()&&self.catalogue_pending.is_none(){self.load_catalogue(ctx);}
        else if was_saved{
            if let Some(selection)=self.catalogue.as_ref().zip(self.account_avatar.as_ref()).and_then(|(c,ids)|c.selection_from_ids(ids)){
                self.selection=selection;self.custom_avatar=!self.selection.contains_key("woka");
            }
        }
    }
    fn join(&mut self, ctx: &egui::Context) {
        if let Some((room, pusher)) = self.loaded.clone() {
            let (identity,textures)=if self.account_avatar_ready(){
                let Some(identity)=self.identity.clone()else{return;};
                let Some(textures)=self.account_avatar.clone()else{return;};
                (identity,textures)
            }else{
                let Some(catalogue)=self.catalogue.as_ref().filter(|c|c.identity.room==room&&c.identity.pusher==pusher) else{self.status="Catalogue du salon indisponible.".into();return;};
                let textures=match catalogue.selected_ids(&self.selection){Ok(ids)=>ids,Err(e)=>{self.status=e;return;}};
                (catalogue.identity.clone(),textures)
            };
            let initial = self.location(2);
            let viewport = self.last_view.unwrap_or(View { left: initial.x.saturating_sub(320), top: initial.y.saturating_sub(240),
                right: initial.x.saturating_add(320), bottom: initial.y.saturating_add(240) }).for_position(initial);
            let name=self.player_name.trim().to_owned();
            if name.is_empty()||name.chars().count()>24||name.chars().any(char::is_control){
                self.save_profile_on_join=false;self.status="Choisis un nom public valide (24 caractères maximum).".into();return;
            }
            let profile_update=if self.save_profile_on_join&&self.account_connected{
                let update=auth::ProfileUpdate{
                    name:(self.profile_caps.name&&!self.features.force_name&&self.account_name.as_ref()!=Some(&name)).then(||name.clone()),
                    ids:(self.profile_caps.textures&&!self.use_account_avatar&&auth::valid_texture_ids(&textures)).then(||textures.clone()),
                    companion:(self.profile_caps.textures&&self.companion_dirty).then(||self.companion_id.clone()),
                };
                if update.is_empty(){None}else{self.profile_notice="Synchronisation du profil avec le serveur…".into();Some(update)}
            }else{None};
            self.session = Some(live::start(identity,textures,self.companion_id.clone(),profile_update,name, initial, viewport, ctx.clone()));
            self.status = "Connexion à la salle…".into();
        }
    }

    fn poll_live(&mut self,ctx:&egui::Context) {
        let mut ended = None;
        if let Some(session) = self.session.as_ref() {
            for _ in 0..256 {
                match session.inbox.try_recv() {
                    Ok(live::Update::Joined(user)) => {
                        self.textures = user.textures;
                        self.companion_texture=user.companion.filter(|t|auth::valid_texture_id(&t.id)&&!t.url.is_empty());
                        self.companion_id=self.companion_texture.as_ref().map(|t|t.id.clone());
                        self.companion_dirty=false;self.companion_picker.visible=false;
                        self.joined = true;self.joined_at=Some(Instant::now());self.reconnect_at=None;
                        self.social.reset();
                        self.social.self_id=user.id;self.editor.allowed=user.can_edit;
                        self.scene.set_editor_access(user.can_edit,&mut self.world);
                        self.scene.apply_area_variables(user.area_variables,&mut self.world,self.player_px);
                        if !self.world.can_walk(self.player.0,self.player.1){self.world.ensure_spawn();self.player=self.world.spawn;self.player_px=tile_center(&self.world,self.player);session.move_to(self.location(self.direction));}
                        let pos=self.location(self.direction);
                        if let Some((room,_))=&self.loaded{self.zones.prime(&self.scene,&self.world,room,&self.map_url,pos.x as f32,pos.y as f32);}
                        let room=self.loaded.as_ref().map(|(r,_)|script::public_url(r)).unwrap_or_default();
                        let snapshot=serde_json::json!({"name":self.player_name,"room":room,"mapUrl":script::public_url(&self.map_url),
                            "tags":self.script.tags,"userId":user.id,"logged":self.account_connected,
                            "position":{"x":pos.x,"y":pos.y,"direction":pos.direction,"moving":pos.moving},
                            "variables":script::values(user.variables),"playerVariables":script::values(user.player_variables)});
                        self.script.start(&self.world.script_refs,self.world.scripts_classic,&self.map_url,self.raw_map.clone(),snapshot,ctx);
                        self.status = "Connecté au salon".into();
                        let explicit=std::mem::take(&mut self.save_profile_on_join);
                        if !self.automated_benchmark{if let Some((room,pusher))=&self.loaded{
                            if let Err(e)=self.preferences.joined(room,&self.title,&self.player_name){self.shell.preferences_notice=e;}
                            if self.account_connected{
                                let ids:Vec<_>=self.textures.iter().map(|t|t.id.clone()).collect();
                                let valid=auth::valid_texture_ids(&ids);
                                if valid{
                                    if let Some(uuid)=&self.account_uuid{
                                        if let Err(e)=self.preferences.remember_avatar(pusher,uuid,&ids,self.companion_id.as_deref()){self.shell.preferences_notice=e;}
                                    }
                                    self.account_avatar=Some(ids);self.use_account_avatar=true;
                                }
                                if explicit&&!self.profile_caps.textures&&valid{
                                    self.profile_notice=if self.preferences.remember{"Avatar mémorisé sur cet appareil.".into()}else{"Le serveur ne permet pas de sauvegarder l’avatar. Active la mémorisation locale dans les réglages.".into()};
                                }
                            }
                        }}
                    }
                    Ok(live::Update::Enter(peer)) => {
                        if self.features.say{if let Some(say)=peer.say.clone(){self.social.incoming_say(peer.id,say);}}
                        if self.peers.len()<4096 || self.peers.contains_key(&peer.id){
                            self.presence.enter(peer.id,peer.position,Instant::now());self.peers.insert(peer.id,peer);
                        }
                    }
                    Ok(live::Update::Move(peer)) => {
                        if let Some(old) = self.peers.get_mut(&peer.id) {
                            if let Some(position)=peer.position{self.presence.movement(peer.id,position,Instant::now());}
                            old.position=peer.position;
                        }
                    }
                    Ok(live::Update::Leave(id)) => {
                        self.peers.remove(&id);self.followers.remove(id);self.invitations.peer_left(id);self.social.speech.remove(&id);self.social.emotes.remove(&id);self.presence.leave(id);
                        if self.presence.leader==Some(id){
                            self.presence.stop_follow(session);
                            if self.walk_path.as_ref().is_some_and(|w|w.following){self.walk_path=None;}
                        }
                    }
                    Ok(live::Update::Group(group))=>self.presence.group(group),
                    Ok(live::Update::GroupMembers(group))=>self.presence.members(group),
                    Ok(live::Update::GroupGone(id))=>self.presence.group_gone(id),
                    Ok(live::Update::FollowRequest(request))=>{
                        if self.presence.receive_invite(request,self.social.self_id,Instant::now()){
                            let status=self.social.zone_status.unwrap_or(self.social.status);
                            if status!=9{self.shell.alert(ctx);}
                            if !matches!(status,2|9|10|13){self.shell.ring(self.media.preferred_output());}
                        }
                    },
                    Ok(live::Update::MeetingInvite(request))=>{
                        if self.invitations.receive(request){
                            let status=self.social.zone_status.unwrap_or(self.social.status);
                            if status!=9{self.shell.alert(ctx);}
                            if !matches!(status,2|9|10|13){self.shell.ring(self.media.preferred_output());}
                        }
                    },
                    Ok(live::Update::MeetingInviteResponse(response))=>self.invitations.result(response),
                    Ok(live::Update::MeetingInviteLimit)=>self.invitations.limit(),
                    Ok(live::Update::MeetingInviteClosed)=>self.invitations.close_incoming(),
                    Ok(live::Update::FollowConfirm(link))=>self.presence.confirmed(link,self.social.self_id),
                    Ok(live::Update::FollowAbort(link))=>{
                        self.presence.aborted(link,self.social.self_id);
                        if self.presence.leader.is_none()&&self.walk_path.as_ref().is_some_and(|w|w.following){self.walk_path=None;}
                    }
                    Ok(live::Update::Announcement(message))=>self.presence.announcement(message),
                    Ok(live::Update::FileToken(id,token))=>self.files.token(ctx,id,token),
                    Ok(live::Update::EntitySound(message))=>{
                        if let Some((spec,spatial))=objects::broadcast(&self.scene,&self.map_url,message,self.player_px){
                            self.map_audio.trigger(ctx,spec,spatial);
                        }
                    }
                    Ok(live::Update::AccessTags(tags))=>{self.script.tags=tags.iter().take(512).cloned().collect();self.scene.set_tags(tags,&mut self.world);},
                    Ok(live::Update::JoinReady(can_edit))=>{
                        self.scene.set_editor_access(can_edit,&mut self.world);
                        if !self.world.can_walk(self.player.0,self.player.1){
                            self.world.ensure_spawn();self.player=self.world.spawn;self.player_px=tile_center(&self.world,self.player);
                        }
                        let position=self.world.can_walk(self.player.0,self.player.1).then(||self.location(2));
                        if let Err(e)=session.command(live::Command::ReadyJoin(position)){self.status=e;}
                    }
                    Ok(live::Update::AreaVariable(v))=>{self.zone_controls.acknowledge(&v);self.scene.apply_area_variables(vec![v],&mut self.world,self.player_px);},
                    Ok(live::Update::Variable(v))=>{if let Ok(value)=serde_json::from_str::<serde_json::Value>(&v.value){self.script.dispatch("var",serde_json::json!({"name":v.name,"value":value}));}},
                    Ok(live::Update::ScriptEvent(ev))=>self.script.dispatch(&format!("event:{}",ev.name),serde_json::json!({"name":ev.name,"data":script::from_wire(ev.data),"senderId":ev.sender})),
                    Ok(live::Update::ScriptReply(request,ok))=>self.script.reply(request,ok),
                    Ok(live::Update::MapEdits(edits))=>{for edit in edits{self.desks.observe(&edit);self.editor.incoming(edit,&mut self.scene,&mut self.world);}},
                    Ok(live::Update::MapEdit(edit))=>{self.desks.observe(&edit);self.editor.incoming(edit,&mut self.scene,&mut self.world);},
                    Ok(live::Update::MatrixAreaGranted(id))=>{if self.features.chat&&self.features.matrix{if let Some(open)=self.zones.matrix.get(&id){self.matrix.area(id,*open);if *open{self.matrix.visible=true;self.social.visible=false;self.shell.people=false;}}}},
                    Ok(live::Update::SpaceOpened(name,id,bubble))=>{self.meetings.open(name.clone(),id.clone());self.social.open(name,id,bubble);},
                    Ok(live::Update::SpaceClosed(name))=>{self.meetings.close(&name);self.social.close(&name);self.zones.broadcast.closed(&name);self.media.leave(&name);},
                    Ok(live::Update::Recording(request,result))=>self.recordings.result(ctx,request,result),
                    Ok(live::Update::Directory(request,result))=>self.directory.result(request,result),
                    Ok(live::Update::MeetingPatch(patch))=>self.meetings.patch(patch),
                    Ok(live::Update::MeetingResult(room,request,ok))=>self.meetings.result(&room,request,ok),
                    Ok(live::Update::SpaceUsers(users))=>self.social.users(users),
                    Ok(live::Update::SpaceUser(user))=>self.social.user(user),
                    Ok(live::Update::SpaceUserLeft(user))=>{self.meetings.user_left(&user.name,&user.id);self.social.removed(user);},
                    Ok(live::Update::SpaceEvent(event))=>{self.media.public(&event);self.meetings.public(&event);if self.features.chat{
                        let unread=self.social.unread();self.social.event(event);
                        if self.social.unread()>unread{self.shell.alert(ctx);}
                    }},
                    Ok(live::Update::SpacePrivate(event))=>self.media.private(event,ctx),
                    Ok(live::Update::IceServers(servers))=>self.media.ice(servers),
                    Ok(live::Update::IceFailed)=>self.media.ice_failed(),
                    Ok(live::Update::Details(update))=>{
                        if let Some(details)=update.details{
                            if let Some(peer)=self.peers.get_mut(&update.id){
                                if details.availability!=0{peer.availability=details.availability;}
                                if let Some(color)=&details.outline{peer.outline=color.value;peer.has_outline=true;}
                                if details.remove_outline.as_ref().is_some_and(|v|v.value){peer.has_outline=false;}
                                if let Some(chat)=details.chat_id{peer.chat_id=Some(chat.value);}
                            }
                            if let Some(var)=details.variable{if update.id==self.social.self_id{if let Ok(value)=serde_json::from_str::<serde_json::Value>(&var.value){self.script.dispatch("playerVar",serde_json::json!({"name":var.name,"value":value}));}}}
                            if self.features.say{if let Some(say)=details.say{self.social.incoming_say(update.id,say);}}
                        }
                    }
                    Ok(live::Update::Emote(emote))=>self.social.incoming_emote(emote),
                    Ok(live::Update::MoveTo(position))=>{
                        if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.reply(request,false);}
                        let x=position.x.div_euclid(self.world.tile_width);let y=position.y.div_euclid(self.world.tile_height);
                        if self.world.can_walk(x,y){self.player=(x,y);self.player_px=(position.x as f32,position.y as f32);self.direction=position.direction;}
                    }
                    Ok(live::Update::Teleport(target))=>self.teleport=Some(target),
                    Ok(live::Update::DuplicateSession)=>{
                        if !self.shell.duplicate_dont_remind&&!self.shell.duplicate{self.shell.duplicate=true;self.shell.duplicate_checkbox=false;self.shell.alert(ctx);}
                    }
                    Ok(live::Update::Notice(notice))=>self.status=notice,
                    Ok(live::Update::ProfileSaved{result,name})=>{
                        self.profile_notice=match result{
                            Ok(())=>{if let Some(name)=name{self.account_name=Some(name);}"Profil sauvegardé sur le serveur.".into()},
                            Err(e)=>e,
                        };
                    }
                    Ok(live::Update::End(reason)) => { ended = Some(reason); break; }
                    Err(mpsc::TryRecvError::Disconnected) => { ended = Some("Connexion terminée.".into()); break; }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        if let Some(reason) = ended {
            let retry=(self.joined||self.reconnect_attempt>0)&&live::retryable(&reason)&&self.reconnect_attempt<5&&self.loaded.is_some();
            let attempt=self.reconnect_attempt+1;
            self.disconnect();
            if retry{
                // Cached map and avatar remain; the server will send fresh access tags.
                // Microphone, camera and screen are not silently reactivated.
                let delay=Duration::from_secs(2u64.pow(u32::from(attempt-1)));
                self.reconnect_attempt=attempt;self.reconnect_at=Some(Instant::now()+delay);
                self.world.ensure_spawn();if !self.world.can_walk(self.player.0,self.player.1){self.player=self.world.spawn;self.player_px=tile_center(&self.world,self.player);}
                self.status=format!("Connexion perdue · reconnexion {attempt}/5 dans {} s",delay.as_secs());ctx.request_repaint_after(delay);
            }else if reason=="Compagnon refusé."{
                self.companion_id=None;self.companion_dirty=false;self.join_after_load=false;
                if let Some(identity)=&self.identity{self.companion_picker.open(identity,ctx);}
                self.status="Le serveur a refusé le compagnon. Choisis-en un autre ou continue sans compagnon.".into();
            }else if reason=="Avatar refusé."&&self.use_account_avatar{
                self.account_avatar=None;self.choose_avatar(ctx);
                self.status="Le serveur a refusé l’avatar du compte. Choisis un avatar autorisé.".into();
            }else{self.status=reason;}
        }
        if self.joined_at.is_some_and(|at|at.elapsed()>Duration::from_secs(30)){self.reconnect_attempt=0;}

    }

    fn poll_script(&mut self,ctx:&egui::Context){
        use script::Action;
        for action in self.script.poll(){
            match action{
                Action::Variable{request,name,value,player,public,persist,scope,ttl}=>{
                    let value=value.to_string();
                    let ok=!name.is_empty()&&name.len()<=256&&value.len()<=32768&&matches!(scope,0|1)&&(!player||persist||scope==0&&ttl.is_none())&&ttl.is_none_or(|v|v>0)&&self.session.as_ref().is_some_and(|session|{
                        let data=protocol::Variable{name:name.clone(),value:value.clone()};
                        let player=player.then_some(protocol::PlayerVariable{name,value,public,persist,scope,ttl:ttl.map(|value|protocol::Int32Value{value})});
                        session.command(live::Command::ScriptVariable{request,variable:data,player}).is_ok()
                    });
                    if !ok{self.script.reply(request,false);}
                }
                Action::Event{request,name,data,targets}=>{
                    let ok=!name.is_empty()&&name.len()<=256&&targets.len()<=64&&targets.iter().all(|id|*id>0)
                        &&script::to_wire(&data).is_some_and(|data|self.session.as_ref().is_some_and(|s|
                            s.command(live::Command::ScriptEvent{request,event:protocol::SendScriptEvent{name,data:Some(data),targets}}).is_ok()));
                    if !ok{self.script.reply(request,false);}
                }
                Action::Layer{name,visible}=>{if name.len()<=256&&self.world.set_layer_visible(&name,visible){ctx.request_repaint();}},
                Action::Navigate{url,external}=>{
                    if url.len()>2048{continue;}
                    let base=if external{Some(self.map_url.as_str())}else{self.loaded.as_ref().map(|(room,_)|room.as_str())};
                    let target=base.and_then(|b|url::Url::parse(b).ok()).and_then(|b|b.join(&url).ok()).and_then(|u|network::validated_url(u.as_str()).ok());
                    if let Some(target)=target{
                        if external{self.script.link(target);}else if target.query().is_none(){self.teleport=Some(target.to_string());}
                    }
                }
                Action::Move{request,x,y,teleport,speed}=>{
                    if self.presence.leader.is_some(){if let Some(session)=&self.session{self.presence.stop_follow(session);}}
                    if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.reply(request,false);}
                    if !x.is_finite()||!y.is_finite()||x<0.||y<0.||x>i32::MAX as f64||y>i32::MAX as f64{
                        self.script.reply(request,false);continue;
                    }
                    let target=((x as i32).div_euclid(self.world.tile_width),(y as i32).div_euclid(self.world.tile_height));
                    if !self.world.can_walk(target.0,target.1){self.script.reply(request,false);continue;}
                    if teleport{
                        self.player=target;self.player_px=(x as f32,y as f32);self.moving=false;
                        if let Some(s)=&self.session{s.move_to(self.location(self.direction));}
                        self.script.reply(request,true);
                    }else if let Some(mut cells)=self.world.path(self.player,target){
                        let end=(x as f32,y as f32);
                        if cells.is_empty(){cells.push_back(target);}
                        let speed=speed.filter(|v|v.is_finite()&&*v>0.).unwrap_or(180.).clamp(10.,600.) as f32;
                        self.walk_path=Some(Walk{request:Some(request),following:false,cells,deadline:Instant::now()+Duration::from_secs(60),end,speed});
                    }else{self.script.reply(request,false);}
                }
                Action::Outline{r,g,b,remove}=>{
                    if remove{self.outline=None;}else if [r,g,b].iter().all(|v|v.is_finite()&&*v>=0.&&*v<=255.){
                        self.outline=Some(((r as u32)<<16)|((g as u32)<<8)|b as u32);
                    }else{continue;}
                    if let Some(session)=&self.session{let _=session.command(live::Command::Outline(self.outline));}
                    ctx.request_repaint();
                }
                Action::Status{status}=>{
                    if let Some(value)=match status.as_str(){"ONLINE"=>Some(1),"BUSY"=>Some(8),"DO_NOT_DISTURB"=>Some(9),"BACK_IN_A_MOMENT"=>Some(10),_=>None}{self.social.status=value;}
                }
                Action::Message{message,bubble:true,..}=>{if self.features.chat{if let Some(session)=&self.session{self.social.script_chat(session,message);}}},
                action=>self.script.local(action),
            }
        }
    }

    fn click_walk(&mut self,target:(f32,f32),ctx:&egui::Context){
        if self.remote&&!self.joined{return;}
        if !pixel_walk(&self.world,target){return;}
        if self.presence.leader.is_some(){if let Some(session)=&self.session{self.presence.stop_follow(session);}}
        if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.move_result(request,self.location(self.direction),true);}
        if self.start_native_walk(target,false){ctx.request_repaint();}
        else{self.status="Aucun chemin accessible vers ce point.".into();}
    }
    fn start_native_walk(&mut self,target:(f32,f32),following:bool)->bool{
        if !pixel_walk(&self.world,target){return false;}
        let cell=((target.0/self.world.tile_width as f32).floor() as i32,(target.1/self.world.tile_height as f32).floor() as i32);
        let Some(mut cells)=self.world.path(self.player,cell) else{return false;};
        if cells.is_empty(){cells.push_back(cell);}
        let seconds=(cells.len() as f32*self.world.tile_width.max(self.world.tile_height) as f32/180.+10.).clamp(10.,180.);
        self.walk_path=Some(Walk{request:None,following,cells,deadline:Instant::now()+Duration::from_secs_f32(seconds),end:target,speed:180.});
        true
    }
    fn update_follow(&mut self,ctx:&egui::Context,now:Instant){
        let Some(leader)=self.presence.leader else{
            if self.walk_path.as_ref().is_some_and(|w|w.following){self.walk_path=None;}
            self.last_follow_plan=None;return;
        };
        let Some(position)=self.peers.get(&leader).and_then(|p|p.position) else{
            if let Some(session)=&self.session{self.presence.stop_follow(session);}
            if self.walk_path.as_ref().is_some_and(|w|w.following){self.walk_path=None;}
            return;
        };
        // Keep one tile of personal space and replan only at a bounded cadence.
        let min_dist=self.world.tile_width.max(self.world.tile_height) as f32*1.35;
        let dx=position.x as f32-self.player_px.0;let dy=position.y as f32-self.player_px.1;
        if dx*dx+dy*dy<=min_dist*min_dist{
            if self.walk_path.as_ref().is_some_and(|w|w.following){self.walk_path=None;}
        }else if self.last_follow_plan.is_none_or(|t|now.saturating_duration_since(t)>=Duration::from_millis(350)){
            self.last_follow_plan=Some(now);
            let tile=(position.x.div_euclid(self.world.tile_width),position.y.div_euclid(self.world.tile_height));
            let mut candidates=[(tile.0.saturating_sub(1),tile.1),(tile.0.saturating_add(1),tile.1),(tile.0,tile.1.saturating_sub(1)),(tile.0,tile.1.saturating_add(1))];
            candidates.sort_by_key(|p|i64::from(p.0).abs_diff(i64::from(self.player.0))+i64::from(p.1).abs_diff(i64::from(self.player.1)));
            if let Some(cell)=candidates.into_iter().find(|p|self.world.can_walk(p.0,p.1)){
                let end=tile_center(&self.world,cell);
                if !self.walk_path.as_ref().is_some_and(|w|w.following&&w.end==end){
                    if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.move_result(request,self.location(self.direction),true);}
                    self.start_native_walk(end,true);
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn move_player(&mut self, ctx: &egui::Context) {
        let now=Instant::now();
        let dt=now.duration_since(self.motion_clock).as_secs_f32().min(0.05);
        self.motion_clock=now;
        if self.walk_path.as_ref().is_some_and(|walk|now>=walk.deadline){
            if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.reply(request,false);}
        }
        let was_moving=self.moving;
        if (self.remote&&!self.joined)||ctx.wants_keyboard_input(){
            if was_moving{self.moving=false;if let Some(session)=&self.session{session.move_to(self.location(self.direction));}}
            return;
        }
        let (mx,my)=ctx.input(|i|{
            let up=i.key_down(egui::Key::ArrowUp)||i.key_down(egui::Key::W)||i.key_down(egui::Key::Z);
            let down=i.key_down(egui::Key::ArrowDown)||i.key_down(egui::Key::S);
            let left=i.key_down(egui::Key::ArrowLeft)||i.key_down(egui::Key::A)||i.key_down(egui::Key::Q);
            let right=i.key_down(egui::Key::ArrowRight)||i.key_down(egui::Key::D);
            (right as i32-left as i32,down as i32-up as i32)
        });
        let manual=mx!=0||my!=0;
        let cancel=ctx.input(|i|i.key_pressed(egui::Key::Escape));
        if manual||cancel{
            if self.presence.leader.is_some(){if let Some(session)=&self.session{self.presence.stop_follow(session);}}
            if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.move_result(request,self.location(self.direction),true);}
        }else if self.joined{self.update_follow(ctx,now);}
        let mut delta=(mx as f32,my as f32);
        let next=if manual{None}else{self.walk_path.as_ref().and_then(|walk|walk.cells.front().copied())};
        let speed=self.walk_path.as_ref().map(|w|w.speed).unwrap_or(180.)*dt;
        let destination=next.map(|cell|self.walk_path.as_ref().filter(|w|w.cells.len()==1).map(|w|w.end).unwrap_or_else(||tile_center(&self.world,cell)));
        if let Some(next)=next{
            let d=(next.0-self.player.0).abs()+(next.1-self.player.1).abs();
            if !self.world.can_walk(next.0,next.1)||d>1{
                if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.move_result(request,self.location(self.direction),true);}
            }else{
                let target=destination.unwrap_or_else(||tile_center(&self.world,next));
                // Cardinal path segments centre the perpendicular axis before crossing
                // a tile boundary, so no collision is skipped on diagonal corners.
                let dx=target.0-self.player_px.0;let dy=target.1-self.player_px.1;
                let center=tile_center(&self.world,self.player);
                let align_x=center.0-self.player_px.0;let align_y=center.1-self.player_px.1;
                delta=if next.0!=self.player.0&&align_y.abs()>0.05{(0.,align_y.clamp(-speed,speed))}
                    else if next.1!=self.player.1&&align_x.abs()>0.05{(align_x.clamp(-speed,speed),0.)}
                    else if next.0!=self.player.0{(dx.clamp(-speed,speed),0.)}
                    else if next.1!=self.player.1{(0.,dy.clamp(-speed,speed))}
                    else if dx.abs()>0.05{(dx.clamp(-speed,speed),0.)}else{(0.,dy.clamp(-speed,speed))};
            }
        }else if manual{
            let len=(delta.0*delta.0+delta.1*delta.1).sqrt().max(1.);
            delta=(delta.0/len*speed,delta.1/len*speed);
        }
        let old=self.player_px;
        let steps=delta.0.abs().max(delta.1.abs()).ceil().max(1.) as usize;
        let dx=delta.0/steps as f32;let dy=delta.1/steps as f32;
        for _ in 0..steps{
            let candidate=(self.player_px.0+dx,self.player_px.1);
            if pixel_walk(&self.world,candidate){self.player_px=candidate;}
            let candidate=(self.player_px.0,self.player_px.1+dy);
            if pixel_walk(&self.world,candidate){self.player_px=candidate;}
        }
        self.player=((self.player_px.0/self.world.tile_width as f32).floor() as i32,(self.player_px.1/self.world.tile_height as f32).floor() as i32);
        self.moving=(self.player_px.0-old.0).abs()>0.001||(self.player_px.1-old.1).abs()>0.001;
        if self.moving{
            self.direction=if delta.0.abs()>delta.1.abs(){if delta.0>0.{1}else{3}}else if delta.1>0.{2}else{0};
        }
        if let Some(next)=next{
            let target=destination.unwrap_or_else(||tile_center(&self.world,next));
            if (self.player_px.0-target.0).abs()<0.1&&(self.player_px.1-target.1).abs()<0.1{
                self.player_px=target;self.player=next;
                if self.walk_path.as_mut().is_some_and(|w|{w.cells.pop_front();w.cells.is_empty()}){
                    self.moving=false;
                    if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.move_result(request,self.location(self.direction),false);}
                }
            }else if !self.moving&&speed>0.1{
                if let Some(request)=self.walk_path.take().and_then(|w|w.request){self.script.move_result(request,self.location(self.direction),true);}
            }
        }
        // Render at display speed, but limit position packets to ~20 Hz.
        if self.moving!=was_moving||(self.player_px!=old&&(!self.moving||now.duration_since(self.last_step)>=Duration::from_millis(50))){
            if let Some(session)=&self.session{session.move_to(self.location(self.direction));}
            self.last_step=now;
        }
        if manual||self.walk_path.is_some(){ctx.request_repaint_after(Duration::from_millis(16));}
    }

    fn show_chat(&mut self){
        if !self.features.chat{return;}
        if self.social.visible||self.matrix.visible{
            self.social.visible=false;self.matrix.visible=false;
        }else{
            self.shell.people=false;
            if self.social.unread()==0&&self.features.matrix&&self.matrix.connected(){self.matrix.visible=true;self.social.visible=false;}
            else{self.social.visible=true;}
        }
    }
    fn show_people(&mut self){
        if !self.features.people{return;}
        self.shell.people=!self.shell.people;
        if self.shell.people{self.social.visible=false;self.matrix.visible=false;}
    }
    fn desktop_header(&mut self,ctx:&egui::Context){
        if !ctx.wants_keyboard_input(){
            if ctx.input(|i|i.key_pressed(egui::Key::F11)){self.shell.fullscreen=!self.shell.fullscreen;ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.shell.fullscreen));}
            if self.joined{
                if ctx.input(|i|i.key_pressed(egui::Key::F2)){self.show_chat();}
                if ctx.input(|i|i.key_pressed(egui::Key::F3)){self.zone_controls.search_visible=!self.zone_controls.search_visible;}
                if ctx.input(|i|i.key_pressed(egui::Key::F4)){self.show_people();}
            }
        }
        if self.joined{self.desktop_action_bar(ctx);return;}
        egui::TopBottomPanel::top("desktop_header").show(ctx,|ui|{
            ui.horizontal(|ui|{
                ui.strong("WA Native");
                ui.weak(if self.pending.is_some()||self.auth_pending.is_some()||self.session.is_some(){"Connexion…"}else{"Accueil"});
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if icons::button(ui,icons::Icon::Settings,"Réglages",self.shell.settings,true,"Affichage, périphériques et diagnostics"){self.shell.settings=!self.shell.settings;}
                });
            });
        });
    }
    fn action_left(&mut self,ui:&mut egui::Ui){
        if self.features.chat{
            let unread=self.social.unread().saturating_add(if self.features.matrix{self.matrix.unread()}else{0});
            let tip=if unread>0{format!("Conversations (F2) · {unread} non lus")}else{"Conversations (F2)".into()};
            if icons::compact(ui,icons::Icon::Chat,self.social.visible||self.matrix.visible,true,&tip){self.show_chat();}
            if unread>0{ui.colored_label(desktop::ACCENT,unread.to_string());}
            if self.features.matrix&&self.matrix.connected(){
                icons::menu(ui,icons::Icon::More,false,"Choisir la messagerie",|ui|{
                    if ui.button(format!("À proximité · {}",self.social.unread())).clicked(){self.social.visible=true;self.matrix.visible=false;self.shell.people=false;ui.close_menu();}
                    if ui.button(format!("Messagerie Matrix · {}",self.matrix.unread())).clicked(){self.matrix.visible=true;self.social.visible=false;self.shell.people=false;ui.close_menu();}
                });
            }
        }
        if self.features.people&&icons::compact(ui,icons::Icon::People,self.shell.people,true,&format!("Participants (F4) · {}",self.peers.len())){self.show_people();}
    }
    fn action_center(&mut self,ui:&mut egui::Ui){
        if let Some(session)=&self.session{self.media.controls(ui,session);}
        if icons::compact(ui,icons::Icon::Settings,self.shell.settings,true,"Réglages audio, vidéo et affichage"){self.shell.settings=!self.shell.settings;}
        if let Some(session)=&self.session{
            icons::menu(ui,icons::Icon::Smile,false,"Réactions et messages sur la carte",|ui|{self.social.reaction_ui(ui,session,self.features.say);});
        }
        if self.meetings.recording_active(self.media.active_room()){ui.colored_label(Color32::LIGHT_RED,"● REC").on_hover_text("Enregistrement en cours");}
    }
    fn action_right(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        let profile_tip=format!("Mon profil · {}",self.player_name);
        icons::menu(ui,icons::Icon::Profile,false,&profile_tip,|ui|{
                            ui.strong(&self.player_name);
                            if !self.profile_notice.is_empty(){ui.small(&self.profile_notice);}
                            ui.horizontal(|ui|{desktop::dot(ui,desktop::status_color(self.social.zone_status.unwrap_or(self.social.status)));ui.label("Disponibilité");});
                            if let Some(session)=&self.session{self.social.availability_ui(ui,session);}
                            ui.separator();
                            if !self.features.force_name&&ui.button("Modifier le nom").clicked(){
                                self.disconnect();self.join_after_load=false;
                                self.status="Modifie ton nom, sans changer l’avatar.".into();ui.close_menu();
                            }
                            if ui.button("Modifier l’avatar").clicked(){self.disconnect();self.choose_avatar(ctx);self.status="Choisis ton avatar puis rejoins la salle.".into();ui.close_menu();}
                            if ui.button("Modifier le compagnon (reconnexion)").clicked(){
                                self.disconnect();self.join_after_load=false;
                                if let Some(identity)=&self.identity{self.companion_picker.open(identity,ctx);}
                                self.status="Choisis ton compagnon puis rejoins la salle.".into();ui.close_menu();
                            }
                            if ui.button("Quitter la salle et libérer la session").clicked(){self.demo(ctx);self.status="Salle quittée.".into();ui.close_menu();}
        });
        icons::menu(ui,icons::Icon::Map,self.editor.visible||self.zone_controls.search_visible,"Carte et salons",|ui|{
            if ui.button("Salons").clicked(){self.directory.open_rooms();ui.close_menu();}
            if ui.button("Rechercher sur la carte (F3)").clicked(){self.zone_controls.search_visible=!self.zone_controls.search_visible;ui.close_menu();}
            if self.editor.available()&&self.scene.editable&&ui.button(if self.editor.visible{"Fermer l’édition"}else if self.editor.allowed{"Éditer la carte"}else{"Décorer la carte"}).clicked(){
                self.editor.visible=!self.editor.visible;
                if self.editor.visible{self.shell.people=false;self.social.visible=false;self.matrix.visible=false;self.shell.peer=None;}
                ui.close_menu();
            }
            if let Some(invite)=self.loaded.as_ref().and_then(|(room,_)|desktop::invitation(room)){
                let copied=self.shell.share_notice.is_some_and(|t|t.elapsed()<Duration::from_secs(3));
                if ui.button(if copied{"Lien copié"}else{"Copier le lien d’invitation"}).clicked(){ctx.copy_text(invite);self.shell.share_notice=Some(Instant::now());}
            }
        });
        if icons::compact(ui,icons::Icon::More,self.shell.actions,true,"Actions de conversation, de groupe et de la zone"){self.shell.actions=!self.shell.actions;}
    }
    fn desktop_action_bar(&mut self,ctx:&egui::Context){
        self.editor.update_access(&self.scene,self.account_uuid.as_deref());
        egui::TopBottomPanel::top("desktop_action_bar").show(ctx,|ui|{
            if ui.available_width()>=940.{
                ui.columns(3,|columns|{
                    desktop::action_group(&mut columns[0],egui::Layout::left_to_right(egui::Align::Center),|ui|self.action_left(ui));
                    desktop::action_group(&mut columns[1],egui::Layout::left_to_right(egui::Align::Center),|ui|{ui.add_space((ui.available_width()-280.).max(0.)/2.);self.action_center(ui);});
                    desktop::action_group(&mut columns[2],egui::Layout::right_to_left(egui::Align::Center),|ui|self.action_right(ui,ctx));
                });
            }else{
                ui.horizontal_wrapped(|ui|{
                    self.action_left(ui);ui.separator();
                    self.action_center(ui);ui.separator();
                    self.action_right(ui,ctx);
                });
            }
        });
    }
    fn context_actions(&mut self,ctx:&egui::Context){
        if !self.joined{return;}
        let prompt=self.presence.has_invites()||self.teleport.is_some();
        if prompt&&!self.shell.action_prompted{self.shell.actions=true;}
        self.shell.action_prompted=prompt;
        if !self.shell.actions{return;}
        let mut open=true;
        egui::Window::new("Actions").id(egui::Id::new("native-context-actions")).open(&mut open).default_width(345.).collapsible(false).show(ctx,|ui|{
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-110.).max(140.)).show(ui,|ui|{
                if let Some(session)=&self.session{
                    self.media.control_notice(ui);
                self.zones.broadcast.ui(ui);
                if self.account_connected&&ui.button("Enregistrements").clicked(){self.recordings.visible=!self.recordings.visible;}
                ui.horizontal_wrapped(|ui|{
                    let active=self.media.active_room();
                    let allowed=self.loaded.as_ref().zip(active).is_some_and(|((room,_),space)|zones::hand_allowed(&self.scene,room,space,self.player_px))&&self.social.zone_status!=Some(2);
                    let hand=active.is_none_or(|room|self.zones.broadcast.hand_allowed(room));
                    let host=active.is_some_and(|room|self.zones.broadcast.host(room));
                    let admin=self.scene.tags.iter().any(|tag|tag=="admin");
                    let can_record=self.account_connected&&self.features.recording&&active.is_some_and(|room|self.scene.settings.can_record(&self.scene.tags,self.zones.broadcast.is_broadcast(room)));
                    self.meetings.ui(ui,active,allowed&&hand,host,admin,can_record,session);
                    if self.media.sharing_screen(){if let Some(room)=active{self.meetings.screen_controls(ui,room,session);}}
                    if self.features.chat{self.meetings.toggle_activities(ui,&self.social.blocked_chat);}
                });
                }
                    if let Some(session)=&self.session{
                        self.presence.controls(ui,session,&self.peers,self.social.self_id);
                        self.zone_controls.ui(ui,&self.scene,self.player_px,session);
                        if let Some(member)=self.desks.ui(ui,&self.scene,self.player_px,self.account_uuid.as_deref(),&self.player_name,&self.peers,self.features.people&&self.account_connected,session){self.directory.open_member(member);}
                    }
                    let pos = self.location(self.direction);
                    let legacy=self.world.legacy_properties(pos.x as f32,pos.y as f32);
                    for key in ["openWebsite","openTab"]{
                        if let Some(link)=legacy.get(key).and_then(|v|v.as_str()){
                            let target=url::Url::parse(&self.map_url).ok().and_then(|base|base.join(link).ok()).and_then(|url|network::validated_url(url.as_str()).ok());
                            if let Some(target)=target{
                                let label=legacy.get("openWebsiteTriggerMessage").and_then(|v|v.as_str()).unwrap_or("Ouvrir le lien de la carte");
                                if ui.button(label).clicked(){if let Err(e)=auth::launch(&target){self.status=e;}}
                            }
                        }
                    }
                    for area in self.scene.areas.iter().filter(|a| a.contains(pos.x as f32,pos.y as f32)&&self.scene.can_enter(a)).take(128) {
                        if !area.name.is_empty() { ui.label(&area.name); }
                        for prop in &area.properties {
                            if prop.get("type").and_then(|v|v.as_str())==Some("areaDescriptionProperties"){
                                if let Some(desc)=prop.get("description").and_then(|v|v.as_str()).filter(|s|!s.is_empty()){ui.label(desc.chars().take(512).collect::<String>());}
                            }
                            if prop.get("type").and_then(|v| v.as_str())==Some("tooltipPropertyData") {
                                if let Some(content)=prop.get("content").and_then(|v|v.as_str()) { ui.label(content); }
                            }
                            if prop.get("type").and_then(|v|v.as_str())==Some("openWebsite"){
                                if let Some(link)=prop.get("link").and_then(|v|v.as_str()){
                                    if let Some(target)=objects::url(&self.map_url,link){
                                        let label=prop.get("buttonLabel").and_then(|v|v.as_str()).filter(|s|!s.is_empty()).unwrap_or("Ouvrir le site");
                                        if ui.button(label).clicked(){if let Err(e)=auth::launch(&target){self.status=e;}}
                                    }
                                }
                            }else if prop.get("type").and_then(|v|v.as_str())==Some("openFile"){
                                if let Some(link)=prop.get("link").and_then(|v|v.as_str()){
                                    let label=prop.get("buttonLabel").and_then(|v|v.as_str()).filter(|s|!s.is_empty()).unwrap_or("Ouvrir le fichier");
                                    if ui.button(label).clicked(){
                                        let name=prop.get("name").and_then(|v|v.as_str()).unwrap_or("");
                                        if let Some(session)=&self.session{
                                            if let Err(e)=self.files.open(ctx,&self.map_url,self.scene.document_root.as_ref(),link,name,session){self.status=e;}
                                        }
                                    }
                                }
                            }
                        }
                    }
                if let Some(target)=self.teleport.clone(){
                    if ui.button("Rejoindre la destination").clicked(){
                        self.travel(ctx,&target);
                    }
                }
            });
        });
        self.shell.actions=open;
    }
    fn announcement_window(&mut self,ctx:&egui::Context){
        if !self.joined{return;}
                    if let Some(message)=self.presence.announcements.front().cloned(){
                        egui::Window::new("Annonce").id(egui::Id::new("native-announcement")).collapsible(false).default_width(350.).show(ctx,|ui|{
                            ui.strong(if message.sender.is_empty(){"Annonce du salon".to_owned()}else{format!("Annonce · {}",message.sender)});
                            ui.label(&message.text);
                            if !message.join_url.is_empty(){
                                let target=self.loaded.as_ref().and_then(|(room,_)|url::Url::parse(room).ok()).and_then(|base|{
                                    let u=base.join(&message.join_url).ok()?;
                                    (u.origin()==base.origin()&&u.query().is_none()&&network::validated_url(u.as_str()).is_ok()).then_some(u)
                                });
                                if let Some(target)=target{
                                    if ui.button("Rejoindre le lieu annoncé").clicked(){self.teleport=Some(target.to_string());self.presence.announcements.pop_front();}
                                }
                            }
                            if ui.small_button("Fermer").clicked(){self.presence.announcements.pop_front();}
                        });
                    }
    }
    fn people_panel(&mut self,ctx:&egui::Context){
        egui::SidePanel::left("desktop_people").default_width(260.).min_width(220.).resizable(true).show(ctx,|ui|{
            ui.horizontal(|ui|{ui.heading("Participants");if ui.button("Fermer").clicked(){self.shell.people=false;}});
            ui.label(format!("{} personnes visibles",self.peers.len()));
            if self.account_connected&&ui.button("Chercher dans le monde").clicked(){self.directory.open_people();}
            ui.add(egui::TextEdit::singleline(&mut self.shell.people_query).hint_text("Rechercher un nom").char_limit(96).desired_width(f32::INFINITY));
            let query=self.shell.people_query.trim().to_lowercase();
            let mut selected=None;
            egui::ScrollArea::vertical().show(ui,|ui|{
                ui.horizontal(|ui|{desktop::dot(ui,desktop::status_color(self.social.zone_status.unwrap_or(self.social.status)));ui.strong(format!("{} (toi)",self.player_name));});
                ui.separator();
                let mut count=0;
                for peer in self.peers.values().filter(|p|p.name.to_lowercase().contains(&query)).take(256){
                    count+=1;
                    ui.push_id(peer.id,|ui|{ui.horizontal(|ui|{
                        desktop::dot(ui,desktop::status_color(peer.availability));
                        ui.vertical(|ui|{
                            if ui.selectable_label(self.shell.peer==Some(peer.id),peer.name.chars().take(60).collect::<String>()).clicked(){selected=Some(peer.id);}
                            ui.small(social::availability(peer.availability));
                        });
                    });ui.separator();});
                }
                if count==0{ui.weak("Aucun autre participant visible.");}
            });
            if let Some(id)=selected{self.shell.peer=Some(id);}
        });
    }
    fn moderation_permissions(&self)->moderation::Permissions{
        let admin=self.joined&&self.script.tags.iter().any(|tag|tag=="admin");
        moderation::Permissions{report:self.joined&&self.features.report,kick:admin,ban:admin&&self.profile_caps.ban}
    }
    fn peer_window(&mut self,ctx:&egui::Context){
        let Some(id)=self.shell.peer else{return;};
        let Some(peer)=self.peers.get(&id).filter(|_|self.features.people)else{self.shell.peer=None;return;};
        let name=peer.name.chars().take(80).collect::<String>();
        let availability=peer.availability;let position=peer.position;let chat=peer.chat_id.clone();let uuid=peer.user_uuid.clone();let card=peer.visit_card_url.clone();
        let mut open=true;let mut go=false;let mut direct=false;let mut detail=false;let mut visit=false;let mut invite=false;let mut moderate=false;
        let permissions=self.moderation_permissions();let target_name=name.clone();
        egui::Window::new(name).id(egui::Id::new("participant-card")).open(&mut open).collapsible(false).default_width(240.).show(ctx,|ui|{
            ui.horizontal(|ui|{desktop::dot(ui,desktop::status_color(availability));ui.label(social::availability(availability));});
            go=ui.add_enabled(position.is_some(),egui::Button::new("Aller vers cette personne")).clicked();
            if invitations::valid_uuid(&uuid){invite=ui.button("Inviter à me rejoindre").clicked();
                if permissions.any()&&self.account_uuid.as_ref()!=Some(&uuid){moderate=ui.button("Modération…").clicked();}
            }
            if !card.is_empty(){visit=ui.button("Carte de visite").clicked();}
            if self.account_connected&&!uuid.is_empty(){detail=ui.button("Fiche dans l’annuaire").clicked();}
            if self.features.chat&&self.features.matrix&&self.matrix.user.is_some()&&chat.is_some(){
                direct=ui.button("Envoyer un message privé").clicked();
            }
        });
        if invite{if let Some(session)=&self.session{self.invitations.request(uuid.clone(),Some(id),session);}open=false;}
        if moderate{self.moderation.open(uuid.clone(),target_name);open=false;}
        if visit{if let Ok(url)=network::validated_url(&card){if let Err(e)=auth::launch(&url){self.status=e;}}}
        if detail{self.directory.open_member(uuid);open=false;}
        if go{if let Some(p)=position{self.click_walk((p.x as f32,p.y as f32),ctx);}open=false;}
        if direct{if let Some(user)=chat{self.matrix.direct(user);self.social.visible=false;self.shell.people=false;}open=false;}
        if !open{self.shell.peer=None;}
    }
    fn duplicate_window(&mut self,ctx:&egui::Context){
        if !self.shell.duplicate{return;}
        let mut continue_here=false;let mut leave=false;
        egui::Window::new("Compte déjà connecté").id(egui::Id::new("duplicate-account-warning"))
            .anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).collapsible(false).resizable(false).default_width(390.).show(ctx,|ui|{
            ui.label("Une autre instance utilise déjà ce compte dans ce salon. Tu peux continuer ici ou quitter cette instance. Les deux sessions peuvent rester actives.");
            ui.checkbox(&mut self.shell.duplicate_checkbox,"Ne plus me rappeler cet avertissement");
            ui.horizontal(|ui|{
                continue_here=ui.button("Continuer ici").clicked();
                leave=ui.button("Quitter cette instance").clicked();
            });
        });
        if continue_here{self.shell.duplicate=false;if self.shell.duplicate_checkbox{self.shell.duplicate_dont_remind=true;}}
        if leave{self.disconnect();self.status="Connexion quittée. L’autre instance n’a pas été fermée.".into();}
    }
    fn desktop_settings(&mut self,ctx:&egui::Context,scenario:&str){
        if !self.shell.settings{return;}
        let mut open=true;
        egui::Window::new("Réglages").id(egui::Id::new("desktop-settings")).open(&mut open).default_width(380.).collapsible(false).show(ctx,|ui|{
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-110.).max(180.)).show(ui,|ui|{
                ui.heading("Affichage");
                ui.horizontal(|ui|{
                    ui.add(egui::Slider::new(&mut self.zoom,0.5..=3.).text("Zoom"));
                    if ui.button("Réinitialiser").clicked(){self.zoom=1.;}
                });
                if ui.checkbox(&mut self.shell.fullscreen,"Plein écran (F11)").changed(){ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.shell.fullscreen));}
                ui.separator();
                ui.heading("Audio et vidéo");
                self.media.settings(ui);
                self.map_audio.ui(ui);
                ui.separator();
                ui.heading("Préférences locales");
                ui.checkbox(&mut self.shell.attention,"Signaler les nouvelles conversations, messages et invitations en arrière-plan");
                ui.checkbox(&mut self.shell.invite_sound,"Son des invitations");
                egui::ComboBox::from_id_salt("native-bubble-sound").selected_text(format!("Son des bulles · {}",self.shell.bubble_sound.label())).show_ui(ui,|ui|{
                    for sound in preferences::BubbleSound::ALL{ui.selectable_value(&mut self.shell.bubble_sound,sound,sound.label());}
                });
                ui.add(egui::Slider::new(&mut self.shell.notification_volume,0.0..=1.0).text("Volume des notifications"));
                if ui.button("Préécouter le son").clicked(){self.shell.notifications.preview(self.shell.bubble_sound,self.shell.notification_volume,self.media.preferred_output());}

                ui.checkbox(&mut self.shell.duplicate_dont_remind,"Ne plus afficher l’avertissement de connexion en double");
                let mut remember=self.preferences.remember;
                if ui.checkbox(&mut remember,"Mémoriser les salles, le nom et les avatars sur cet appareil").changed(){
                    self.shell.preferences_notice.clear();
                    if let Err(e)=self.preferences.toggle(remember){self.shell.preferences_notice=e;}
                    else if remember&&self.joined{if let Some((room,pusher))=&self.loaded{
                        if let Err(e)=self.preferences.joined(room,&self.title,&self.player_name){self.shell.preferences_notice=e;}
                        if let (Some(uuid),Some(ids))=(&self.account_uuid,&self.account_avatar){
                            if let Err(e)=self.preferences.remember_avatar(pusher,uuid,ids,self.companion_id.as_deref()){self.shell.preferences_notice=e;}
                        }
                    }}
                }
                if self.preferences.remember&&ui.button("Effacer les préférences mémorisées").clicked(){self.shell.preferences_notice=match self.preferences.forget(){Ok(())=>"Historique local effacé.".into(),Err(e)=>e};}
                if !self.shell.preferences_notice.is_empty(){ui.small(&self.shell.preferences_notice);}
                self.session_settings(ui,true);
                ui.small("Les réglages sont enregistrés automatiquement. Le jeton du compte reste dans le coffre système, jamais dans le fichier de préférences.");
                ui.separator();
                egui::CollapsingHeader::new("Raccourcis").show(ui,|ui|{
                    ui.label("Flèches, WASD ou ZQSD : déplacement");
                    ui.label("Clic droit ou double-clic : marcher");
                    ui.label("Molette : zoom · E : interagir");
                    ui.label("F2 : chat · F3 : recherche · F4 : participants");
                    ui.label("Échap : interrompre le déplacement ou le suivi");
                });
                egui::CollapsingHeader::new("Session et diagnostics").show(ui,|ui|{
                    ui.label(&self.status);
                    if !self.script.status().is_empty(){ui.small(self.script.status());}
                    ui.label(format!("{} × {} tuiles · {} atlas · {} manquants",self.world.width,self.world.height,self.atlases.len(),self.missing_atlases));
                    if self.scene.unresolved>0{ui.label(format!("{} objets sans modèle",self.scene.unresolved));}
                    if self.scene.collection_failures>0{ui.label(format!("{} collections indisponibles",self.scene.collection_failures));}
                    if self.cache.failed_count()>0{ui.label(format!("{} textures non téléchargées ou illisibles",self.cache.failed_count()));}
                    ui.separator();
                    if let Some(bytes)=self.meter.current{ui.label(format!("{:.1} Mio (RSS)",benchmark::mib(bytes)));}else{ui.weak("Mémoire non disponible sur ce système.");}
                    if ui.button("Actualiser la mémoire").clicked(){self.meter.refresh();}
                    if self.meter.running(){
                        ui.add(egui::ProgressBar::new(self.meter.seconds() as f32/60.).show_percentage());
                        if ui.button("Annuler").clicked(){self.meter.stop();}
                    }else if ui.add_enabled(scenario!="loading",egui::Button::new("Mesurer pendant 60 s")).clicked(){self.meter.start(scenario.to_owned());}
                    if let Some((median,peak))=self.meter.summary(){ui.label(format!("Médiane : {:.1} Mio · Pic : {:.1} Mio",benchmark::mib(median),benchmark::mib(peak)));}
                    if self.meter.finished()&&ui.button("Copier CSV").clicked(){ctx.copy_text(self.meter.csv());}
                    ui.small("RSS du processus natif, hors VRAM. Aucune télémétrie.");
                });
            });
        });
        self.shell.settings=open;
    }

    fn object_panel(&mut self,ctx:&egui::Context){
        let Some(id)=self.selected_object.clone() else{return};
        if !self.joined||self.editor.visible||ctx.input(|i|i.key_pressed(egui::Key::Escape)){self.selected_object=None;return;}
        let Some(object)=self.scene.objects.iter().find(|o|o.id==id).filter(|o|objects::near(o,self.player_px)&&self.scene.can_read_object(o))else{self.selected_object=None;return;};
        let Some(info)=object.interaction.as_ref()else{self.selected_object=None;return;};
        let title=if info.name.is_empty(){"Interaction"}else{info.name.as_str()};
        let mut open=true;let mut action=None;
        egui::Window::new(title).id(egui::Id::new("object-actions")).open(&mut open).collapsible(false).default_width(260.).show(ctx,|ui|{
            if !info.description.is_empty(){ui.label(&info.description);}
            for a in &info.actions{
                let b=ui.button(a.label());
                let b=if let objects::Action::Link{link,..}=a{b.on_hover_text(link)}else{b};
                if b.clicked(){action=Some(a.clone());}
            }
        });
        if !open{self.selected_object=None;}
        if let Some(action)=action{
            match action{
                objects::Action::Link{link,..}=>{
                    if let Some(target)=objects::url(&self.map_url,&link){if let Err(e)=auth::launch(&target){self.status=e;}}
                    else{self.status="Adresse du site de carte non autorisée.".into();}
                }
                objects::Action::File{link,name,..}=>{
                    if let Some(session)=&self.session{
                        if let Err(e)=self.files.open(ctx,&self.map_url,self.scene.document_root.as_ref(),&link,&name,session){self.status=e;}
                    }
                }
                objects::Action::Audio{link,gain,broadcast,..}=>{
                    if broadcast{
                        if let Some(session)=&self.session{if let Err(e)=session.command(live::Command::EntitySound{id,url:link}){self.status=e;}}
                    }else if let Some(spec)=map_audio::resolve(&self.map_url,&link,f64::from(gain),false){self.map_audio.trigger(ctx,spec,None);}
                }
            }
        }
    }

    fn render_world(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_size().max(Vec2::splat(1.0));
        let (response, painter) = ui.allocate_painter(available, egui::Sense::click());
        let rect = painter.clip_rect();
        if self.remote&&response.hovered(){
            let scroll=ui.input(|i|i.smooth_scroll_delta.y);
            if scroll.abs()>0.01{self.zoom=(self.zoom*(scroll*0.002).exp()).clamp(0.5,3.);}
        }
        let visual=if self.joined&&!self.editor.visible{zone_features::visual(&self.scene,self.player_px)}else{zone_features::Visual::default()};
        let zoom=visual.focus.map(|f|{
            (rect.width()/(f.size.0+2.*f.margin).max(1.)).min(rect.height()/(f.size.1+2.*f.margin).max(1.)).clamp(0.1,3.)
        }).unwrap_or(self.zoom);
        let camera=visual.focus.map(|f|f.center).unwrap_or(self.player_px);
        let tile = if self.remote { (self.world.tile_width as f32 * zoom).max(0.1) }
            else { ((rect.width()-24.)/self.world.width as f32).min((rect.height()-24.)/self.world.height as f32).max(0.1) };
        let tile_y=if self.remote{self.world.tile_height as f32*zoom}else{tile};
        let extent = Vec2::new(self.world.width as f32 * tile, self.world.height as f32 * tile_y);
        let origin = if self.remote {
            let ideal=rect.center()-Vec2::new(camera.0*zoom,camera.1*zoom);
            Pos2::new(if extent.x>rect.width() { ideal.x.clamp(rect.right()-extent.x,rect.left()) } else {rect.center().x-extent.x/2.},
                if extent.y>rect.height() {ideal.y.clamp(rect.bottom()-extent.y,rect.top()) } else {rect.center().y-extent.y/2.})
        } else { rect.center()-extent/2. };
        let x1 = (((rect.left() - origin.x) / tile).floor().max(0.0) as usize).min(self.world.width);
        let y1 = (((rect.top() - origin.y) / tile_y).floor().max(0.0) as usize).min(self.world.height);
        let x2 = (((rect.right() - origin.x) / tile).ceil().max(0.0) as usize).min(self.world.width);
        let y2 = (((rect.bottom() - origin.y) / tile_y).ceil().max(0.0) as usize).min(self.world.height);
        let shape_stride = (((x2.saturating_sub(x1) * y2.saturating_sub(y1)) as f32 / 40_000.0).sqrt().ceil() as usize).max(1);
        let stride = ((1.0 / tile.min(tile_y)).ceil() as usize).max(1).max(shape_stride);
        let mut foreground=vec![];
        let animation_ms=self.animation_start.elapsed().as_millis() as u64;
        let mut animated=false;
        if !self.remote || self.atlases.is_empty() || stride > 1 {
            let mut mesh = egui::Mesh::default();
            for y in (y1..y2).step_by(stride) {
                for x in (x1..x2).step_by(stride) {
                    let gid = self.world.tiles[y*self.world.width+x];
                    let pos = origin + Vec2::new(x as f32 * tile, y as f32 * tile_y);
                    let size = Vec2::new(stride.min(self.world.width - x) as f32 * tile,
                        stride.min(self.world.height - y) as f32 * tile_y);
                    mesh.add_colored_rect(Rect::from_min_size(pos,size), tile_color(gid,self.remote));
                }
            }
            painter.add(egui::Shape::mesh(mesh));
        } else {
            // Batch quads per atlas and per visible layer, preserving layer order.
            for (layer,info) in self.world.layers.iter().zip(&self.world.layer_info) {
                if !info.visible{continue;}
                let mut meshes: Vec<egui::Mesh> = self.atlases.iter().map(|atlas|
                    egui::Mesh::with_texture(atlas.texture.id())).collect();
                let mut fallback = egui::Mesh::default();
                for y in y1..y2 {
                    for x in x1..x2 {
                        let raw = layer[y*self.world.width+x];
                        if raw & world::GID_MASK == 0 { continue; }
                        let pos = origin + Vec2::new(x as f32 * tile, y as f32 * tile_y);
                        let quad = Rect::from_min_size(pos,Vec2::new(tile,tile_y));
                        let (raw,anim)=self.world.animated_gid(raw,animation_ms);animated|=anim;
                        let tint=Color32::from_white_alpha((info.opacity*255.) as u8);
                        if let Some((index,uv)) = self.atlases.iter().enumerate().rev()
                            .find_map(|(i,atlas)| atlas.layout.uv_corners(raw).map(|uv| (i,uv))) {
                            let mesh = &mut meshes[index];
                            let offset = mesh.vertices.len() as u32;
                            let points = [quad.left_top(), quad.right_top(), quad.right_bottom(), quad.left_bottom()];
                            for (point, uv) in points.into_iter().zip(uv) {
                                mesh.vertices.push(egui::epaint::Vertex { pos: point, uv, color: tint });
                            }
                            mesh.indices.extend([offset,offset+1,offset+2,offset,offset+2,offset+3]);
                        } else { fallback.add_colored_rect(quad,tile_color(raw & world::GID_MASK,true).gamma_multiply(info.opacity)); }
                    }
                }
                for mesh in std::iter::once(fallback).chain(meshes){
                    if !mesh.indices.is_empty(){
                        let shape=egui::Shape::mesh(mesh);
                        if info.foreground{foreground.push(shape);}else{painter.add(shape);}
                    }
                }
            }
        }
        let scale = Vec2::new(tile / self.world.tile_width as f32, tile_y / self.world.tile_height as f32);
        let point = |x: f32, y: f32| origin + Vec2::new(x*scale.x, y*scale.y);
        if self.remote{
            let view=visible_view(rect,origin,scale,&self.world);
            self.last_view=Some(view);
            if let Some(session)=&self.session{session.viewport(view);}
        }
        if !self.editor.visible&&(response.clicked_by(egui::PointerButton::Secondary)||response.double_clicked()){
            if let Some(p)=response.interact_pointer_pos(){
                let target=((p.x-origin.x)/scale.x,(p.y-origin.y)/scale.y);
                self.click_walk(target,ui.ctx());
            }
        }
        if let Some(walk)=self.walk_path.as_ref().filter(|w|w.request.is_none()&&!w.following){
            let p=point(walk.end.0,walk.end.1);
            if rect.contains(p){painter.circle_stroke(p,6.,egui::Stroke::new(1.5_f32,Color32::from_rgb(93,220,184)));}
        }
        // Group geometry is based on server-confirmed centres and membership.
        for group in self.presence.groups.values(){
            let Some(center)=group.position else{continue};
            let p=point(center.x as f32,center.y as f32);
            let mut radius=32.0_f32;
            for id in &group.members{
                let position=if *id==self.social.self_id{Some(self.location(self.direction))}else{self.peers.get(id).and_then(|peer|peer.position)};
                if let Some(position)=position{
                    let dx=position.x as f32-center.x as f32;let dy=position.y as f32-center.y as f32;
                    radius=radius.max((dx*dx+dy*dy).sqrt()+20.);
                }
            }
            let radius=radius.min(160.)*scale.x.min(scale.y);
            if !rect.expand(radius).contains(p){continue;}
            let tint=if group.locked==Some(true){Color32::from_rgb(244,153,95)}else{Color32::from_rgb(93,220,184)};
            painter.circle_filled(p,radius,Color32::from_rgba_unmultiplied(tint.r(),tint.g(),tint.b(),16));
            painter.circle_stroke(p,radius,egui::Stroke::new(1.2_f32,tint.gamma_multiply(0.6)));
        }
        // Keep only visible textures in the working set, with depth order shared by people and objects.
        let mut draws: Vec<(f32, egui::Shape)> = Vec::new();
        let mut labels=Vec::new();
        let mut measured=Vec::new();
        let mut hovered:Option<(f32,String)>=None;
        let mut editor_hovered:Option<(f32,String)>=None;
        let mut nearest:Option<(f32,String)>=None;
        let pointer=response.hover_pos();
        for (index,object) in self.scene.objects.iter().enumerate() {
            let p = point(object.x, object.y);
            // The margin covers the maximum supported object texture dimensions.
            if !rect.expand(2048.0 * scale.x.max(scale.y)).contains(p) { continue; }
            if let Some(texture) = self.cache.get(&object.url) {
                let [w,h] = texture.size();
                if object.size!=(w as f32,h as f32){measured.push((index,(w as f32,h as f32)));}
                let target = Rect::from_min_size(p, Vec2::new(w as f32*scale.x,h as f32*scale.y));
                if !rect.intersects(target) { continue; }
                let mut mesh = egui::Mesh::with_texture(texture.id());
                mesh.add_rect_with_uv(target, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.,1.)), Color32::WHITE);
                let depth=object.y+h as f32+object.depth_offset;
                draws.push((depth, egui::Shape::mesh(mesh)));
                if self.editor.visible&&pointer.is_some_and(|p|target.contains(p))&&editor_hovered.as_ref().is_none_or(|(d,_)|depth>=*d){editor_hovered=Some((depth,object.id.clone()));}
                if self.joined&&!self.editor.visible&&object.interaction.is_some()&&objects::near(object,self.player_px)&&self.scene.can_read_object(object){
                    let dx=object.x+w as f32/2.-self.player_px.0;let dy=object.y+h as f32/2.-self.player_px.1;
                    let distance=dx*dx+dy*dy;
                    if nearest.as_ref().is_none_or(|(d,_)|distance<*d){nearest=Some((distance,object.id.clone()));}
                    if pointer.is_some_and(|p|target.contains(p))&&hovered.as_ref().is_none_or(|(d,_)|depth>=*d){
                        hovered=Some((depth,object.id.clone()));
                    }
                    if target.width()>5.&&target.height()>5.{
                        draws.push((depth+0.001,egui::Shape::rect_stroke(target,3.,egui::Stroke::new(1.0,Color32::from_rgb(93,220,184)),egui::StrokeKind::Inside)));
                    }
                }
            } else if self.cache.failed(&object.url) && rect.contains(p){
                let marker=Rect::from_min_size(p,Vec2::new(16.*scale.x,16.*scale.y));
                draws.push((object.y+16.+object.depth_offset,egui::Shape::rect_stroke(marker,2.,egui::Stroke::new(1.5_f32,Color32::LIGHT_RED),egui::StrokeKind::Inside)));
            }
        }
        for (index,size) in measured{self.scene.objects[index].size=size;}
        if self.editor.visible&&response.clicked_by(egui::PointerButton::Primary){
            if let Some(p)=response.interact_pointer_pos(){
                let x=(p.x-origin.x)/scale.x;let y=(p.y-origin.y)/scale.y;
                if !self.editor.place_at(x,y){
                    if self.editor.areas_tab(){self.editor.select_area(&self.scene,x,y);}
                    else if let Some((_,id))=editor_hovered{self.editor.select_object(&self.scene,&id);}
                }
            }
        }
        if let Some((_,id))=hovered{
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if response.clicked_by(egui::PointerButton::Primary)&&!response.double_clicked(){self.selected_object=Some(id);}
        }
        if let Some((_,id))=nearest{
            if !ui.ctx().wants_keyboard_input()&&ui.ctx().input(|i|i.key_pressed(egui::Key::E)){self.selected_object=Some(id);}
            painter.text(rect.left_top()+Vec2::new(10.,10.),egui::Align2::LEFT_TOP,"E ou clic : interagir",egui::FontId::proportional(13.),Color32::WHITE);
        }
        let base = self.loaded.as_ref().and_then(|(room,_)| url::Url::parse(room).ok());
        let tick = (self.animation_start.elapsed().as_millis()/100) as usize;
        let mut avatars = Vec::new();
        let now=Instant::now();
        for peer in self.peers.values() {
            if let Some(p) = peer.position {
                let (p,interpolating)=self.presence.position(peer.id,p,now);
                if interpolating&&rect.expand(tile*2.).contains(point(p.x as f32,p.y as f32)){ui.ctx().request_repaint_after(Duration::from_millis(16));}
                avatars.push((p, &peer.textures[..], peer.name.as_str(), false, peer.id,peer.has_outline.then_some(peer.outline),peer.companion.as_ref(),peer.availability));
            }
        }
        if !self.remote || self.joined {
            avatars.push((self.location(self.direction), &self.textures[..], self.player_name.as_str(), true,self.social.self_id,self.outline,self.companion_texture.as_ref(),self.social.zone_status.unwrap_or(self.social.status)));
        }
        let mut clicked_peer:Option<(i32,i32)>=None;
        for (position, textures, name, local, id,outline,companion,availability) in avatars {
            let p = point(position.x as f32, position.y as f32);
            if !rect.expand(tile*2.).contains(p) { continue; }
            let target = Rect::from_center_size(p,Vec2::new(32.*scale.x,32.*scale.y));
            if !local&&self.features.people&&!self.editor.visible&&response.clicked_by(egui::PointerButton::Primary)&&!response.double_clicked()&&response.interact_pointer_pos().is_some_and(|p|target.contains(p))&&clicked_peer.is_none_or(|(y,_)|position.y>=y){clicked_peer=Some((position.y,id));}
            let row = match position.direction { 0 => 3., 1 => 2., 3 => 1., _ => 0. };
            let col = if position.moving { [0.,1.,2.,1.][tick%4] } else { 1. };
            let mut visible = 0;
            if let Some(companion)=companion{
                let (at,direction,moving)=self.followers.update(id,position,now);
                if moving{ui.ctx().request_repaint_after(Duration::from_millis(32));}
                if let Some(url)=base.as_ref().and_then(|base|companion::resource(base,&companion.url)){
                    if let Some(texture)=self.cache.get(url.as_str()){
                        if let Some(uv)=companion::frame_uv(texture.size(),direction,moving,tick){
                            let target=Rect::from_center_size(point(at.x,at.y),Vec2::new(32.*scale.x,32.*scale.y));
                            let mut mesh=egui::Mesh::with_texture(texture.id());mesh.add_rect_with_uv(target,uv,Color32::WHITE);
                            draws.push((at.y+16.,egui::Shape::mesh(mesh)));
                        }
                    }
                }
            }
            if let Some(color)=outline{
                let c=Color32::from_rgb((color>>16) as u8,(color>>8) as u8,color as u8);
                draws.push((position.y as f32+15.9,egui::Shape::circle_stroke(p,tile*0.52,egui::Stroke::new(2.0_f32,c))));
            }
            for layer in textures.iter().take(16) {
                let url = base.as_ref().and_then(|b| b.join("/").ok()).and_then(|b|b.join(&layer.url).ok()).or_else(|| url::Url::parse(&layer.url).ok());
                let Some(url) = url else { continue };
                if base.as_ref().is_some_and(|b| b.scheme()=="https" && url.scheme()!="https") { continue; }
                let Some(texture) = self.cache.get(url.as_str()) else { continue };
                let [w,h] = texture.size();
                if w<96 || h<128 { continue; }
                let uv = Rect::from_min_max(Pos2::new(col*32./w as f32,row*32./h as f32),Pos2::new((col+1.)*32./w as f32,(row+1.)*32./h as f32));
                let mut mesh = egui::Mesh::with_texture(texture.id());
                mesh.add_rect_with_uv(target,uv,Color32::WHITE);
                draws.push((position.y as f32+16.,egui::Shape::mesh(mesh)));
                visible += 1;
            }
            if visible == 0 {
                draws.push((position.y as f32+16.,egui::Shape::circle_filled(p,(tile*0.28).max(2.),if local {Color32::from_rgb(93,220,184)} else {Color32::from_rgb(241,174,85)})));
            }
            if position.moving { ui.ctx().request_repaint_after(Duration::from_millis(100)); }
            if tile >= 12. { labels.push((p,name,availability)); }
            if let Some((text,_))=self.social.speech.get(&id){
                let galley=painter.layout(text.clone(),egui::FontId::proportional(12.),Color32::WHITE,180.);
                let at=p-Vec2::new(galley.size().x/2.,tile*0.9+galley.size().y);
                painter.rect_filled(Rect::from_min_size(at,galley.size()).expand(5.),6.,Color32::from_rgb(28,38,47));
                painter.galley(at,galley,Color32::WHITE);
            }
            if let Some((emote,_))=self.social.emotes.get(&id){
                painter.text(p+Vec2::new(tile*0.6,-tile*0.7),egui::Align2::CENTER_CENTER,emote,egui::FontId::proportional(20.),Color32::WHITE);
            }
        }
        if let Some((_,id))=clicked_peer{self.selected_object=None;self.shell.peer=Some(id);}
        draws.sort_by(|a,b| a.0.total_cmp(&b.0));
        for (_,shape) in draws { painter.add(shape); }
        for shape in foreground{painter.add(shape);}
        if let Some(highlight)=visual.highlight{highlight.paint(&painter,rect,origin,scale);}
        if self.editor.visible{
            if self.editor.areas_tab(){
                for a in self.scene.areas.iter().take(10000){
                    let bounds=Rect::from_min_max(point(a.x,a.y),point(a.x+a.width,a.y+a.height));
                    if rect.intersects(bounds)&&bounds.width()>0.&&bounds.height()>0.{painter.rect_stroke(bounds,0.,egui::Stroke::new(1.0,Color32::from_rgba_unmultiplied(110,200,255,140)),egui::StrokeKind::Inside);}
                }
            }
            if let Some((x,y,w,h))=self.editor.draft_rect(){
                let bounds=Rect::from_min_max(point(x,y),point(x+w.max(1.),y+h.max(1.)));
                if rect.intersects(bounds){painter.rect_stroke(bounds,1.,egui::Stroke::new(2.0,Color32::YELLOW),egui::StrokeKind::Inside);}
            }
        }
        if animated{ui.ctx().request_repaint_after(Duration::from_millis(32));}
        for (p,name,status) in labels {
            let at=p+Vec2::new(0.,tile*0.62);
            let name=name.chars().take(40).collect::<String>();
            let galley=painter.layout_no_wrap(name,egui::FontId::proportional(12.),Color32::WHITE);
            let bounds=Rect::from_center_size(at+Vec2::new(0.,8.),Vec2::new(galley.size().x+27.,galley.size().y+8.));
            painter.rect_filled(bounds,5.,Color32::from_rgba_unmultiplied(19,27,38,235));
            painter.rect_stroke(bounds,5.,egui::Stroke::new(1.,Color32::from_rgba_unmultiplied(255,255,255,40)),egui::StrokeKind::Inside);
            painter.circle_filled(bounds.left_center()+Vec2::new(9.,0.),4.5,desktop::status_color(status));
            painter.galley(bounds.left_center()+Vec2::new(18.,-galley.size().y/2.),galley,Color32::WHITE);
            if response.hover_pos().is_some_and(|p|bounds.contains(p)){
                painter.text(bounds.center_bottom()+Vec2::new(0.,5.),egui::Align2::CENTER_TOP,social::availability(status),egui::FontId::proportional(11.),Color32::WHITE);
            }
        }
    }
}

impl Drop for NativeApp{
    fn drop(&mut self){
        if self.automated_benchmark{return;}
        let current=self.current_settings();
        if current!=self.preferences.settings{self.preferences.settings=current;let _=self.preferences.save();}
    }
}
impl eframe::App for NativeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        self.poll_auth(ctx);
        self.poll_vault();
        self.poll_catalogue();
        if self.join_after_load && (self.catalogue.is_some()||self.account_avatar_ready()) && self.loaded.is_some() && self.session.is_none(){self.join_after_load=false;self.join(ctx);}
        self.cache.poll(ctx);
        self.poll_live(ctx);
        self.files.poll(ctx);self.recordings.poll(ctx);
        if let Some(at)=self.reconnect_at{
            if Instant::now()>=at&&self.session.is_none(){self.reconnect_at=None;self.join(ctx);}
            else{ctx.request_repaint_after(at.saturating_duration_since(Instant::now()).min(Duration::from_secs(1)));}
        }
        self.matrix.poll(ctx);
        if self.matrix.take_attention()&&self.features.chat&&self.features.matrix{self.shell.alert(ctx);}
        if let Some(session)=&self.session{
            if self.joined{
                self.social.update(ctx,session);
                self.presence.update(ctx,Instant::now());
                self.meetings.tick(ctx);
                self.zone_controls.tick(ctx);
                self.desks.tick(ctx,&self.scene,self.player_px,self.account_uuid.as_deref(),&self.player_name,session);
                self.shell.observe_bubbles(ctx,&self.social.rooms,self.social.zone_status.unwrap_or(self.social.status),self.media.preferred_output());
                self.media.poll(ctx,session,&self.social.rooms,self.social.zone_status.unwrap_or(self.social.status));
                if let Some(user)=self.matrix.user.clone().filter(|_|self.features.chat&&self.features.matrix){
                    if self.matrix_announced.as_ref()!=Some(&user) && session.command(live::Command::ChatId(user.clone())).is_ok(){self.matrix_announced=Some(user);}
                }
            }
        }
        if self.joined{self.poll_script(ctx);}
        self.move_player(ctx);
        if self.joined{
            self.scene.update_access_position(&mut self.world,self.player_px);
            let pos=self.location(self.direction);
            let mut areas:std::collections::BTreeSet<String>=self.scene.areas.iter().filter(|a|self.scene.can_enter(a)&&a.contains(pos.x as f32,pos.y as f32)).map(|a|a.name.clone()).filter(|n|!n.is_empty()).take(128).collect();
            areas.extend(self.world.legacy_names(pos.x as f32,pos.y as f32));
            let layers=self.world.active_layers(self.player.0,self.player.1).into_iter().collect();
            self.script.position(pos,areas,layers);
            for text in self.social.script_messages.drain(..){self.script.dispatch("chat",serde_json::json!(text));}
        }
        let sound=if self.joined{
            let p=self.location(self.direction);
            map_audio::current(&self.world,&self.scene,&self.map_url,p.x as f32,p.y as f32)
        }else{None};
        self.map_audio.update(ctx,sound,self.player_px);
        let mut area_exit=None;
        if self.joined{
            if let (Some((room,_)),Some(session))=(&self.loaded,&self.session){
                let pos=self.location(self.direction);
                self.zones.broadcast.update(&self.scene,room,(pos.x as f32,pos.y as f32),&self.meetings,&self.social.rooms,session);
                let permission=self.media.target_room().and_then(|room|self.zones.broadcast.permissions(room,&self.meetings));
                self.media.set_publish_permissions(permission);
                let (exit,left)=self.zones.update(&self.scene,&self.world,room,&self.map_url,pos.x as f32,pos.y as f32,self.social.status,self.features.chat&&self.features.matrix&&self.matrix_announced.is_some(),session);
                self.social.blocked_chat=self.zones.blocked_chat();
                self.social.zone_status=self.zones.imposed;
                for id in left{self.matrix.hide_area(&id);}
                area_exit=exit;
            }
        }
        if let Some(target)=area_exit{
            let same_origin=self.loaded.as_ref().and_then(|(room,_)|url::Url::parse(room).ok()).is_some_and(|base|base.join(&target).ok().is_some_and(|url|url.origin()==base.origin()));
            if same_origin{self.travel(ctx,&target);}else{self.teleport=Some(target);}
        }
        let scenario = if self.pending.is_some() { "loading".into() } else if self.joined {
            format!("native-room-{}-matrix{}",self.media.benchmark_mode(),self.matrix.user.is_some() as u8)
        } else if self.remote {"map-preview".into()}else{"local-demo".to_owned()};
        if self.automated_benchmark && !self.meter.running() && !self.meter.finished(){self.meter.start(scenario.clone());}
        if self.meter.running() && !self.meter.same_scenario(&scenario) {
            self.meter.stop();
        }
        self.meter.tick();
        if self.automated_benchmark && self.meter.finished(){
            if !self.benchmark_reported{self.benchmark_reported=true;print!("{}",self.meter.csv());}
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);return;
        }
        if self.meter.running() { ctx.request_repaint_after(Duration::from_millis(200)); }

        self.desktop_header(ctx);
        if !self.joined{
        egui::SidePanel::left("connection").resizable(true).default_width(260.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(12.0);
            ui.heading("Rejoindre une salle");
            if self.preferences.remember&&!self.preferences.rooms.is_empty()&&self.session.is_none()&&self.pending.is_none()&&self.auth_pending.is_none()&&self.reconnect_at.is_none(){
                ui.menu_button("Salles récentes",|ui|{
                    for room in &self.preferences.rooms{
                        if ui.button(if room.name.is_empty(){&room.url}else{&room.name}).on_hover_text(&room.url).clicked(){
                            self.room=room.url.clone();self.pusher.clear();ui.close_menu();
                        }
                    }
                });
            }
            ui.label("URL du salon");
            ui.add_enabled(self.pending.is_none()&&self.auth_pending.is_none()&&self.session.is_none()&&self.reconnect_at.is_none(),egui::TextEdit::singleline(&mut self.room).hint_text("https://…/@/…").desired_width(f32::INFINITY));
            if ui.checkbox(&mut self.shell.show_advanced,"Configuration avancée").changed(){ctx.request_repaint();}
            if self.shell.show_advanced{ui.label("Pusher (détection automatique si vide)");ui.add(egui::TextEdit::singleline(&mut self.pusher).hint_text("https://…/").desired_width(f32::INFINITY));}
            let enabled = self.pending.is_none() && self.auth_pending.is_none() && self.session.is_none()&&self.reconnect_at.is_none() && !self.room.trim().is_empty();
            if ui.add_enabled(enabled, egui::Button::new("Continuer en invité")).clicked() {
                self.loaded = None;
                self.load(ctx);
            }
            let sessions_enabled=enabled&&self.vault_pending.is_none();
            if self.preferences.remember_session&&self.preferences.session.is_some(){
                if ui.add_enabled(self.pending.is_none()&&self.auth_pending.is_none()&&self.session.is_none()&&self.reconnect_at.is_none()&&self.vault_pending.is_none(),egui::Button::new("Se reconnecter au dernier compte").fill(desktop::ACTIVE)).clicked(){self.resume_session(ctx);}
                ui.small("Reconnexion rapide au dernier salon · Matrix peut nécessiter la connexion complète.");
            }
            if ui.add_enabled(sessions_enabled, egui::Button::new("Se connecter à son compte")).clicked() { self.sign_in(ctx); }
            self.session_settings(ui,self.session.is_none());
            if !self.shell.preferences_notice.is_empty(){ui.small(&self.shell.preferences_notice);}
            if self.auth_pending.is_some() {
                ui.spinner();
                if ui.button("Annuler la connexion").clicked() {
                    if let Some(cancel)=self.auth_cancel.take() { cancel.store(true,std::sync::atomic::Ordering::Relaxed); }
                    self.auth_pending=None;
                    self.status="Connexion annulée.".into();
                }
            }
            if ui.add_enabled(self.pending.is_none() && self.auth_pending.is_none(), egui::Button::new("Démonstration locale")).clicked() {
                self.demo(ctx);
            }
            if self.pending.is_some() { ui.spinner(); }
            if self.remote && self.loaded.is_some() && self.auth_pending.is_none() {
                ui.separator();
                ui.label("Nom public de ton avatar");
                if self.features.force_name{
                    if let Some(name)=&self.account_name{self.player_name=name.clone();}
                    ui.label(&self.player_name);ui.weak("Nom imposé par l’identité du compte.");
                }else{ui.add(egui::TextEdit::singleline(&mut self.player_name).char_limit(24));}
                if self.session.is_none() {
                    if self.catalogue_pending.is_some() {
                        ui.spinner();
                        ui.label("Chargement des avatars…");
                    }
                    if self.account_avatar_ready(){
                        ui.label("✓ Avatar enregistré sur ton compte");
                        if ui.button("Modifier l’avatar").clicked(){self.choose_avatar(ctx);}
                    }else if let Some(catalogue)=&self.catalogue {
                        if self.account_connected&&self.account_avatar.is_some()&&ui.button("Conserver l’avatar du compte").clicked(){self.use_account_avatar=true;}
                        if !self.use_account_avatar{self.avatar_picker.ui(ui,catalogue,&mut self.custom_avatar,&mut self.selection,&mut self.cache);}
                    } else if self.catalogue_pending.is_none() {
                        if ui.button("Relancer le catalogue").clicked(){self.load_catalogue(ctx);}
                    }
                    if let Some(identity)=self.identity.as_ref().filter(|id|self.loaded.as_ref().is_some_and(|(room,pusher)|id.room==*room&&id.pusher==*pusher)){
                        ui.separator();
                        let label=if self.companion_id.is_some(){"Modifier le compagnon"}else{"Choisir un compagnon (facultatif)"};
                        if !self.companion_picker.visible&&ui.button(label).clicked(){self.companion_picker.open(identity,ctx);}
                        if self.companion_picker.ui(ui,identity,&mut self.companion_id,&mut self.cache){self.companion_dirty=true;}
                    }
                    if self.reconnect_at.is_some()&&ui.button("Annuler la reconnexion").clicked(){self.reconnect_at=None;self.reconnect_attempt=0;self.status="Déconnecté.".into();}
                    let ready=!self.player_name.trim().is_empty() && (self.catalogue.is_some()||self.account_avatar_ready())&&self.reconnect_at.is_none()&&self.loaded.as_ref().is_some_and(|(room,_)|room==self.room.trim());
                    if ui.add_enabled(ready, egui::Button::new("Rejoindre la salle")).clicked() { self.reconnect_attempt=0;self.save_profile_on_join=self.account_connected;self.join(ctx); }
                } else {
                    if ui.button("Déconnecter").clicked() { self.disconnect(); self.status = "Déconnecté.".into(); }
                    ui.spinner();ui.label("Connexion en cours…");
                }
            }
            ui.add_space(6.0);
            ui.separator();
            ui.label(&self.status);
            });
        });
        }
        if self.joined{
            if self.editor.visible{self.shell.people=false;self.social.visible=false;self.matrix.visible=false;}
            self.script.ui(ctx);
            if self.features.chat&&self.features.matrix&&self.matrix.visible{self.social.visible=false;self.shell.people=false;self.matrix.panel(ctx,self.features.upload);}
            else if self.features.chat&&self.social.visible{self.shell.people=false;if let Some(session)=&self.session{self.social.panel(ctx,session);}}
            else if self.features.people&&self.shell.people{self.people_panel(ctx);}
        }
        if let Some(session)=&self.session{if self.joined{let pos=self.location(self.direction);self.editor.ui(ctx,&mut self.scene,&self.world,&mut self.cache,session,pos.x,pos.y);}}
        let panel=if self.joined{egui::CentralPanel::default().frame(egui::Frame::NONE)}else{egui::CentralPanel::default()};
        let map_rect=panel.show(ctx, |ui| {
            if !self.joined{ui.heading(&self.title);ui.small(if self.remote{"Aperçu de la carte"}else{"Flèches, clic droit ou double-clic pour se déplacer."});}
            let rect=ui.available_rect_before_wrap();
            self.render_world(ui);
            rect
        }).inner;
        if self.joined{
            if let Some(width)=self.media.overlay_width(&self.social.rooms,map_rect.width()){
                egui::Area::new(egui::Id::new("native-call-overlay")).order(egui::Order::Middle)
                    .fixed_pos(egui::pos2(map_rect.right()-width-8.,map_rect.top()+8.)).show(ctx,|ui|{
                    ui.set_max_width(width);
                    egui::Frame::new().fill(Color32::from_rgba_unmultiplied(25,34,45,230)).corner_radius(8).inner_margin(6.).show(ui,|ui|{
                        ui.set_width((width-12.).max(1.));
                        self.media.video_strip(ui,&self.meetings,&self.social.rooms);
                    });
                });
            }
            self.context_actions(ctx);
            self.announcement_window(ctx);
        }else if let Some(target)=self.teleport.clone(){
            egui::Window::new("Destination").collapsible(false).show(ctx,|ui|{if ui.button("Rejoindre la destination").clicked(){self.travel(ctx,&target);}});
        }
        if self.joined&&self.features.chat{if let Some(session)=&self.session{self.meetings.activities_window(ctx,&self.social.rooms,&self.social.blocked_chat,session);}}
        let directory_action=if self.joined{if let (Some((room,_)),Some(session))=(&self.loaded,&self.session){self.directory.ui(ctx,room,self.account_connected&&self.features.people,self.features.chat&&self.features.matrix&&self.matrix.user.is_some(),session)}else{None}}else{None};
        if let Some(action)=directory_action{match action{
            directory::Action::Travel(target)=>{self.teleport=Some(target);},
            directory::Action::Chat(user)=>{self.matrix.direct(user);self.social.visible=false;self.shell.people=false;}
            directory::Action::Invite(uuid)=>{if self.account_uuid.as_ref()!=Some(&uuid){if let Some(session)=&self.session{self.invitations.request(uuid,None,session);}}}
        }}
        if self.joined{if let Some(session)=&self.session{self.media.screen_window(ctx,&mut self.meetings,session);if self.account_connected{self.recordings.ui(ctx,session);}}}
        self.desktop_settings(ctx,&scenario);
        self.duplicate_window(ctx);
        if self.joined&&self.shell.notifications.ui(ctx){
            if let Some(session)=&self.session{
                if self.social.zone_status.is_none()&&session.command(live::Command::Availability(1)).is_ok(){
                    self.social.status=1;self.media.request_bubble(&self.social.rooms);
                }
            }
        }
        self.autosave_settings(ctx);
        self.object_panel(ctx);
        if self.joined{
            self.peer_window(ctx);
            let permissions=self.moderation_permissions();
            if let Some(session)=&self.session{self.invitations.ui(ctx,session);self.moderation.ui(ctx,permissions,session);}
            self.files.ui(ctx);
            if let Some(target)=self.zone_controls.search(ctx,&self.scene,&self.world,self.player){self.click_walk(target,ctx);}
        }
    }
}

fn visible_view(rect:Rect,origin:Pos2,scale:Vec2,world:&World)->View{
    let low=|pixel:f32,offset:f32,s:f32,bound:i32|((((pixel-offset)/s-96.)/32.).floor()*32.).clamp(0.,bound as f32) as i32;
    let high=|pixel:f32,offset:f32,s:f32,bound:i32|((((pixel-offset)/s+96.)/32.).ceil()*32.).clamp(0.,bound as f32) as i32;
    let w=world.width as i32*world.tile_width;let h=world.height as i32*world.tile_height;
    View{left:low(rect.left(),origin.x,scale.x,w),top:low(rect.top(),origin.y,scale.y,h),
        right:high(rect.right(),origin.x,scale.x,w),bottom:high(rect.bottom(),origin.y,scale.y,h)}
}
fn tile_center(world:&World,p:(i32,i32))->(f32,f32){
    ((p.0 as f32+0.5)*world.tile_width as f32,(p.1 as f32+0.5)*world.tile_height as f32)
}
fn pixel_walk(world:&World,p:(f32,f32))->bool{
    p.0.is_finite()&&p.1.is_finite()&&p.0>=0.&&p.1>=0.&&world.can_walk((p.0/world.tile_width as f32).floor() as i32,(p.1/world.tile_height as f32).floor() as i32)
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

