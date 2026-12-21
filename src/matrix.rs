//! Native Matrix client. The official SDK processes sync and encrypted events;
//! authentication is an existing desktop SSO login token, never a password.
use crate::auth::MatrixLogin;
use eframe::egui;
use matrix_sdk::{Client, Room, RoomState, config::SyncSettings, room::MessagesOptions,
    ruma::{RoomId, UserId, events::room::message::{MessageType, OriginalSyncRoomMessageEvent, RoomMessageEventContent}}};
use std::{collections::{BTreeMap,VecDeque},time::Duration};

#[derive(Clone,PartialEq,Eq)]
pub struct RoomInfo{pub id:String,pub name:String,pub invited:bool}
#[derive(Clone)]
pub struct Line{pub id:String,pub sender:String,pub text:String,pub timestamp:u64}
enum Update{
    LoggedIn(String),Rooms(Vec<RoomInfo>),Message(String,Line),
    History(String,Vec<Line>,Option<String>),Select(String),Error(String),
}
enum Command{Send(String,String),History(String,Option<String>),Join(String),Leave(String),Direct(String),Area(String,bool)}
struct Worker{
    send:tokio::sync::mpsc::Sender<Command>,
    recv:tokio::sync::mpsc::Receiver<Update>,
    stop:tokio::sync::watch::Sender<bool>,
}
impl Drop for Worker{fn drop(&mut self){self.stop.send_replace(true);}}
fn notify(tx:&tokio::sync::mpsc::Sender<Update>,ctx:&egui::Context,update:Update){
    // UI buffers are bounded; histories can be recovered via explicit pagination.
    if tx.try_send(update).is_ok(){ctx.request_repaint();}
}
impl Worker{
    fn start(login:MatrixLogin,ctx:egui::Context)->Self{
        let (send,commands)=tokio::sync::mpsc::channel(32);
        let (tx,recv)=tokio::sync::mpsc::channel(512);
        let (stop,cancel)=tokio::sync::watch::channel(false);
        std::thread::spawn(move||{
            let result=tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|_|"Impossible d'initialiser Matrix.".to_owned())
                .and_then(|rt|rt.block_on(run(login,commands,cancel,tx.clone(),ctx.clone())));
            if let Err(error)=result{notify(&tx,&ctx,Update::Error(error));}
        });
        Self{send,recv,stop}
    }
}
async fn run(login:MatrixLogin,mut commands:tokio::sync::mpsc::Receiver<Command>,
    mut cancel:tokio::sync::watch::Receiver<bool>,tx:tokio::sync::mpsc::Sender<Update>,ctx:egui::Context)->Result<(),String>{
    let client=Client::builder().homeserver_url(login.server.clone()).build().await
        .map_err(|_|"Connexion au serveur Matrix impossible.")?;
    // One-use login tokens must never be replayed automatically.
    client.matrix_auth().login_token(&login.token).initial_device_display_name("WA Native").await
        .map_err(|_|"Connexion Matrix refusée ou expirée.")?;
    let user=client.user_id().ok_or("Identité Matrix absente.")?.to_string();
    if let Some(expected)=login.expected_user.filter(|s|!s.is_empty()){
        if expected!=user{
            let _=client.logout().await;
            return Err("Le compte Matrix ne correspond pas au compte déclaré.".into());
        }
    }
    notify(&tx,&ctx,Update::LoggedIn(user));
    let event_tx=tx.clone();let event_ctx=ctx.clone();
    client.add_event_handler(move |event:OriginalSyncRoomMessageEvent,room:Room|{
        let tx=event_tx.clone();let ctx=event_ctx.clone();
        async move{
            if room.state()!=RoomState::Joined{return;}
            let text=match event.content.msgtype{
                MessageType::Text(text)=>text.body,
                MessageType::Notice(text)=>text.body,
                MessageType::Emote(text)=>text.body,
                _=>return,
            };
            notify(&tx,&ctx,Update::Message(room.room_id().to_string(),Line{id:event.event_id.to_string(),sender:event.sender.to_string(),
                text:text.chars().take(4000).collect(),timestamp:event.origin_server_ts.0.into()}));
        }
    });
    let sync_client=client.clone();let sync_tx=tx.clone();let sync_ctx=ctx.clone();
    let sync=tokio::spawn(async move{
        let mut token:Option<String>=None;
        let mut old_rooms=Vec::new();
        let mut errors=0u32;
        loop{
            let settings=SyncSettings::new().timeout(Duration::from_secs(20));
            let settings=if let Some(token)=token.clone(){settings.token(token)}else{settings};
            match sync_client.sync_once(settings).await{
                Ok(response)=>{
                    token=Some(response.next_batch);errors=0;
                    let rooms=room_list(&sync_client);
                    if old_rooms!=rooms{old_rooms=rooms.clone();notify(&sync_tx,&sync_ctx,Update::Rooms(rooms));}
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                Err(_)=>{
                    errors=errors.saturating_add(1);
                    if errors==1{notify(&sync_tx,&sync_ctx,Update::Error("Synchronisation Matrix interrompue ; reconnexion…".into()));}
                    tokio::time::sleep(Duration::from_secs(2u64.pow(errors.min(5)))).await;
                }
            }
        }
    });
    loop{
        tokio::select!{
            _=cancel.changed()=>break,
            command=commands.recv()=>{
                let Some(command)=command else{break;};
                if let Err(error)=handle(&client,command,&tx,&ctx).await{notify(&tx,&ctx,Update::Error(error));}
            }
        }
    }
    sync.abort();
    // In-memory device only: revoke its access token when the UI is explicitly closed.
    let _=tokio::time::timeout(Duration::from_secs(5),client.logout()).await;
    Ok(())
}
fn room_list(client:&Client)->Vec<RoomInfo>{
    let mut rooms:Vec<_>=client.rooms().into_iter().filter(|room|matches!(room.state(),RoomState::Joined|RoomState::Invited)&&!room.is_space())
        .take(500).map(|room|{
            let id=room.room_id().to_string();
            let name=room.name().or_else(||room.canonical_alias().map(|a|a.to_string())).unwrap_or_else(||id.clone());
            RoomInfo{id,name:name.chars().take(100).collect(),invited:room.state()==RoomState::Invited}
        }).collect();
    rooms.sort_by(|a,b|a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));rooms
}
fn find(client:&Client,id:&str)->Result<Room,String>{
    let id=RoomId::parse(id).map_err(|_|"Salon Matrix invalide.")?;
    client.get_room(&id).ok_or_else(||"Salon Matrix inconnu.".into())
}
async fn handle(client:&Client,command:Command,tx:&tokio::sync::mpsc::Sender<Update>,ctx:&egui::Context)->Result<(),String>{
    match command{
        Command::Send(id,text)=>{
            let room=find(client,&id)?;
            if room.state()!=RoomState::Joined{return Err("Rejoins d'abord ce salon.".into());}
            if text.trim().is_empty() || text.len()>16384{return Err("Message vide ou trop long.".into());}
            // SDK checks encryption state and encrypts before sending when required.
            room.send(RoomMessageEventContent::text_plain(text)).await.map_err(|_|"Message non envoyé.".to_owned())?;
        }
        Command::Direct(user)=>{
            let user=UserId::parse(user).map_err(|_|"Identifiant Matrix invalide.")?;
            let room=if let Some(existing)=client.get_dm_room(&user){existing}else{
                client.create_dm(&user).await.map_err(|_|"Impossible de créer la conversation privée.")?
            };
            notify(tx,ctx,Update::Rooms(room_list(client)));
            notify(tx,ctx,Update::Select(room.room_id().to_string()));
        }
        Command::Area(id,open)=>{
            let target=RoomId::parse(id.as_str()).map_err(|_|"Salon Matrix invalide.")?;
            let room=if let Some(room)=client.get_room(&target){
                if room.state()==RoomState::Joined{room}else{client.join_room_by_id(&target).await.map_err(|_|"Salon de zone non rejoint.")?}
            }else{client.join_room_by_id(&target).await.map_err(|_|"Salon de zone non rejoint.")?};
            notify(tx,ctx,Update::Rooms(room_list(client)));
            if open{notify(tx,ctx,Update::Select(room.room_id().to_string()));}
        }
        Command::Join(id)=>{find(client,&id)?.join().await.map_err(|_|"Invitation refusée par le serveur.")?;}
        Command::Leave(id)=>{find(client,&id)?.leave().await.map_err(|_|"Impossible de quitter le salon.")?;}
        Command::History(id,from)=>{
            let room=find(client,&id)?;
            if room.state()!=RoomState::Joined{return Err("Salon non rejoint.".into());}
            let mut options=MessagesOptions::backward();
            options.from=from;
            options.limit=matrix_sdk::ruma::uint!(40);
            let result=room.messages(options).await.map_err(|_|"Historique indisponible.")?;
            let mut lines=Vec::new();
            for event in result.chunk{
                // SDK exposes a decrypted event when its keys are available; ciphertext is never rendered as text.
                if let Ok(value)=serde_json::from_str::<serde_json::Value>(event.raw().json().get()){
                    if let Some(line)=parse_line(&value){lines.push(line);}
                }
            }
            notify(tx,ctx,Update::History(id,lines,result.end));
        }
    }
    Ok(())
}
fn parse_line(v:&serde_json::Value)->Option<Line>{
    let kind=v.get("type")?.as_str()?;
    let id=v.get("event_id")?.as_str()?.to_owned();
    let sender=v.get("sender")?.as_str()?.chars().take(200).collect();
    let timestamp=v.get("origin_server_ts").and_then(|v|v.as_u64()).unwrap_or_default();
    let text=match kind{
        "m.room.message"=>v.get("content")?.get("body")?.as_str()?.chars().take(4000).collect(),
        "m.room.encrypted"=>"[Message chiffré : clé de cette session indisponible]".into(),
        _=>return None,
    };
    Some(Line{id,sender,text,timestamp})
}

#[derive(Default)]
pub struct MatrixUi{
    worker:Option<Worker>,
    pub user:Option<String>,
    rooms:Vec<RoomInfo>,
    selected:Option<String>,
    messages:BTreeMap<String,VecDeque<Line>>,
    pagination:BTreeMap<String,Option<String>>,
    draft:String,
    recipient:String,
    status:String,
    pub visible:bool,
    pending_history:bool,
}
impl MatrixUi{
    pub fn start(&mut self,login:MatrixLogin,ctx:egui::Context){
        self.clear();self.status="Connexion Matrix…".into();self.worker=Some(Worker::start(login,ctx));
    }
    pub fn clear(&mut self){*self=Self::default();}
    pub fn connected(&self)->bool{self.worker.is_some()}
    pub fn note(&mut self,note:String){self.status=note;}
    pub fn poll(&mut self){
        let mut updates=Vec::new();
        if let Some(worker)=&mut self.worker{for _ in 0..256{match worker.recv.try_recv(){Ok(update)=>updates.push(update),Err(_)=>break}}}
        for update in updates{
            match update{
                Update::LoggedIn(user)=>{self.user=Some(user);self.status="Matrix connecté".into();}
                Update::Rooms(rooms)=>{
                    self.messages.retain(|id,_|rooms.iter().any(|r|&r.id==id));
                    self.rooms=rooms;
                    if self.selected.as_ref().is_none_or(|id|!self.rooms.iter().any(|r|&r.id==id)){
                        self.selected=self.rooms.first().map(|r|r.id.clone());
                    }
                }
                Update::Message(id,line)=>self.insert(id,line),
                Update::History(id,lines,next)=>{
                    self.pending_history=false;
                    self.pagination.insert(id.clone(),next);
                    for line in lines{self.insert_history(id.clone(),line);}
                    if let Some(messages)=self.messages.get_mut(&id){
                        messages.make_contiguous().sort_by(|a,b|a.timestamp.cmp(&b.timestamp).then(a.id.cmp(&b.id)));
                        while messages.len()>100{messages.pop_back();}
                    }
                }
                Update::Select(id)=>{self.selected=Some(id);self.visible=true;}
                Update::Error(error)=>{self.status=error;self.pending_history=false;}
            }
        }
    }
    fn room_buffer(&mut self,id:String)->&mut VecDeque<Line>{
        if !self.messages.contains_key(&id) && self.messages.len()>=40{
            if let Some(evict)=self.messages.keys().find(|key|self.selected.as_ref()!=Some(*key)).cloned(){
                self.messages.remove(&evict);self.pagination.remove(&evict);
            }
        }
        self.messages.entry(id).or_default()
    }
    fn insert_history(&mut self,id:String,line:Line){
        let room=self.room_buffer(id);
        if let Some(old)=room.iter_mut().find(|m|m.id==line.id){*old=line;return;}
        room.push_back(line);
    }
    fn insert(&mut self,id:String,line:Line){
        let room=self.room_buffer(id);
        if let Some(old)=room.iter_mut().find(|m|m.id==line.id){*old=line;return;}
        room.push_back(line);
        room.make_contiguous().sort_by(|a,b|a.timestamp.cmp(&b.timestamp).then(a.id.cmp(&b.id)));
        // A bounded 40-room working set, including history, and only plain text in the UI cache.
        while room.len()>100{room.pop_front();}
    }
    fn send(&mut self,command:Command)->bool{
        if let Some(worker)=&self.worker{
            if worker.send.try_send(command).is_ok(){return true;}
        }
        self.status="Commande Matrix non envoyée.".into();false
    }
    pub fn area(&mut self,id:String,open:bool){self.send(Command::Area(id,open));}
    pub fn hide_area(&mut self,id:&str){if self.selected.as_deref()==Some(id){self.visible=false;self.selected=None;}self.send(Command::Leave(id.to_owned()));}
    pub fn direct(&mut self,user:String){if self.send(Command::Direct(user)){self.visible=true;}}
    pub fn panel(&mut self,ctx:&egui::Context){
        if !self.visible{return;}
        egui::SidePanel::right("matrix_chat").default_width(345.).min_width(230.).resizable(true).show(ctx,|ui|{
            ui.horizontal(|ui|{ui.heading("Messagerie");if ui.button("Fermer").clicked(){self.visible=false;}});
            ui.small(&self.status);
            if self.user.is_none(){return;}
            ui.horizontal(|ui|{
                ui.add(egui::TextEdit::singleline(&mut self.recipient).hint_text("@utilisateur:serveur").desired_width(200.));
                if ui.add_enabled(!self.recipient.trim().is_empty(),egui::Button::new("Message privé")).clicked(){
                    let user=self.recipient.trim().to_owned();self.direct(user);
                }
            });
            let old=self.selected.clone();
            egui::ComboBox::from_id_salt("matrix_rooms").selected_text(self.selected.as_ref().and_then(|id|self.rooms.iter().find(|r|&r.id==id)).map(|r|r.name.as_str()).unwrap_or("Mes salons"))
                .width(ui.available_width()).show_ui(ui,|ui|{
                    for room in &self.rooms{
                        ui.selectable_value(&mut self.selected,Some(room.id.clone()),if room.invited{format!("Invitation : {}",room.name)}else{room.name.clone()});
                    }
                });
            if old!=self.selected{self.draft.clear();}
            let Some(id)=self.selected.clone() else{return};
            let invited=self.rooms.iter().find(|r|r.id==id).is_some_and(|r|r.invited);
            if invited{
                ui.horizontal(|ui|{
                    if ui.button("Accepter").clicked(){self.send(Command::Join(id.clone()));}
                    if ui.button("Refuser").clicked(){self.send(Command::Leave(id.clone()));}
                });
                return;
            }
            if (ui.button("Messages récents").clicked() || (!self.pagination.contains_key(&id)&&!self.messages.contains_key(&id))) && !self.pending_history{
                self.messages.remove(&id);self.pagination.insert(id.clone(),None);
                self.pending_history=self.send(Command::History(id.clone(),None));
            }
            if ui.add_enabled(!self.pending_history && self.pagination.get(&id).is_none_or(|token|token.is_some()),egui::Button::new("Messages précédents")).clicked(){
                let from=self.pagination.get(&id).cloned().flatten();
                self.pending_history=self.send(Command::History(id.clone(),from));
            }
            let height=(ui.available_height()-84.).max(60.);
            egui::ScrollArea::vertical().stick_to_bottom(true).max_height(height).show(ui,|ui|{
                if let Some(messages)=self.messages.get(&id){
                    for line in messages{ui.strong(&line.sender);ui.label(&line.text);ui.add_space(6.);}
                }
            });
            let response=ui.add(egui::TextEdit::singleline(&mut self.draft).hint_text("Message…").char_limit(4000).desired_width(f32::INFINITY));
            let enter=response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter));
            if (enter||ui.add_enabled(!self.draft.trim().is_empty(),egui::Button::new("Envoyer")).clicked())&&!self.draft.trim().is_empty(){
                if self.send(Command::Send(id,self.draft.trim().to_owned())){self.draft.clear();response.request_focus();}
            }
        });
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn encrypted_payload_is_not_displayed(){
        let line=parse_line(&serde_json::json!({"type":"m.room.encrypted","event_id":"$event","sender":"@alice:test","origin_server_ts":123,"content":{"ciphertext":"secret"}})).unwrap();
        assert!(!line.text.contains("secret"));
    }
}
