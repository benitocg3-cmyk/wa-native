//! Native room and conversation transport with bounded queues.
use crate::{network, protocol::*, space};
use eframe::egui;
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::mpsc::{self, Receiver, SyncSender}, time::Duration};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::{header, HeaderValue}, protocol::WebSocketConfig, Message};
use uuid::Uuid;

pub enum Update {
    Joined(Joined),
    Enter(Peer),
    Move(PeerPosition),
    Leave(i32),
    Group(GroupUpdate), GroupMembers(GroupMembers), GroupGone(i32),
    FollowRequest(FollowRequest), FollowConfirm(FollowLink), FollowAbort(FollowLink),
    Announcement(Announcement), EntitySound(EntityMessage),
    FileToken(u64,Option<String>),
    Recording(u64,Result<crate::recordings::Reply,String>),
    Directory(u64,Result<crate::directory::Reply,String>),
    MeetingPatch(crate::meeting::Patch),MeetingResult(String,u64,bool),
    End(String), DuplicateSession,
    ProfileSaved{result:Result<(),String>,name:Option<String>},
    MeetingInvite(MeetingRequestReceived),MeetingInviteResponse(MeetingResponseReceived),MeetingInviteLimit,MeetingInviteClosed,
    SpaceOpened(String,String,bool), SpaceClosed(String), MatrixAreaGranted(String), MapEdit(crate::mapedit::Edit), MapEdits(Vec<crate::mapedit::Edit>), AccessTags(Vec<String>), JoinReady(bool), AreaVariable(AreaVariable),
    Variable(crate::protocol::Variable), ScriptEvent(crate::protocol::ScriptEvent), ScriptReply(u64,bool),
    SpaceUsers(space::Users), SpaceUser(space::UserChange), SpaceUserLeft(space::UserLeft),
    SpaceEvent(space::PublicIn), SpacePrivate(space::PrivateIn), IceServers(space::IceServers), IceFailed,
    Details(PeerDetails), Emote(EmoteEvent), MoveTo(Position), Teleport(String), Notice(String),
}

/// Only transport failures are retryable. Refused identities, protocol versions
/// and permission errors are deliberately not retried. Duplicate sessions are a warning.
pub fn retryable(reason:&str)->bool{
    matches!(reason,"Aucune réponse attendue du serveur."|"Envoi interrompu."|"Serveur déconnecté."|
        "Transport interrompu."|"Connexion interrompue."|"Délai de connexion WebSocket dépassé."|
        "Réseau WebSocket inaccessible."|"Serveur momentanément indisponible."|"Envoi du join impossible."|
        "Join espace interrompu."|"Sortie espace interrompue."|"Espace interrompu."|"Envoi pong impossible."|"ICE indisponible.")
}
pub enum Command {
    ReadyJoin(Option<Position>),
    LockGroup(bool), InviteFollow, ConfirmFollow(i32), StopFollow(Option<i32>),
    MeetingInvite(MeetingRequest),MeetingAnswer{accept:bool,request:MeetingRequestReceived},
    ReportPlayer(ReportPlayer),BanPlayer(BanPlayer),
    EntitySound{id:String,url:String},
    FileToken(u64),
    Recording{request:u64,query:crate::recordings::Request},
    Directory{request:u64,query:crate::directory::Request},
    MeetingAction{room:String,request:u64,action:crate::meeting::Action},
    AnnotationDraft{room:String,event:crate::annotation::Event},
    ZoneLock{area_id:String,property_id:String,locked:bool},
    Chat{room:String,text:String,quote:Option<space::Quote>},
    Reaction{room:String,reaction:space::Reaction},
    Typing{room:String,typing:bool},
    Edit(crate::mapedit::Edit),
    PersonalDesk(crate::personal::Change),
    ScopedObject(crate::mapedit::ScopedObjectEdit),
    ScriptVariable{request:u64,variable:crate::protocol::Variable,player:Option<crate::protocol::PlayerVariable>},
    ScriptEvent{request:u64,event:crate::protocol::SendScriptEvent},
    Say(String), Emote(String), Availability(i32), ChatId(String), Outline(Option<u32>),
    EnterArea(space::Request),EnterBroadcast{request:space::Request,filter:i32,global:bool},BroadcastState{room:String,speaker:bool,attendees:bool}, ExitArea(String), MatrixAreaEnter(String), MatrixAreaLeave(String),
    RequestIce,
    MediaState{room:String,mic:bool,camera:bool,screen:bool},
    MediaSignal{room:String,receiver:String,signal:space::WebRtcSignal,screen:bool},
    MediaRestart{room:String,user:Option<String>,connection:Option<String>},
    MicrophonePublished{room:String,sid:String},
}
pub struct Session {
    pub inbox: Receiver<Update>,
    moves: watch::Sender<Position>,
    views: watch::Sender<View>,
    stop: watch::Sender<bool>,
    commands: tokio::sync::mpsc::Sender<Command>,
}
impl Session {
    pub fn move_to(&self, position: Position) { self.moves.send_replace(position); }
    pub fn viewport(&self, view:View) {
        self.views.send_if_modified(|previous|{
            if *previous==view{false}else{*previous=view;true}
        });
    }
    pub fn command(&self,command:Command)->Result<(),String>{
        self.commands.try_send(command).map_err(|_|"File d'envoi indisponible.".into())
    }
}
impl Drop for Session {
    fn drop(&mut self) { self.stop.send_replace(true); }
}

#[derive(Deserialize)]
struct Identity {
    #[serde(rename = "authToken")]
    token: String,
}
#[derive(Clone, Deserialize)]
pub struct Texture {
    pub id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub url: String,
}
#[derive(Clone, Deserialize)]
pub struct Collection { #[serde(default)] pub name: String, pub textures: Vec<Texture> }
#[derive(Clone, Deserialize)]
pub struct Part { pub collections: Vec<Collection>, pub required: Option<bool> }
pub const PARTS: [&str;6] = ["body", "eyes", "hair", "clothes", "hat", "accessory"];
pub struct Catalogue {
    pub parts: BTreeMap<String, Part>,
    pub identity: crate::auth::Identity,
}
impl Catalogue {
    pub fn choices(&self, part: &str) -> impl Iterator<Item=&Texture> {
        self.parts.get(part).into_iter().flat_map(|p| p.collections.iter()).flat_map(|c| c.textures.iter())
    }
    pub fn default_selection(&self) -> BTreeMap<String,String> {
        let mut selected=BTreeMap::new();
        if let Some(full)=self.choices("woka").next() {
            selected.insert("woka".into(),full.id.clone());
        } else {
            for part in PARTS {
                if self.parts.get(part).and_then(|p|p.required).unwrap_or(part=="body") {
                    if let Some(texture)=self.choices(part).next() { selected.insert(part.into(),texture.id.clone()); }
                }
            }
        }
        selected
    }
    /// Reconstruct an editable catalogue selection without quietly replacing
    /// unknown saved IDs or required layers with a default avatar.
    pub fn selection_from_ids(&self,ids:&[String])->Option<BTreeMap<String,String>>{
        if ids.is_empty()||ids.len()>PARTS.len(){return None;}
        if ids.len()==1&&self.choices("woka").any(|t|t.id==ids[0]){
            return Some(BTreeMap::from([("woka".into(),ids[0].clone())]));
        }
        let mut selected=BTreeMap::new();
        for id in ids{
            let mut matching=PARTS.into_iter().filter(|part|self.choices(part).any(|t|&t.id==id));
            let part=matching.next()?;
            if matching.next().is_some()||selected.insert(part.to_owned(),id.clone()).is_some(){return None;}
        }
        let checked=self.selected_ids(&selected).ok()?;
        if checked.len()!=ids.len()||!checked.iter().all(|id|ids.contains(id)){return None;}
        Some(selected)
    }
    pub fn selected_ids(&self, selected: &BTreeMap<String,String>) -> Result<Vec<String>,String> {
        if let Some(id)=selected.get("woka") {
            if self.choices("woka").any(|texture| &texture.id==id) { return Ok(vec![id.clone()]); }
        }
        let mut textures=Vec::new();
        for part in PARTS {
            let chosen=selected.get(part).filter(|id|self.choices(part).any(|texture| &texture.id==*id));
            if let Some(id)=chosen { textures.push(id.clone()); }
            else if self.parts.get(part).and_then(|p|p.required).unwrap_or(part=="body") {
                let first=self.choices(part).next().ok_or("Avatar requis indisponible.")?;
                textures.push(first.id.clone());
            }
        }
        if textures.is_empty() { return Err("Aucun avatar utilisable.".into()); }
        Ok(textures)
    }
}
pub fn catalogue(room: &str, pusher: &str, token: Option<String>) -> Result<Catalogue, String> {
    let room = network::validated_url(room)?;
    if room.query().is_some() || room.fragment().is_some() { return Err("URL de salon sans jeton requise.".into()); }
    let client = network::http_client()?;
    let base = network::resolve_pusher(&client, &room, pusher)?;
    let auth_url = network::endpoint(&base, "anonymLogin")?;
    let identity: Identity = if let Some(token) = token { Identity { token } } else { serde_json::from_slice(&network::bytes(client.post(auth_url).send()
        .map_err(|_| "Connexion anonyme indisponible.")?)?)
        .map_err(|_| "Réponse d'identité incompatible.")? };
    let mut skins = network::endpoint(&base, "woka/list")?;
    skins.query_pairs_mut().append_pair("roomUrl", room.as_str());
    let available: BTreeMap<String, Part> = serde_json::from_slice(&network::bytes(client.get(skins)
        .header("Authorization", identity.token.as_str()).send().map_err(|_| "Catalogue d'avatars inaccessible.")?)?)
        .map_err(|_| "Catalogue d'avatars incompatible.")?;
    Ok(Catalogue { parts:available, identity:crate::auth::Identity { token:identity.token, room:room.to_string(), pusher:base } })
}

struct Connection {
    url: url::Url,
    token: String,
}

// Like the original frontend, one process has one tab identity. New sockets
// still get unique connection IDs, so a reconnect cannot impersonate another app instance.
fn tab_id()->&'static Uuid{
    static TAB:std::sync::OnceLock<Uuid>=std::sync::OnceLock::new();
    TAB.get_or_init(Uuid::new_v4)
}
fn prepare(identity:crate::auth::Identity, textures:Vec<String>, companion:Option<String>, name:&str, initial:Position,view:View) -> Result<Connection, String> {
    let room = network::validated_url(&identity.room)?;
    let base = identity.pusher;
    let client=network::http_client()?;
    let version = network::api_version(&client, &base, &room)?;
    let mut socket = network::endpoint(&base, "ws/room")?;
    let scheme = if socket.scheme() == "https" { "wss" } else { "ws" };
    socket.set_scheme(scheme).map_err(|_| "URL WebSocket invalide.")?;
    let mut query = socket.query_pairs_mut();
    query.append_pair("roomId", room.as_str())
        .append_pair("version", &version)
        // Required by pre-nonce servers; ignored by the current pusher.
        .append_pair("name",name).append_pair("x",&initial.x.to_string()).append_pair("y",&initial.y.to_string())
        .append_pair("top",&view.top.to_string()).append_pair("bottom",&view.bottom.to_string())
        .append_pair("left",&view.left.to_string()).append_pair("right",&view.right.to_string()).append_pair("availabilityStatus","1")
        .append_pair("chatID", "").append_pair("roomName", "")
        .append_pair("cameraState", "false").append_pair("microphoneState", "false")
        .append_pair("screenSharingState", "false")
        .append_pair("tabId", &tab_id().to_string())
        .append_pair("connectionId", &Uuid::new_v4().to_string());
    for id in textures { query.append_pair("characterTextureIds", &id); }
    if let Some(id)=companion.filter(|id|crate::auth::valid_texture_id(id)){query.append_pair("companionTextureId",&id);}
    drop(query);
    Ok(Connection { url: socket, token: identity.token })
}

fn short_message(text:&str,limit:usize)->String{text.chars().filter(|c|!c.is_control()||*c=='\n').take(limit).collect()}

fn notify(tx: &SyncSender<Update>, ctx: &egui::Context, update: Update) -> Result<(), String> {
    tx.try_send(update).map_err(|_| "File d'événements saturée ou fermée.".to_string())?;
    ctx.request_repaint();
    Ok(())
}

// A server can start sending peer signalling and roster changes while the join
// query is still in flight. Retain only events for a server-authorized pending
// join, and release them in wire order after the space has been opened.
#[derive(Default)]
struct EarlySpace {
    events:std::collections::VecDeque<(String,Sub,usize)>,bytes:usize,
}
impl EarlySpace {
    fn push(&mut self,name:String,event:Event){
        let sub=Sub{event:Some(event)};let size=sub.encoded_len();
        if self.events.len()<64&&self.bytes.saturating_add(size)<=1024*1024{
            self.bytes+=size;self.events.push_back((name,sub,size));
        }
    }
    fn take(&mut self,name:&str)->Vec<Event>{
        let mut result=Vec::new();let mut rest=std::collections::VecDeque::new();
        while let Some((n,sub,size))=self.events.pop_front(){
            if n==name{self.bytes=self.bytes.saturating_sub(size);if let Some(event)=sub.event{result.push(event);}}
            else{rest.push_back((n,sub,size));}
        }
        self.events=rest;result
    }
    fn discard(&mut self,name:&str){drop(self.take(name));}
}
fn space_event_name(event:&Event)->Option<&str>{
    match event{
        Event::Meeting(p)=>Some(&p.room),Event::SpaceUsers(u)=>Some(&u.name),
        Event::SpaceUser(u)|Event::SpaceUpdate(u)=>Some(&u.name),Event::SpaceUserLeft(u)=>Some(&u.name),
        Event::Public(e)=>Some(&e.name),Event::Private(e)=>Some(&e.name),_=>None,
    }
}
/// Convert the private roster-sync form as well as regular watched-space events.
/// The outer envelope carries the local room name even when the nested message
/// contains an internal/world-prefixed space name.
fn space_update(event:Event)->Option<Update>{
    Some(match event{
        Event::Meeting(mut p)=>{if p.patch.len()>1024*1024{p.patch.clear();}Update::MeetingPatch(p)},
        Event::SpaceUsers(u)=>Update::SpaceUsers(u),
        Event::SpaceUser(u)|Event::SpaceUpdate(u)=>Update::SpaceUser(u),
        Event::SpaceUserLeft(u)=>Update::SpaceUserLeft(u),
        Event::Public(e)=>Update::SpaceEvent(e),
        Event::Private(mut e)=>{
            match e.event.as_mut().and_then(|v|v.kind.take()){
                Some(space::PrivateKind::RosterAdd(mut u))|Some(space::PrivateKind::RosterUpdate(mut u))=>{u.name=e.name;Update::SpaceUser(u)},
                Some(space::PrivateKind::RosterRemove(mut u))=>{u.name=e.name;Update::SpaceUserLeft(u)},
                Some(kind)=>{if let Some(v)=e.event.as_mut(){v.kind=Some(kind);}Update::SpacePrivate(e)},
                None=>return None,
            }
        }
        _=>return None,
    })
}
fn needs_ice(event:&Update)->bool{
    matches!(event,Update::SpacePrivate(e) if e.event.as_ref().and_then(|v|v.kind.as_ref()).is_some_and(|kind|match kind{
        space::PrivateKind::WebRtcStart(_)=>true,
        space::PrivateKind::Strategy(s)|space::PrivateKind::Switch(s)=>s.strategy=="WEBRTC",
        _=>false,
    }))
}
const ICE_QUERY:i32=1_000_000_000;
pub fn start(identity:crate::auth::Identity, textures:Vec<String>, companion:Option<String>, profile_update:Option<crate::auth::ProfileUpdate>, name: String, initial: Position, view: View, ctx: egui::Context) -> Session {
    let (tx, inbox) = mpsc::sync_channel(256);
    let (moves, positions) = watch::channel(initial);
    let (views,view_rx)=watch::channel(view);
    let (stop, cancel) = watch::channel(false);
    let (commands,cmd_rx)=tokio::sync::mpsc::channel(64);
    std::thread::spawn(move || {
        // As in the original client, commit explicitly chosen account
        // preferences before joining: some admin services prioritize their
        // saved profile over local IDs (notably when removing a companion).
        if let Some(update)=profile_update{
            let name=update.name.clone();
            let result=crate::auth::save_profile(identity.clone(),update.name,update.ids,update.companion);
            let _=notify(&tx,&ctx,Update::ProfileSaved{result,name});
        }
        if *cancel.borrow(){return;}
        let result = prepare(identity, textures, companion, &name, initial, view).and_then(|connection| {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|_| "Impossible d'initialiser le transport.")?;
            rt.block_on(run(connection, name, initial, view, positions, view_rx, cancel, cmd_rx, &tx, &ctx))
        });
        let _ = notify(&tx, &ctx, Update::End(result.err().unwrap_or_else(|| "Session terminée.".into())));
    });
    Session { inbox, moves, views, stop, commands }
}

async fn run(
    connection: Connection, name: String, _initial: Position, _view: View,
    mut positions: watch::Receiver<Position>, mut view_rx:watch::Receiver<View>, mut cancel: watch::Receiver<bool>,
    mut commands: tokio::sync::mpsc::Receiver<Command>,
    tx: &SyncSender<Update>, ctx: &egui::Context,
) -> Result<(), String> {
    if *cancel.borrow() { return Ok(()); }
    let mut request = connection.url.as_str().into_client_request().map_err(|_| "Requête WebSocket invalide.")?;
    request.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_str(&connection.token)
        .map_err(|_| "Jeton de session incompatible.")?);
    let config = WebSocketConfig::default().read_buffer_size(16 * 1024).write_buffer_size(8 * 1024).max_write_buffer_size(2 * 1024 * 1024).max_message_size(Some(2 * 1024 * 1024)).max_frame_size(Some(2 * 1024 * 1024));
    let (socket, _) = tokio::time::timeout(Duration::from_secs(12), tokio_tungstenite::connect_async_with_config(request, Some(config), true))
        .await.map_err(|_| "Délai de connexion WebSocket dépassé.")?
        .map_err(|error|match error{
            tokio_tungstenite::tungstenite::Error::Io(_)|tokio_tungstenite::tungstenite::Error::ConnectionClosed=> "Réseau WebSocket inaccessible.".to_owned(),
            tokio_tungstenite::tungstenite::Error::Http(response)=>format!("Connexion WebSocket : HTTP {}.",response.status()),
            _=>"Connexion WebSocket rejetée (version, avatar ou accès).".into(),
        })?;
    let (mut sink, mut stream) = socket.split();
    let mut nonce = 1u32;
    let mut incoming = 0u32;
    let mut local_join_requested = false;
    let mut connected_received=false;
    let legacy=std::cell::Cell::new(false);
    let mut wire_known=false;
    let mut joined = false;
    let mut local_id=0i32;
    let mut sent_view=None::<View>;
    let mut can_edit=false;let mut admin_confirmed=false;
    let mut spaces=space::Tracker::default();
    let mut local_textures=Vec::new();
    let mut early=EarlySpace::default();
    let mut ice_ready=false;let mut ice_needed=false;let mut ice_attempts=0u8;
    let mut next_ice=tokio::time::Instant::now();

    let mut next_meeting_query=900_000_000i32;
    let mut record_query:Option<(i32,u64,std::time::Instant,crate::recordings::Request)>=None;
    let mut next_record_query=2_100_000_000i32;
    let mut directory_query:Option<(i32,u64,std::time::Instant,crate::directory::Request)>=None;
    let mut next_directory_query=2_050_000_000i32;
    let mut meeting_queries=BTreeMap::<i32,(String,u64,std::time::Instant,Duration)>::new();
    let mut next_matrix_query=1_000_000_001i32;
    let mut next_script_query=1_500_000_000i32;
    let mut next_file_query=2_000_000_000i32;
    let mut file_query:Option<(i32,u64,std::time::Instant)>=None;
    let mut script_queries=BTreeMap::<i32,(u64,std::time::Instant)>::new();
    let mut script_rate=std::time::Instant::now();let mut script_count=0u32;
    let mut matrix_queries=BTreeMap::<i32,String>::new();
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut next_out = |body: Out| {
        let frame = if legacy.get(){Client{kind:Some(body)}.encode_to_vec()}else{encode(nonce, body)};
        nonce = nonce.wrapping_add(1);
        Message::Binary(frame.into())
    };
    loop {
        tokio::select! {
            _ = cancel.changed() => { let _ = sink.send(Message::Close(None)).await; return Ok(()); }
            _ = tokio::time::sleep_until(next_ice), if ice_needed&&!ice_ready=>{
                if ice_attempts<3{
                    ice_attempts+=1;next_ice=tokio::time::Instant::now()+Duration::from_secs(3);
                    sink.send(next_out(Out::Query(space::Query{id:ICE_QUERY,kind:Some(space::QueryKind::Ice(Empty{}))}))).await.map_err(|_|"ICE indisponible.")?;
                }else{ice_needed=false;notify(tx,ctx,Update::IceFailed)?;}
            }
            _ = tokio::time::sleep_until(deadline) => return Err("Aucune réponse attendue du serveur.".into()),
            changed = positions.changed() => {
                if changed.is_err() { return Ok(()); }
                let position = *positions.borrow_and_update();
                if joined {
                    let viewport=(*view_rx.borrow_and_update()).for_position(position);
                    sink.send(next_out(Out::Move(Move { position: Some(position), viewport: Some(viewport) }))).await
                        .map_err(|_| "Envoi interrompu.")?;
                    sent_view=Some(viewport);
                }
            }
            changed=view_rx.changed()=>{
                if changed.is_err(){return Ok(());}
                let view=(*view_rx.borrow_and_update()).for_position(*positions.borrow());
                if joined&&sent_view!=Some(view){
                    sink.send(next_out(Out::Viewport(view))).await.map_err(|_|"Envoi interrompu.")?;
                    sent_view=Some(view);
                }
            }
            command = commands.recv() => {
                let Some(command)=command else {return Ok(())};
                if let Command::ReadyJoin(position)=&command{
                    if connected_received&&!local_join_requested&&!joined{
                        let Some(position)=*position else{return Err("Aucun point de départ autorisé pour ce compte.".into());};
                        local_join_requested=true;
                        let viewport=(*view_rx.borrow_and_update()).for_position(position);
                        sent_view=Some(viewport);
                        sink.send(next_out(Out::Join(Join{position:Some(position),viewport:Some(viewport),name:name.clone(),availability:1}))).await.map_err(|_|"Envoi du join impossible.")?;
                    }
                    continue;
                }
                if !joined {continue;}
                let mut outgoing=Vec::new();
                let mut echo=None;
                let mut script_ack=None;
                match command {
                    Command::RequestIce if !ice_ready=>{ice_attempts=0;ice_needed=true;next_ice=tokio::time::Instant::now();}
                    Command::MeetingAction{room,request,action}=>{
                        meeting_queries.retain(|_,(_,_,at,timeout)|at.elapsed()<*timeout);
                        if spaces.active(&room).is_some()&&meeting_queries.len()<24&&!meeting_queries.values().any(|(r,_,_,_)|r==&room)&&crate::activities::valid_action(&action)&&crate::annotation::valid_action(&action)&&crate::meeting::valid_action(&action){
                            use crate::meeting::{Query,StateQuery};
                            let id=next_meeting_query;next_meeting_query=if id>=999_999_999{900_000_000}else{id+1};
                            let timeout=Duration::from_secs(if matches!(&action,crate::meeting::Action::StartRecording(_)|crate::meeting::Action::StopRecording(_)){60}else{12});
                            meeting_queries.insert(id,(room.clone(),request,std::time::Instant::now(),timeout));
                            outgoing.push(Out::Query(space::Query{id,kind:Some(space::QueryKind::Meeting(Query{room,query:Some(StateQuery{action:Some(action)})}))}));
                        }else{notify(tx,ctx,Update::MeetingResult(room,request,false))?;}
                    }
                    Command::AnnotationDraft{room,event}=>{
                        if spaces.active(&room).is_some()&&crate::annotation::valid_event(&event)&&event.encoded_len()<=65536{
                            outgoing.push(Out::Public(space::PublicOut{name:room,event:Some(space::PublicEvent{kind:Some(space::PublicKind::Annotation(event))})}));
                        }
                    }
                    Command::ZoneLock{area_id,property_id,locked} if !area_id.is_empty()&&area_id.len()<=128&&!property_id.is_empty()&&property_id.len()<=128=>
                        outgoing.push(Out::SetAreaVariable(AreaVariable{area_id,property_id,key:"lock".into(),value:locked.to_string()})),
                    Command::Directory{request,query}=>{
                        if directory_query.as_ref().is_some_and(|(_,_,at,_)|at.elapsed()<Duration::from_secs(20)){
                            notify(tx,ctx,Update::Directory(request,Err("Une recherche est déjà en cours.".into())))?;
                        }else if let Some(kind)=query.query(){
                            let id=next_directory_query;next_directory_query=if id>=2_099_999_999{2_050_000_000}else{id+1};
                            directory_query=Some((id,request,std::time::Instant::now(),query));
                            outgoing.push(Out::Query(space::Query{id,kind:Some(kind)}));
                        }else{notify(tx,ctx,Update::Directory(request,Err("Recherche invalide.".into())))?;}
                    }
                    Command::Recording{request,query}=>{
                        if record_query.as_ref().is_some_and(|(_,_,at,_)|at.elapsed()<Duration::from_secs(20)){
                            notify(tx,ctx,Update::Recording(request,Err("Une demande est déjà en cours.".into())))?;
                        }else if let Some(kind)=query.query(){
                            let id=next_record_query;next_record_query=if id>=i32::MAX-1{2_100_000_000}else{id+1};
                            record_query=Some((id,request,std::time::Instant::now(),query));
                            outgoing.push(Out::Query(space::Query{id,kind:Some(kind)}));
                        }else{notify(tx,ctx,Update::Recording(request,Err("Demande invalide.".into())))?;}
                    }
                    Command::FileToken(request)=>{
                        if file_query.as_ref().is_some_and(|(_,_,at)|at.elapsed()<Duration::from_secs(15)){
                            notify(tx,ctx,Update::FileToken(request,None))?;
                        }else{
                            let id=next_file_query;
                            next_file_query=if id>=2_099_999_999{2_000_000_000}else{id+1};
                            file_query=Some((id,request,std::time::Instant::now()));
                            outgoing.push(Out::Query(space::Query{id,kind:Some(space::QueryKind::MapStorageJwt(Empty{}))}));
                        }
                    }
                    Command::EntitySound{id,url} if !id.is_empty()&&id.len()<=512&&!url.is_empty()&&url.len()<=2048=>
                        outgoing.push(Out::Entity(EntityMessage{id,event:Some(EntityEvent{sound:Some(EntitySound{url})})})),
                    Command::LockGroup(locked)=>outgoing.push(Out::LockGroup(GroupLock{locked})),
                    Command::InviteFollow if local_id>0=>outgoing.push(Out::FollowRequest(FollowRequest{leader:local_id,forced:false})),
                    Command::ConfirmFollow(leader) if leader>0&&leader!=local_id&&local_id>0=>outgoing.push(Out::FollowConfirm(FollowLink{leader,follower:local_id})),
                    Command::StopFollow(leader) if local_id>0=>{
                        let (leader,follower)=match leader{Some(id) if id>0&&id!=local_id=>(id,local_id),None=>(local_id,0),_=>continue};
                        outgoing.push(Out::FollowAbort(FollowLink{leader,follower}));
                    }
                    Command::ReportPlayer(mut report) if local_id>0&&crate::invitations::valid_uuid(&report.reported_user_uuid)=>{
                        report.report_comment=short_message(&report.report_comment,2000);
                        if !report.report_comment.trim().is_empty(){outgoing.push(Out::ReportPlayer(report));}
                    }
                    Command::BanPlayer(mut ban) if local_id>0&&admin_confirmed&&crate::invitations::valid_uuid(&ban.ban_user_uuid)&&!ban.by_ip=>{
                        ban.ban_user_name=short_message(&ban.ban_user_name,80);
                        ban.reason=short_message(&ban.reason,2000);
                        if !ban.reason.trim().is_empty(){outgoing.push(Out::BanPlayer(ban));}
                    }
                    Command::MeetingInvite(request) if local_id>0&&crate::invitations::valid_uuid(&request.receiver_user_uuid)&&request.receiver_user_id!=Some(local_id)=>{
                        outgoing.push(Out::MeetingRequest(request));
                    }
                    Command::MeetingAnswer{accept,request} if local_id>0&&crate::invitations::valid_uuid(&request.sender_user_uuid)&&crate::invitations::valid_room(&request.sender_play_uri)=>{
                        outgoing.push(Out::MeetingResponse(MeetingResponse{accept,request_sender_user_uuid:request.sender_user_uuid.clone()}));
                        if accept{outgoing.push(Out::AskPosition(AskPosition{user_identifier:request.sender_user_uuid,play_uri:request.sender_play_uri,ask_type:0,user_id:request.sender_user_id}));}
                    }
                    Command::Chat{room,text,quote} if !text.trim().is_empty() && text.len()<=16_000=>{
                        if let Some(self_id)=spaces.active(&room){
                            let chat=space::Chat{text, textures:local_textures.clone(),sender_name:Some(name.clone()),id:Some(Uuid::new_v4().to_string()),quote};
                            let event=space::PublicEvent{kind:Some(space::PublicKind::Chat(chat))};
                            outgoing.push(Out::Public(space::PublicOut{name:room.clone(),event:Some(event.clone())}));
                            echo=Some(space::PublicIn{name:room,event:Some(event),sender:self_id.to_owned()});
                        }
                    }
                    Command::Reaction{room,reaction} if reaction.emoji.len()<=64=>{
                        if let Some(self_id)=spaces.active(&room){
                            let event=space::PublicEvent{kind:Some(space::PublicKind::Reaction(reaction))};
                            outgoing.push(Out::Public(space::PublicOut{name:room.clone(),event:Some(event.clone())}));
                            echo=Some(space::PublicIn{name:room,event:Some(event),sender:self_id.to_owned()});
                        }
                    }
                    Command::Typing{room,typing}=>{
                        if spaces.active(&room).is_some(){
                            outgoing.push(Out::Public(space::PublicOut{name:room,event:Some(space::PublicEvent{kind:Some(space::PublicKind::Typing(space::Typing{typing,textures:local_textures.clone(),sender_name:Some(name.clone())}))})}));
                        }
                    }
                    Command::Say(text)=>outgoing.push(Out::Details(Details{say:Some(Say{text:text.chars().take(240).collect(),kind:0}),..Default::default()})),
                    Command::Emote(emote) if emote.len()<=64=>outgoing.push(Out::Emote(EmotePrompt{emote})),
                    Command::Outline(color)=>outgoing.push(Out::Details(Details{outline:color.map(|value|UInt32Value{value}),remove_outline:color.is_none().then_some(BoolValue{value:true}),..Default::default()})),
                    Command::Availability(availability) if matches!(availability,1|2|3|4|6|7|8|9|10|11|12|14)=>outgoing.push(Out::Details(Details{availability,..Default::default()})),
                    Command::ChatId(id) if id.starts_with('@') && id.len()<=512=>outgoing.push(Out::Details(Details{chat_id:Some(StringValue{value:id}),..Default::default()})),
                    Command::MediaState{room,mic,camera,screen}=>{
                        if let Some(id)=spaces.active(&room){
                            outgoing.push(Out::MediaState(space::UserChange{name:room,user:Some(space::User{id:id.to_owned(),microphone:mic,camera,screen,..Default::default()}),mask:Some(space::FieldMask{paths:vec!["microphoneState".into(),"cameraState".into(),"screenSharingState".into()]})}));
                        }
                    }
                    Command::MediaSignal{room,receiver,signal,screen}=>{
                        if spaces.active(&room).is_some() && signal.signal.len()<=256*1024{
                            let kind=if screen{space::PrivateKind::ScreenSignal(signal)}else{space::PrivateKind::WebRtcSignal(signal)};
                            outgoing.push(Out::Private(space::PrivateOut{name:room,receiver,event:Some(space::PrivateEvent{kind:Some(kind)})}));
                        }
                    }
                    Command::MediaRestart{room,user,connection}=>{
                        if spaces.active(&room).is_some(){
                            outgoing.push(Out::Back(space::BackOut{name:room,event:Some(space::BackEvent{restart:Some(space::MediaRestart{user_id:user,connection_id:connection}),microphone:None})}));
                        }
                    }
                    Command::MicrophonePublished{room,sid}=>{
                        if spaces.active(&room).is_some(){
                            outgoing.push(Out::Back(space::BackOut{name:room,event:Some(space::BackEvent{restart:None,microphone:Some(space::MicPublished{sid,language:"fr".into(),noise_suppression:"none".into()})})}));
                        }
                    }
                    Command::MatrixAreaEnter(room) if room.starts_with('!')&&room.len()<=1024&&matrix_queries.len()<32=>{
                        if !matrix_queries.values().any(|r|r==&room){
                            let id=next_matrix_query;next_matrix_query=if id>=1_499_999_999{1_000_000_001}else{id+1};
                            matrix_queries.insert(id,room.clone());outgoing.push(Out::Query(space::Query{id,kind:Some(space::QueryKind::MatrixEnter(space::Name{name:room}))}));
                        }
                    }
                    Command::MatrixAreaLeave(room)=>{
                        matrix_queries.retain(|_,r|r!=&room);
                        outgoing.push(Out::MatrixLeave(space::Name{name:room}));
                    }
                    Command::ScriptVariable{request,variable,player}=>{
                        if script_rate.elapsed()>=Duration::from_secs(1){script_rate=std::time::Instant::now();script_count=0;}
                        if script_count<20&&variable.name.len()<=256&&variable.value.len()<=32768{
                            script_count+=1;
                            if let Some(player)=player{outgoing.push(Out::Details(Details{variable:Some(player),..Default::default()}));}
                            else{outgoing.push(Out::Variable(variable));}
                            script_ack=Some((request,true));
                        }else{script_ack=Some((request,false));}
                    }
                    Command::ScriptEvent{request,event}=>{
                        if script_rate.elapsed()>=Duration::from_secs(1){script_rate=std::time::Instant::now();script_count=0;}
                        let expired=script_queries.iter().filter(|(_,(_,at))|at.elapsed()>Duration::from_secs(15)).map(|(id,(req,_))|(*id,*req)).collect::<Vec<_>>();
                        for (id,req) in expired{script_queries.remove(&id);notify(tx,ctx,Update::ScriptReply(req,false))?;}
                        if script_count<20&&event.encoded_len()<=65536&&event.name.len()<=256&&script_queries.len()<64{
                            script_count+=1;
                            let id=next_script_query;next_script_query=if id>=1_999_999_999{1_500_000_000}else{id+1};script_queries.insert(id,(request,std::time::Instant::now()));
                            outgoing.push(Out::Query(space::Query{id,kind:Some(space::QueryKind::ScriptEvent(event))}));
                        }else{script_ack=Some((request,false));}
                    }
                    Command::Edit(edit) if can_edit&&edit.encoded_len()<=(if edit.uploads_file(){crate::mapedit::UPLOAD_LIMIT+4096}else{128*1024})=>outgoing.push(Out::MapEdit(edit)),
                    Command::ScopedObject(change)=>{let edit=change.into_edit();if edit.encoded_len()<=128*1024&&matches!(edit.message.as_ref().and_then(|m|m.action.as_ref()),Some(crate::mapedit::Action::ObjectCreate(_)|crate::mapedit::Action::ObjectUpdate(_)|crate::mapedit::Action::ObjectDelete(_))){outgoing.push(Out::MapEdit(edit));}}
                    Command::PersonalDesk(change)=>{let edit=change.into_edit();if edit.encoded_len()<=128*1024{outgoing.push(Out::MapEdit(edit));}}
                    Command::EnterArea(request)=>outgoing.extend(spaces.request_with(request,0,"area")),
                    Command::EnterBroadcast{request,filter,global}=>outgoing.extend(spaces.request_with(request,filter,if global{"megaphone"}else{"speaker_zone"})),
                    Command::BroadcastState{room,speaker,attendees}=>{
                        if let Some(filter)=spaces.broadcast_filter(&room){if let Some(id)=spaces.active(&room){
                            let mut paths=vec!["megaphoneState".into()];if filter==2{paths.push("attendeesState".into());}
                            outgoing.push(Out::MediaState(space::UserChange{name:room,user:Some(space::User{id:id.to_owned(),megaphone:speaker,attendees,..Default::default()}),mask:Some(space::FieldMask{paths})}));
                        }}
                    }
                    Command::ExitArea(name)=>{early.discard(&name);meeting_queries.retain(|_,(r,_,_,_)|r!=&name);outgoing.extend(spaces.leave(&name));notify(tx,ctx,Update::SpaceClosed(name))?;}
                    _=>{}
                }
                for out in outgoing {sink.send(next_out(out)).await.map_err(|_|"Envoi interrompu.")?;}
                if let Some((request,ok))=script_ack{notify(tx,ctx,Update::ScriptReply(request,ok))?;}
                if let Some(echo)=echo{notify(tx,ctx,Update::SpaceEvent(echo))?;}
            }
            message = stream.next() => {
                let message = message.ok_or("Serveur déconnecté.")?.map_err(|_| "Transport interrompu.")?;
                match message {
                    Message::Binary(data) => {
                        if !wire_known{
                            // A nonce field uses varint wire type; raw server
                            // messages use length-delimited oneof fields.
                            legacy.set(data.first()!=Some(&0x08));
                            wire_known=true;
                        }
                        let payload=if legacy.get(){
                            decode_legacy(data.as_ref()).map_err(|_|"Trame Protobuf ancienne incompatible.")?
                        }else{
                            let frame=Inbound::decode(data.as_ref()).map_err(|_|"Trame Protobuf incompatible.")?;
                            if frame.nonce<=incoming{continue;}
                            incoming=frame.nonce;
                            frame.payload.and_then(|payload|payload.kind)
                        };
                        deadline = tokio::time::Instant::now() + if joined { Duration::from_secs(65) } else { Duration::from_secs(15) };
                        match payload {
                            Some(In::Connected(connected)) if !connected_received => {
                                connected_received=true;
                                can_edit=connected.can_edit;
                                admin_confirmed=connected.tags.iter().any(|tag|tag=="admin");
                                notify(tx,ctx,Update::AccessTags(connected.tags))?;
                                if let Some(mut changes)=connected.changes{changes.edits.truncate(10000);for edit in &mut changes.edits{edit.strip_upload();}notify(tx,ctx,Update::MapEdits(changes.edits))?;}
                                notify(tx,ctx,Update::JoinReady(connected.can_edit))?;
                            }
                            Some(In::Joined(mut user)) if local_join_requested||legacy.get() => {
                                if legacy.get(){
                                    admin_confirmed=user.legacy_tags.iter().any(|tag|tag=="admin");
                                    notify(tx,ctx,Update::AccessTags(std::mem::take(&mut user.legacy_tags)))?;
                                    if let Some(mut changes)=user.legacy_changes.take(){changes.edits.truncate(10000);for edit in &mut changes.edits{edit.strip_upload();}notify(tx,ctx,Update::MapEdits(changes.edits))?;}
                                }
                                joined = true;can_edit=user.can_edit;local_id=user.id;
                                local_textures=user.textures.clone();
                                notify(tx, ctx, Update::Joined(user))?;
                            }
                            Some(In::JoinSpace(request)) if joined=>{
                                if !ice_ready&&!ice_needed&&ice_attempts>=3{ice_attempts=0;}
                                for out in spaces.request(request){sink.send(next_out(out)).await.map_err(|_|"Join espace interrompu.")?;}
                            }
                            Some(In::LeaveSpace(space)) if joined=>{
                                early.discard(&space.name);
                                meeting_queries.retain(|_,(r,_,_,_)|r!=&space.name);
                                for out in spaces.leave(&space.name){sink.send(next_out(out)).await.map_err(|_|"Sortie espace interrompue.")?;}
                                notify(tx,ctx,Update::SpaceClosed(space.name))?;
                            }
                            Some(In::Answer(answer)) if joined=>{
                                if directory_query.as_ref().is_some_and(|(id,_,_,_)|*id==answer.id){
                                    let (_,request,_,query)=directory_query.take().unwrap();
                                    notify(tx,ctx,Update::Directory(request,query.answer(answer.kind)))?;continue;
                                }
                                if record_query.as_ref().is_some_and(|(id,_,_,_)|*id==answer.id){
                                    let (_,request,_,query)=record_query.take().unwrap();
                                    notify(tx,ctx,Update::Recording(request,query.answer(answer.kind)))?;continue;
                                }
                                if file_query.as_ref().is_some_and(|(id,_,_)|*id==answer.id){
                                    let (_,request,_)=file_query.take().unwrap();
                                    let token=match answer.kind{
                                        Some(space::AnswerKind::MapStorageJwt(value)) if !value.jwt.is_empty()&&value.jwt.len()<=16384=>Some(value.jwt),
                                        _=>None,
                                    };
                                    notify(tx,ctx,Update::FileToken(request,token))?;continue;
                                }
                                if let Some((room,request,_,_))=meeting_queries.remove(&answer.id){if spaces.active(&room).is_some(){notify(tx,ctx,Update::MeetingResult(room,request,matches!(answer.kind,Some(space::AnswerKind::Meeting(_)))))?;}continue;}
                                if answer.id==ICE_QUERY{
                                    if let Some(space::AnswerKind::Ice(servers))=answer.kind{ice_ready=true;ice_needed=false;notify(tx,ctx,Update::IceServers(servers))?;}
                                    continue;
                                }
                                if let Some((request,_))=script_queries.remove(&answer.id){notify(tx,ctx,Update::ScriptReply(request,matches!(answer.kind,Some(space::AnswerKind::ScriptEvent(_)))))?;continue;}
                                if let Some(room)=matrix_queries.remove(&answer.id){
                                    if matches!(answer.kind,Some(space::AnswerKind::MatrixEntered(_))){notify(tx,ctx,Update::MatrixAreaGranted(room))?;}
                                    else{notify(tx,ctx,Update::Notice("Accès au salon Matrix de la zone refusé.".into()))?;}
                                    continue;
                                }
                                let transition=spaces.answer(answer);
                                for out in transition.outgoing {sink.send(next_out(out)).await.map_err(|_|"Espace interrompu.")?;}
                                if let Some((name,id,kind))=transition.opened{
                                    notify(tx,ctx,Update::SpaceOpened(name.clone(),id,kind=="bubble"))?;
                                    for event in early.take(&name){if let Some(update)=space_update(event){
                                        if needs_ice(&update)&&!ice_ready&&!ice_needed&&ice_attempts<3{ice_needed=true;next_ice=tokio::time::Instant::now();}
                                        notify(tx,ctx,update)?;
                                    }}
                                }
                                if let Some(name)=transition.closed{early.discard(&name);notify(tx,ctx,Update::SpaceClosed(name))?;}
                                if let Some(error)=transition.error{notify(tx,ctx,Update::Notice(error))?;}
                            }
                            Some(In::FollowRequest(msg)) if joined=>notify(tx,ctx,Update::FollowRequest(msg))?,
                            Some(In::FollowConfirm(msg)) if joined=>notify(tx,ctx,Update::FollowConfirm(msg))?,
                            Some(In::FollowAbort(msg)) if joined=>notify(tx,ctx,Update::FollowAbort(msg))?,
                            Some(In::MeetingRequestReceived(msg)) if joined=>notify(tx,ctx,Update::MeetingInvite(msg))?,
                            Some(In::MeetingResponseReceived(mut msg)) if joined=>{msg.responder_name=short_message(&msg.responder_name,80);notify(tx,ctx,Update::MeetingInviteResponse(msg))?;}
                            Some(In::MeetingLimit(_)) if joined=>notify(tx,ctx,Update::MeetingInviteLimit)?,
                            Some(In::MeetingClosed(_)) if joined=>notify(tx,ctx,Update::MeetingInviteClosed)?,
                            Some(In::Announcement(mut msg))=>{
                                msg.text=short_message(&msg.text,2048);
                                msg.sender=short_message(&msg.sender,120);
                                if msg.join_url.len()>2048{msg.join_url.clear();}
                                if !msg.text.is_empty(){notify(tx,ctx,Update::Announcement(msg))?;}
                            }
                            Some(In::Ban(msg))=>return Err(format!("Exclusion du salon : {}",short_message(&msg.text,500))),
                            Some(In::CapacityWarning(_))=>notify(tx,ctx,Update::Notice("La capacité du monde est presque atteinte.".into()))?,
                            Some(In::MoveTo(msg)) if joined=>{if let Some(position)=msg.position{notify(tx,ctx,Update::MoveTo(position))?;}}
                            Some(In::Teleport(msg)) if joined=>notify(tx,ctx,Update::Teleport(msg.map))?,
                            Some(In::Batch(batch)) => {
                                for event in batch.events.into_iter().filter_map(|s| s.event) {
                                    if let Some(name)=space_event_name(&event).map(str::to_owned){
                                        if spaces.active(&name).is_some(){
                                            if let Some(update)=space_update(event){
                                                if needs_ice(&update)&&!ice_ready&&!ice_needed&&ice_attempts<3{ice_needed=true;next_ice=tokio::time::Instant::now();}
                                                notify(tx,ctx,update)?;
                                            }
                                        }else if spaces.joining(&name){early.push(name,event);}
                                        continue;
                                    }
                                    match event {
                                        Event::Duplicate(_)=>notify(tx,ctx,Update::DuplicateSession)?,
                                        Event::Ping(_) => {
                                            sink.send(next_out(Out::Pong(Empty {}))).await.map_err(|_| "Envoi pong impossible.")?;
                                        }
                                        Event::Entity(event) if joined&&event.id.len()<=512&&event.event.as_ref().and_then(|e|e.sound.as_ref()).is_some_and(|s|s.url.len()<=2048)=>notify(tx,ctx,Update::EntitySound(event))?,
                                        Event::GroupUpdate(group) if joined=>notify(tx,ctx,Update::Group(group))?,
                                        Event::GroupMembers(group) if joined=>notify(tx,ctx,Update::GroupMembers(group))?,
                                        Event::GroupDelete(group) if joined=>notify(tx,ctx,Update::GroupGone(group.id))?,
                                        Event::Enter(peer) if joined => notify(tx, ctx, Update::Enter(peer))?,
                                        Event::Position(peer) if joined => notify(tx, ctx, Update::Move(peer))?,
                                        Event::Leave(peer) if joined => notify(tx, ctx, Update::Leave(peer.id))?,
                                        Event::Details(details) if joined=>notify(tx,ctx,Update::Details(details))?,
                                        Event::Variable(value) if joined=>notify(tx,ctx,Update::Variable(value))?,
                                        Event::ScriptEvent(event) if joined=>notify(tx,ctx,Update::ScriptEvent(event))?,
                                        Event::MapEdit(mut edit) if joined=>{edit.strip_upload();notify(tx,ctx,Update::MapEdit(edit))?;},
                                        Event::AreaVariable(v) if joined=>notify(tx,ctx,Update::AreaVariable(v))?,
                                        Event::Emote(emote) if joined=>notify(tx,ctx,Update::Emote(emote))?,
                                        Event::SpaceDestroyed(space)=>{early.discard(&space.name);meeting_queries.retain(|_,(r,_,_,_)|r!=&space.name);spaces.destroy(&space.name);notify(tx,ctx,Update::SpaceClosed(space.name))?;}
                                        _ => {}
                                    }
                                }
                            }
                            Some(In::Expired(_)) => return Err("Identité expirée.".into()),
                            Some(In::InvalidAvatar(_)) => return Err("Avatar refusé.".into()),
                            Some(In::InvalidCompanion(_)) => return Err("Compagnon refusé.".into()),
                            Some(In::Rejected(screen))=>{
                                let code=screen.code.map(|v|v.value).filter(|v|!v.is_empty()&&v.len()<=64&&v.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-'));
                                return Err(code.map(|v|format!("Salon refusé par le serveur ({v}).")).unwrap_or_else(||"Salon refusé par le serveur.".into()));
                            }
                            Some(In::Duplicate(_))=>notify(tx,ctx,Update::DuplicateSession)?,
                            Some(In::Error(error)) if joined=>notify(tx,ctx,Update::Notice(short_message(&error.message,300)))?,
                            Some(In::Error(_) | In::Closed(_)) => return Err("Session refusée ou interrompue par le serveur.".into()),
                            _ => {}
                        }
                    }
                    Message::Ping(data) => { sink.send(Message::Pong(data)).await.map_err(|_| "Connexion interrompue.")?; }
                    Message::Close(frame) => {
                        let code=frame.map(|f|u16::from(f.code));
                        return if matches!(code,Some(1001|1006|1011|1012|1013|1014)){Err("Serveur momentanément indisponible.".into())}else{Ok(())};
                    },
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avatar_catalogue_validates_layer_ids_and_order() {
        let parts=serde_json::from_str(r#"{
            "body":{"required":true,"collections":[{"textures":[{"id":"body-a"},{"id":"body-b"}]}]},
            "eyes":{"required":true,"collections":[{"textures":[{"id":"eyes-a"}]}]},
            "hat":{"collections":[{"textures":[{"id":"hat-a"}]}]},
            "woka":{"collections":[{"textures":[{"id":"full-a"}]}]}
        }"#).unwrap();
        let catalogue=Catalogue {parts,identity:crate::auth::Identity{token:String::new(),room:String::new(),pusher:String::new()}};
        assert_eq!(catalogue.selected_ids(&catalogue.default_selection()).unwrap(),vec!["full-a"]);
        let selected=BTreeMap::from([("body".into(),"body-b".into()),("hat".into(),"hat-a".into()),("eyes".into(),"invalid".into())]);
        assert_eq!(catalogue.selected_ids(&selected).unwrap(),vec!["body-b","eyes-a","hat-a"]);
        let saved=vec!["body-b".to_owned(),"eyes-a".to_owned(),"hat-a".to_owned()];
        assert_eq!(catalogue.selected_ids(&catalogue.selection_from_ids(&saved).unwrap()).unwrap(),saved);
        assert!(catalogue.selection_from_ids(&["body-b".into()]).is_none());
        assert!(catalogue.selection_from_ids(&["private-full".into()]).is_none());
        assert!(catalogue.selection_from_ids(&["full-a".into(),"body-b".into()]).is_none());
    }

    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    #[tokio::test(flavor = "current_thread")]
    async fn local_websocket_fixture_joins_moves_and_closes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (pong_tx, pong_rx) = tokio::sync::oneshot::channel();
        let (viewport_tx, viewport_rx) = tokio::sync::oneshot::channel();
        let larger=View{left:0,top:0,right:768,bottom:512};
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_hdr_async(tcp, |request: &Request, mut response: Response| {
                assert_eq!(request.headers()[header::SEC_WEBSOCKET_PROTOCOL], "fixture-token");
                response.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_static("fixture-token"));
                Ok(response)
            }).await.unwrap();
            // Room-connected and room-joined are independently specified byte fixtures.
            socket.send(Message::Binary(vec![8, 1, 18, 2, 26, 0].into())).await.unwrap();
            let join = socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(Outbound::decode(join.as_ref()).unwrap().payload.unwrap().kind, Some(Out::Join(_))));
            // The same-account warning is informational, even before Joined.
            socket.send(Message::Binary(vec![8, 2, 18, 3, 202, 2, 0].into())).await.unwrap();
            socket.send(Message::Binary(vec![8, 3, 18, 4, 34, 2, 32, 13].into())).await.unwrap();
            // The batched form (tag 27) is informational as well; Pong must follow.
            socket.send(Message::Binary(vec![8, 4, 18, 11, 10, 9, 18, 3, 218, 1, 0, 18, 2, 90, 0].into())).await.unwrap();
            let pong = socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(Outbound::decode(pong.as_ref()).unwrap().payload.unwrap().kind, Some(Out::Pong(_))));
            pong_tx.send(()).unwrap();
            let viewport=socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(Outbound::decode(viewport.as_ref()).unwrap().payload.unwrap().kind, Some(Out::Viewport(v)) if v==larger));
            viewport_tx.send(()).unwrap();
            let query=socket.next().await.unwrap().unwrap().into_data();
            let Some(Out::Query(query))=Outbound::decode(query.as_ref()).unwrap().payload.unwrap().kind else{panic!("missing document query")};
            assert!(matches!(query.kind,Some(space::QueryKind::MapStorageJwt(_))));
            let reply=Inbound{nonce:5,payload:Some(Server{kind:Some(In::Answer(space::Answer{id:query.id,kind:Some(space::AnswerKind::MapStorageJwt(space::StorageJwt{jwt:"fixture-document-token".into()}))}))})};
            socket.send(Message::Binary(reply.encode_to_vec().into())).await.unwrap();
            let moved = socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(Outbound::decode(moved.as_ref()).unwrap().payload.unwrap().kind, Some(Out::Move(m)) if m.viewport==Some(larger)));
            socket.send(Message::Close(None)).await.unwrap();
        });
        let (tx, inbox) = mpsc::sync_channel(256);
        let initial = Position { x: 16, y: 16, direction: 2, moving: false };
        let (move_tx, move_rx) = watch::channel(initial);
        let (view_tx,view_rx)=watch::channel(View{left:0,top:0,right:100,bottom:100});
        let (_stop_tx, stop_rx) = watch::channel(false);
        let (commands, cmd_rx)=tokio::sync::mpsc::channel(64);
        let ctx = egui::Context::default();
        let session = async {
            run(Connection { url: url::Url::parse(&format!("ws://{address}")).unwrap(), token: "fixture-token".into() },
                "fixture".into(), initial, View { left: 0, top: 0, right: 100, bottom: 100 }, move_rx, view_rx, stop_rx, cmd_rx, &tx, &ctx).await
        };
        let movement = async {
            let mut duplicate=0;
            loop {
                match inbox.try_recv() {
                    Ok(Update::JoinReady(_))=>commands.send(Command::ReadyJoin(Some(initial))).await.unwrap(),
                    Ok(Update::DuplicateSession)=>duplicate+=1,
                    Ok(Update::Joined(Joined { id: 13, .. })) => {assert_eq!(duplicate,1);break;},
                    Ok(_) | Err(mpsc::TryRecvError::Empty) => tokio::time::sleep(Duration::from_millis(5)).await,
                    Err(mpsc::TryRecvError::Disconnected) => panic!("missing join"),
                }
            }
            pong_rx.await.unwrap();
            view_tx.send_replace(larger);
            viewport_rx.await.unwrap();
            commands.send(Command::FileToken(74)).await.unwrap();
            loop{
                match inbox.try_recv(){
                    Ok(Update::DuplicateSession)=>duplicate+=1,
                    Ok(Update::FileToken(74,Some(token)))=>{assert_eq!(duplicate,2);assert_eq!(token,"fixture-document-token");break;},
                    Ok(Update::FileToken(..))=>panic!("invalid document response"),
                    Ok(_)|Err(mpsc::TryRecvError::Empty)=>tokio::time::sleep(Duration::from_millis(5)).await,
                    Err(mpsc::TryRecvError::Disconnected)=>panic!("missing document response"),
                }
            }
            move_tx.send_replace(Position { x: 48, ..initial });
        };
        tokio::time::timeout(Duration::from_secs(8), async {
            let (result, _, server_result) = tokio::join!(session, movement, server);
            result.unwrap();
            server_result.unwrap();
        }).await.unwrap();
    }
    #[tokio::test(flavor="current_thread")]
    async fn space_chat_roundtrip_with_join_and_leave(){
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address=listener.local_addr().unwrap();
        let server=tokio::spawn(async move{
            let (tcp,_)=listener.accept().await.unwrap();
            let mut socket=tokio_tungstenite::accept_hdr_async(tcp,|_:&Request,mut resp:Response|{
                resp.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL,HeaderValue::from_static("fixture-token"));Ok(resp)
            }).await.unwrap();
            async fn recv(socket:&mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>)->Out{
                let data=socket.next().await.unwrap().unwrap().into_data();
                Outbound::decode(data.as_ref()).unwrap().payload.unwrap().kind.unwrap()
            }
            async fn send(socket:&mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,nonce:u32,kind:In){
                socket.send(Message::Binary(Inbound{nonce,payload:Some(Server{kind:Some(kind)})}.encode_to_vec().into())).await.unwrap();
            }
            send(&mut socket,1,In::Connected(crate::mapedit::Connected::default())).await;
            assert!(matches!(recv(&mut socket).await,Out::Join(_)));
            send(&mut socket,2,In::Joined(Joined{id:7,textures:vec![],can_edit:false,..Default::default()})).await;
            send(&mut socket,3,In::JoinSpace(space::Request{name:"bubble".into(),properties:vec!["name".into()]})).await;
            let Out::Query(query)=recv(&mut socket).await else{panic!("missing space query")};
            assert!(matches!(query.kind,Some(space::QueryKind::Join(space::Join{ref name,filter:0,..})) if name=="bubble"));
            // The pusher can send private roster sync and SDP setup before its query answer.
            let user=space::User{id:"peer".into(),name:"Alice".into(),..Default::default()};
            let roster=space::PrivateIn{name:"bubble".into(),receiver:"me".into(),sender:Some(user.clone()),
                event:Some(space::PrivateEvent{kind:Some(space::PrivateKind::RosterAdd(space::UserChange{name:"world.bubble".into(),user:Some(user.clone()),mask:None}))})};
            let start=space::PrivateIn{name:"bubble".into(),receiver:"me".into(),sender:Some(user),
                event:Some(space::PrivateEvent{kind:Some(space::PrivateKind::WebRtcStart(space::WebRtcStart{user_id:"peer".into(),initiator:false,connection_id:"call-1".into()}))})};
            send(&mut socket,4,In::Batch(Batch{events:vec![Sub{event:Some(Event::Private(roster))},Sub{event:Some(Event::Private(start))}]})).await;
            send(&mut socket,5,In::Answer(space::Answer{id:query.id,kind:Some(space::AnswerKind::Join(space::Joined{self_id:"me".into()}))})).await;
            assert!(matches!(recv(&mut socket).await,Out::AddFilter(_)));
            assert!(matches!(recv(&mut socket).await,Out::Query(space::Query{kind:Some(space::QueryKind::Meeting(_)),..})));
            send(&mut socket,6,In::Batch(Batch{events:vec![Sub{event:Some(Event::SpaceUsers(space::Users{name:"bubble".into(),users:vec![space::User{id:"peer".into(),name:"Alice".into(),..Default::default()}]}))}]})).await;
            let mut saw_chat=false;let mut saw_ice=false;
            while !saw_chat||!saw_ice{match recv(&mut socket).await{
                Out::Public(public)=>{assert_eq!(public.name,"bubble");assert!(matches!(public.event.unwrap().kind,Some(space::PublicKind::Chat(chat)) if chat.text=="Bonjour"));saw_chat=true;}
                Out::Query(query) if matches!(query.kind,Some(space::QueryKind::Ice(_)))=>{
                    assert_eq!(query.id,ICE_QUERY);saw_ice=true;
                    send(&mut socket,7,In::Answer(space::Answer{id:query.id,kind:Some(space::AnswerKind::Ice(space::IceServers::default()))})).await;
                }
                _=>panic!("unexpected command"),
            }}
            send(&mut socket,8,In::Batch(Batch{events:vec![Sub{event:Some(Event::Public(space::PublicIn{name:"bubble".into(),sender:"peer".into(),event:Some(space::PublicEvent{kind:Some(space::PublicKind::Chat(space::Chat{text:"Salut".into(),id:Some("reply".into()),..Default::default()}))})}))}]})).await;
            send(&mut socket,9,In::LeaveSpace(space::Name{name:"bubble".into()})).await;
            assert!(matches!(recv(&mut socket).await,Out::RemoveFilter(_)));
            let Out::Query(query)=recv(&mut socket).await else{panic!("missing leave")};
            assert!(matches!(query.kind,Some(space::QueryKind::Leave(_))));
            send(&mut socket,10,In::Answer(space::Answer{id:query.id,kind:Some(space::AnswerKind::Leave(Empty{}))})).await;
            socket.send(Message::Close(None)).await.unwrap();
        });
        let (tx,inbox)=mpsc::sync_channel(256);
        let initial=Position{x:16,y:16,direction:2,moving:false};
        let (_moves,positions)=watch::channel(initial);
        let (_views,view_rx)=watch::channel(View{left:0,top:0,right:100,bottom:100});
        let (_stop,cancel)=watch::channel(false);
        let (cmd,commands)=tokio::sync::mpsc::channel(64);
        let ctx=egui::Context::default();
        let session=run(Connection{url:url::Url::parse(&format!("ws://{address}")).unwrap(),token:"fixture-token".into()},"Moi".into(),initial,View{left:0,top:0,right:100,bottom:100},positions,view_rx,cancel,commands,&tx,&ctx);
        let ui=async{
            let mut received=false;let mut opened=false;let mut roster=false;let mut start=false;let mut ice=false;
            loop{
                match inbox.try_recv(){
                    Ok(Update::JoinReady(_))=>cmd.send(Command::ReadyJoin(Some(initial))).await.unwrap(),
                    Ok(Update::SpaceOpened(name,id,bubble))=>{assert_eq!(id,"me");assert!(bubble);opened=true;cmd.send(Command::Chat{room:name,text:"Bonjour".into(),quote:None}).await.unwrap();}
                    Ok(Update::SpaceUser(user))=>{assert!(opened);assert_eq!(user.name,"bubble");assert_eq!(user.user.unwrap().id,"peer");roster=true;}
                    Ok(Update::SpacePrivate(event))=>{assert!(opened&&roster);assert!(matches!(event.event.unwrap().kind,Some(space::PrivateKind::WebRtcStart(_))));start=true;}
                    Ok(Update::IceServers(_))=>{ice=true;}
                    Ok(Update::SpaceEvent(event)) if event.sender=="peer"=>{assert!(matches!(event.event.unwrap().kind,Some(space::PublicKind::Chat(chat)) if chat.text=="Salut"));received=true;}
                    Ok(Update::SpaceClosed(name)) if name=="bubble"=>{assert!(received&&roster&&start&&ice);break;}
                    Ok(_)|Err(mpsc::TryRecvError::Empty)=>tokio::time::sleep(Duration::from_millis(5)).await,
                    Err(mpsc::TryRecvError::Disconnected)=>panic!("missing space close"),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(8),async{
            let (session,_,server)=tokio::join!(session,ui,server);session.unwrap();server.unwrap();
        }).await.unwrap();
    }

}
