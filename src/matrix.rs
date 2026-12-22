//! Native Matrix client. The official SDK processes sync and encrypted events;
//! authentication is an existing desktop SSO login token, never a password.
use crate::{auth::MatrixLogin,matrix_media::{self,Attachment,Download},matrix_relations::{self,Event,Relation,Relations,Compose}};
use eframe::egui;
use matrix_sdk::{Client, Room, RoomState, config::SyncSettings, room::MessagesOptions,
    ruma::{RoomId, UserId, EventId, events::{AnySyncTimelineEvent,AnySyncEphemeralRoomEvent},serde::Raw}};
use std::{collections::{BTreeMap,BTreeSet,VecDeque},time::{Duration,Instant}};
use zeroize::Zeroizing;
use crate::matrix_verify::{self,View as VerifyView};

#[derive(Clone,PartialEq,Eq)]
pub struct RoomInfo{pub id:String,pub name:String,pub invited:bool,pub unread:u32,pub mentions:u32}
#[derive(Clone)]
pub struct Line{pub id:String,pub sender:String,pub text:String,pub timestamp:u64,pub attachment:Option<Attachment>,pub reply:Option<String>,pub editable:bool,pub encrypted:bool,pub redacted:bool,pub session:Option<String>}
const ROOM_HISTORY_BYTES:usize=384*1024;
const TOTAL_HISTORY_BYTES:usize=8*1024*1024;
impl Line{
    fn retained_bytes(&self)->usize{
        std::mem::size_of::<Self>()+self.id.capacity()+self.sender.capacity()+self.text.capacity()+self.reply.as_ref().map_or(0,String::capacity)+self.attachment.as_ref().map_or(0,Attachment::retained_bytes)+self.session.as_ref().map_or(0,String::capacity)
    }
}
fn trim_lines(lines:&mut VecDeque<Line>,oldest:bool){
    let mut bytes=lines.iter().map(Line::retained_bytes).sum::<usize>();
    while lines.len()>100||bytes>ROOM_HISTORY_BYTES{
        let old=if oldest{lines.pop_front()}else{lines.pop_back()};
        if let Some(line)=old{bytes=bytes.saturating_sub(line.retained_bytes());}else{break;}
    }
    if lines.capacity()>lines.len().saturating_mul(2).max(16){lines.shrink_to_fit();}
}

enum Update{
    LoggedIn(String),Rooms(Vec<RoomInfo>),Message(String,Event),Typing(String,Vec<String>),
    History(String,Vec<Event>,Option<String>),Select(String),Error(String),
    Transfer(Result<Option<Download>,String>),
    Recovered(Result<(),String>),Keys(Result<(usize,usize),String>),
    Verify(VerifyView),Read(String,String,bool),
}
enum Command{Read(String,String),Verify(matrix_verify::Action),Recover(Zeroizing<String>),RestoreKeys(String,Vec<String>),Post(String,serde_json::Value),React(String,String,String),Redact(String,String),Typing(String,bool),History(String,Option<String>),Join(String),Leave(String),Direct(String),Area(String,bool),Upload(String,String),Download(String,Attachment)}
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
    client.add_event_handler(move |event:Raw<AnySyncTimelineEvent>,room:Room|{
        let tx=event_tx.clone();let ctx=event_ctx.clone();
        async move{
            if room.state()!=RoomState::Joined||event.json().get().len()>65536{return;}
            if let Ok(value)=serde_json::from_str(event.json().get()){
                if let Some(event)=matrix_relations::parse(&value){notify(&tx,&ctx,Update::Message(room.room_id().to_string(),event));}
            }
        }
    });
    let event_tx=tx.clone();let event_ctx=ctx.clone();
    client.add_event_handler(move |event:Raw<AnySyncEphemeralRoomEvent>,room:Room|{
        let tx=event_tx.clone();let ctx=event_ctx.clone();
        async move{
            if room.state()!=RoomState::Joined||event.json().get().len()>65536{return;}
            if let Ok(value)=serde_json::from_str::<serde_json::Value>(event.json().get()){
                if value.get("type").and_then(|v|v.as_str())==Some("m.typing"){
                    let users=value.pointer("/content/user_ids").and_then(|v|v.as_array()).into_iter().flatten().filter_map(|v|v.as_str()).take(100).map(|s|s.chars().take(200).collect()).collect();
                    notify(&tx,&ctx,Update::Typing(room.room_id().to_string(),users));
                }
            }
        }
    });
    let sync_client=client.clone();let sync_tx=tx.clone();let sync_ctx=ctx.clone();
    // Reduce initial sync payload for large worlds while retaining state,
    // encryption to-device events, invitations, and explicit history access.
    let filter=sync_filter();
    let sync=tokio::spawn(async move{
        let mut token:Option<String>=None;
        let mut old_rooms=Vec::new();
        let mut errors=0u32;
        loop{
            let settings=SyncSettings::new().timeout(Duration::from_secs(20));
            let settings=if let Some(filter)=filter.clone(){settings.filter(filter)}else{settings};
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
    let mut verification:Option<matrix_verify::Flow>=None;
    let mut verify_tick=tokio::time::interval(Duration::from_millis(300));verify_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop{
        tokio::select!{
            _=cancel.changed()=>break,
            _=verify_tick.tick(),if verification.is_some()=>{
                if let Some(flow)=verification.as_mut(){if let Some(view)=flow.step().await{
                    let finished=!view.active();notify(&tx,&ctx,Update::Verify(view));if finished{verification=None;}
                }}
            },
            command=commands.recv()=>{
                let Some(command)=command else{break;};
                if let Command::Verify(action)=command{
                    match action{
                        matrix_verify::Action::Start if verification.is_none()=>{
                            let result=tokio::time::timeout(Duration::from_secs(20),matrix_verify::Flow::start(&client)).await;
                            match result{Ok(Ok(flow))=>{verification=Some(flow);notify(&tx,&ctx,Update::Verify(VerifyView::Waiting));}
                                Ok(Err(e))=>notify(&tx,&ctx,Update::Verify(VerifyView::Failed(e))),
                                Err(_)=>notify(&tx,&ctx,Update::Verify(VerifyView::Failed("Demande expirée.".into()))),
                            }
                        }
                        matrix_verify::Action::Confirm=>{if let Some(flow)=verification.as_mut(){
                            match flow.confirm().await{Ok(())=>notify(&tx,&ctx,Update::Verify(VerifyView::Confirming)),Err(e)=>{
                                flow.cancel().await;verification=None;notify(&tx,&ctx,Update::Verify(VerifyView::Failed(e)));
                            }}
                        }}
                        matrix_verify::Action::Cancel=>{if let Some(flow)=verification.take(){flow.cancel().await;}notify(&tx,&ctx,Update::Verify(VerifyView::Failed("Vérification annulée.".into())));}
                        _=>{}
                    }
                    continue;
                }
                tokio::select!{
                    _=cancel.changed()=>break,
                    result=handle(&client,command,&tx,&ctx)=>{
                        if let Err(error)=result{notify(&tx,&ctx,Update::Error(error));}
                    }
                }
            }
        }
    }
    if let Some(flow)=verification.take(){flow.cancel().await;}
    sync.abort();
    // In-memory device only: revoke its access token when the UI is explicitly closed.
    let _=tokio::time::timeout(Duration::from_secs(5),client.logout()).await;
    Ok(())
}
fn sync_filter()->Option<matrix_sdk::ruma::api::client::sync::sync_events::v3::Filter>{
    use matrix_sdk::ruma::api::client::{filter::FilterDefinition,sync::sync_events::v3::Filter};
    serde_json::from_value::<FilterDefinition>(serde_json::json!({"room":{"timeline":{"limit":20},"state":{"lazy_load_members":true,"include_redundant_members":false}}})).ok().map(Filter::FilterDefinition)
}
fn room_list(client:&Client)->Vec<RoomInfo>{
    let mut rooms:Vec<_>=client.rooms().into_iter().filter(|room|matches!(room.state(),RoomState::Joined|RoomState::Invited)&&!room.is_space())
        .take(500).map(|room|{
            let id=room.room_id().to_string();
            let name=room.name().or_else(||room.canonical_alias().map(|a|a.to_string())).unwrap_or_else(||id.clone());
            RoomInfo{id,name:name.chars().take(100).collect(),invited:room.state()==RoomState::Invited,unread:room.num_unread_messages().min(999) as u32,mentions:room.num_unread_mentions().min(999) as u32}
        }).collect();
    rooms.sort_by(|a,b|a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));rooms
}
fn find(client:&Client,id:&str)->Result<Room,String>{
    let id=RoomId::parse(id).map_err(|_|"Salon Matrix invalide.")?;
    client.get_room(&id).ok_or_else(||"Salon Matrix inconnu.".into())
}
async fn handle(client:&Client,command:Command,tx:&tokio::sync::mpsc::Sender<Update>,ctx:&egui::Context)->Result<(),String>{
    match command{
        Command::Verify(_)=>{},
        Command::Read(id,event)=>{
            use matrix_sdk::ruma::{api::client::receipt::create_receipt::v3::ReceiptType,events::receipt::ReceiptThread};
            let result=async{
                let room=find(client,&id)?;
                if room.state()!=RoomState::Joined{return Err("Salon non rejoint.".to_owned());}
                let event_id=EventId::parse(&event).map_err(|_|"Événement Matrix invalide.".to_owned())?;
                room.send_single_receipt(ReceiptType::ReadPrivate,ReceiptThread::Unthreaded,event_id).await.map_err(|_|"Reçu de lecture non envoyé.".to_owned())
            };
            let ok=matches!(tokio::time::timeout(Duration::from_secs(10),result).await,Ok(Ok(())));
            notify(tx,ctx,Update::Read(id,event,ok));
        }
        Command::Recover(key)=>{
            let result=if key.trim().is_empty()||key.len()>1024{Err("Clé de récupération invalide.".into())}else{
                let encryption=client.encryption();
                let recovery=encryption.recovery();
                match tokio::time::timeout(Duration::from_secs(60),recovery.recover(key.as_str())).await{
                    Ok(Ok(()))=>Ok(()),
                    _=>Err("Récupération refusée ou indisponible. Vérifie la clé de récupération Matrix.".into()),
                }
            };
            drop(key);
            let _=tx.send(Update::Recovered(result)).await;ctx.request_repaint();
        }
        Command::RestoreKeys(id,sessions)=>{
            let result=async{
                let room=find(client,&id)?;
                if room.state()!=RoomState::Joined{return Err("Salon non rejoint.".into());}
                let encryption=client.encryption();let backup=encryption.backups();
                let mut found=0;let mut total=0;
                for session in sessions.into_iter().filter(|s|matrix_relations::valid_session(s)).take(24){
                    total+=1;
                    if matches!(tokio::time::timeout(Duration::from_secs(8),backup.download_room_key(room.room_id(),&session)).await,Ok(Ok(true))){found+=1;}
                }
                Ok((found,total))
            };
            let result=tokio::time::timeout(Duration::from_secs(60),result).await.unwrap_or_else(|_|Err("Récupération des clés interrompue ; réessaie si nécessaire.".into()));
            let _=tx.send(Update::Keys(result)).await;ctx.request_repaint();
        }
        Command::Upload(id,path)=>{
            let result=async{
                let room=find(client,&id)?;
                if room.state()!=RoomState::Joined{return Err("Rejoins d'abord ce salon.".into());}
                tokio::time::timeout(Duration::from_secs(90),matrix_media::upload(room,path)).await
                    .map_err(|_|"Envoi de la pièce jointe expiré.".to_owned())??;
                Ok(None)
            }.await;
            let _=tx.send(Update::Transfer(result)).await;ctx.request_repaint();
        }
        Command::Download(id,attachment)=>{
            let result=async{
                if find(client,&id)?.state()!=RoomState::Joined{return Err("Salon non rejoint.".into());}
                let base=client.homeserver();let token=client.access_token().ok_or("Session Matrix absente.")?;
                let data=tokio::task::spawn_blocking(move||matrix_media::download(base,token,attachment)).await
                    .map_err(|_|"Téléchargement interrompu.")??;
                Ok(Some(data))
            }.await;
            let _=tx.send(Update::Transfer(result)).await;ctx.request_repaint();
        }
        Command::Post(id,content)=>{
            let room=find(client,&id)?;
            if room.state()!=RoomState::Joined{return Err("Rejoins d'abord ce salon.".into());}
            if content.get("body").and_then(|v|v.as_str()).is_none_or(|t|t.trim().is_empty()||t.len()>20000)||serde_json::to_string(&content).map_or(true,|s|s.len()>40000){return Err("Message vide ou trop long.".into());}
            // Matrix SDK encrypts message-like events when required by the room.
            room.send_raw("m.room.message",content).await.map_err(|_|"Message non envoyé.".to_owned())?;
        }
        Command::React(id,target,key)=>{
            let room=find(client,&id)?;
            if room.state()!=RoomState::Joined||!matrix_relations::valid_id(&target)||key.is_empty()||key.len()>64{return Err("Réaction invalide.".into());}
            room.send_raw("m.reaction",serde_json::json!({"m.relates_to":{"rel_type":"m.annotation","event_id":target,"key":key}})).await
                .map_err(|_|"Réaction non envoyée.".to_owned())?;
        }
        Command::Redact(id,target)=>{
            let room=find(client,&id)?;
            if room.state()!=RoomState::Joined||!matrix_relations::valid_id(&target){return Err("Message invalide.".into());}
            let event_id=EventId::parse(target).map_err(|_|"Événement Matrix invalide.")?;
            room.redact(&event_id,None,None).await.map_err(|_|"Suppression refusée.".to_owned())?;
        }
        Command::Typing(id,typing)=>{
            if let Ok(room)=find(client,&id){let _=room.typing_notice(typing).await;}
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
                if event.raw().json().get().len()>65536{continue;}
                // SDK exposes a decrypted event when its keys are available; ciphertext is never rendered as text.
                if let Ok(value)=serde_json::from_str::<serde_json::Value>(event.raw().json().get()){
                    if let Some(event)=matrix_relations::parse(&value){lines.push(event);}
                }
            }
            notify(tx,ctx,Update::History(id,lines,result.end));
        }
    }
    Ok(())
}
#[cfg(test)]
fn parse_line(value:&serde_json::Value)->Option<Line>{match matrix_relations::parse(value)?{Event::Line(line)=>Some(line),_=>None}}

#[derive(Default)]
pub struct MatrixUi{
    worker:Option<Worker>,
    pub user:Option<String>,
    rooms:Vec<RoomInfo>,
    rooms_seen:bool,attention_pending:bool,
    selected:Option<String>,
    messages:BTreeMap<String,VecDeque<Line>>,
    pagination:BTreeMap<String,Option<String>>,
    old_history:BTreeSet<String>,read_sent:BTreeMap<String,String>,read_pending:Option<(String,String,Instant)>,last_read:Option<Instant>,
    relations:BTreeMap<String,Relations>,typing:BTreeMap<String,(Vec<String>,Instant)>,
    compose:Option<Compose>,typing_room:Option<String>,last_typed:Option<Instant>,last_typing:Option<Instant>,
    draft:String,
    recipient:String,
    status:String,
    pub visible:bool,
    pending_history:bool,
    transfer_pending:bool, upload_open:bool, upload_path:String,upload_picker:crate::dialog::Picker,
    recovery_open:bool,recovery_key:Zeroizing<String>,recovery_pending:bool,
    verification:Option<VerifyView>,
    downloaded:Option<(String,Vec<u8>)>,download_texture:Option<egui::TextureHandle>,download_path:String,download_picker:crate::dialog::Picker,
}
impl MatrixUi{
    pub fn start(&mut self,login:MatrixLogin,ctx:egui::Context){
        self.clear();self.status="Connexion Matrix…".into();self.worker=Some(Worker::start(login,ctx));
    }
    pub fn clear(&mut self){*self=Self::default();}
    pub fn connected(&self)->bool{self.worker.is_some()}
    pub fn unread(&self)->u32{self.rooms.iter().map(|r|if r.invited{1}else{r.unread}).sum::<u32>().min(999)}
    pub fn take_attention(&mut self)->bool{std::mem::take(&mut self.attention_pending)}
    pub fn note(&mut self,note:String){self.status=note;}
    pub fn poll(&mut self,ctx:&egui::Context){
        if !self.visible{self.upload_picker.reset();self.download_picker.reset();self.downloaded=None;self.download_texture=None;self.download_path.clear();self.recovery_open=false;self.recovery_key=Zeroizing::default();self.stop_typing();}
        if self.last_typed.is_some_and(|t|t.elapsed()>Duration::from_secs(4)){self.stop_typing();}
        self.typing.retain(|_,(_,at)|at.elapsed()<Duration::from_secs(10));
        if self.read_pending.as_ref().is_some_and(|(_,_,at)|at.elapsed()>Duration::from_secs(15)){self.read_pending=None;}
        if self.last_typed.is_some()||!self.typing.is_empty(){ctx.request_repaint_after(Duration::from_millis(250));}
        let mut updates=Vec::new();
        if let Some(worker)=&mut self.worker{for _ in 0..256{match worker.recv.try_recv(){Ok(update)=>updates.push(update),Err(_)=>break}}}
        let received=!updates.is_empty();
        for update in updates{
            match update{
                Update::LoggedIn(user)=>{self.user=Some(user);self.status="Matrix connecté".into();}
                Update::Rooms(rooms)=>{
                    // Initial synchronization and history are not notifications.
                    if self.rooms_seen&&rooms.iter().any(|room|{
                        let old=self.rooms.iter().find(|r|r.id==room.id);
                        room.invited&&old.is_none_or(|r|!r.invited)
                            || (!room.invited&&old.is_some_and(|r|room.unread>r.unread||room.mentions>r.mentions))
                    }){self.attention_pending=true;}
                    self.rooms_seen=true;
                    self.messages.retain(|id,_|rooms.iter().any(|r|&r.id==id));
                    self.relations.retain(|id,_|rooms.iter().any(|r|&r.id==id));
                    self.pagination.retain(|id,_|rooms.iter().any(|r|&r.id==id));
                    self.old_history.retain(|id|rooms.iter().any(|r|&r.id==id));
                    self.read_sent.retain(|id,_|rooms.iter().any(|r|&r.id==id));
                    self.typing.retain(|id,_|rooms.iter().any(|r|&r.id==id));
                    self.rooms=rooms;
                    if self.selected.as_ref().is_none_or(|id|!self.rooms.iter().any(|r|&r.id==id)){
                        self.stop_typing();self.compose=None;self.draft.clear();self.selected=self.rooms.first().map(|r|r.id.clone());
                    }
                }
                Update::Message(id,event)=>self.insert_event(id,event,false),
                Update::Typing(id,users)=>{
                    let users=users.into_iter().filter(|u|self.user.as_ref()!=Some(u)).collect::<Vec<_>>();
                    if users.is_empty(){self.typing.remove(&id);}else if self.typing.len()<40||self.typing.contains_key(&id){self.typing.insert(id,(users,Instant::now()));}
                }
                Update::History(id,lines,next)=>{
                    self.pending_history=false;
                    self.pagination.insert(id.clone(),next);
                    for event in lines{self.insert_event(id.clone(),event,true);}
                    if let Some(messages)=self.messages.get_mut(&id){
                        messages.make_contiguous().sort_by(|a,b|a.timestamp.cmp(&b.timestamp).then(a.id.cmp(&b.id)));
                        trim_lines(messages,false);
                    }
                }
                Update::Select(id)=>{self.stop_typing();self.compose=None;self.draft.clear();self.selected=Some(id);self.visible=true;}
                Update::Error(error)=>{self.status=error;self.pending_history=false;}
                Update::Verify(view)=>self.verification=Some(view),
                Update::Read(id,event,ok)=>{
                    if self.read_pending.as_ref().is_some_and(|(r,e,_)|r==&id&&e==&event){
                        self.read_pending=None;
                        if ok{
                            self.read_sent.insert(id.clone(),event.clone());
                            if self.messages.get(&id).and_then(|r|r.back()).is_some_and(|l|l.id==event){
                                if let Some(room)=self.rooms.iter_mut().find(|r|r.id==id){room.unread=0;room.mentions=0;}
                            }
                        }
                    }
                }
                Update::Recovered(result)=>{
                    self.recovery_pending=false;
                    match result{
                        Ok(())=>{self.recovery_open=false;self.status="Secrets Matrix récupérés. Les clés des messages anciens peuvent être restaurées depuis la sauvegarde.".into();}
                        Err(error)=>self.status=error,
                    }
                }
                Update::Keys(result)=>{
                    self.recovery_pending=false;
                    self.status=match result{
                        Ok((n,total))=>format!("{n}/{total} clés récupérées. Recharge les messages récents ou les pages d’historique concernées."),
                        Err(error)=>error,
                    };
                }
                Update::Transfer(result)=>{
                    self.transfer_pending=false;
                    match result{
                        Ok(Some(data))=>{
                            if !self.visible{continue;}
                            self.status=format!("Pièce jointe téléchargée · {:.1} Mio",data.bytes.len() as f64/1048576.);
                            self.download_path=matrix_media::suggested_path(&data.name);
                            self.download_texture=data.preview.map(|p|ctx.load_texture("matrix-attachment",egui::ColorImage::from_rgba_unmultiplied(p.size,&p.rgba),egui::TextureOptions::LINEAR));
                            self.downloaded=Some((data.name,data.bytes));
                        }
                        Ok(None)=>{self.status="Pièce jointe envoyée.".into();self.upload_path.clear();self.upload_open=false;}
                        Err(error)=>self.status=error,
                    }
                }
            }
        }
        if received{self.trim_memory();}
    }
    fn evict_room(&mut self,id:&str){
        self.messages.remove(id);self.pagination.remove(id);self.relations.remove(id);self.typing.remove(id);self.old_history.remove(id);self.read_sent.remove(id);
    }
    fn stale_room(&self)->Option<String>{
        self.messages.iter().filter(|(id,_)|self.selected.as_ref()!=Some(*id))
            .min_by_key(|(_,lines)|lines.back().map_or(0,|line|line.timestamp))
            .map(|(id,_)|id.clone())
    }
    fn trim_memory(&mut self){
        let cost=|lines:&VecDeque<Line>|lines.iter().map(Line::retained_bytes).sum::<usize>();
        let mut bytes=self.messages.values().map(cost).sum::<usize>();
        while bytes>TOTAL_HISTORY_BYTES{
            let Some(id)=self.stale_room()else{break;};
            bytes=bytes.saturating_sub(self.messages.get(&id).map_or(0,cost));
            self.evict_room(&id);
        }
    }
    fn room_buffer(&mut self,id:String)->&mut VecDeque<Line>{
        if !self.messages.contains_key(&id) && self.messages.len()>=40{
            if let Some(evict)=self.stale_room(){self.evict_room(&evict);}
        }
        self.messages.entry(id).or_default()
    }
    fn insert_event(&mut self,id:String,event:Event,history:bool){
        match event{
            Event::Relation(relation)=>{
                let _=self.room_buffer(id.clone());
                if let Relation::Redact{target}=&relation{
                    if let Some(line)=self.messages.get_mut(&id).and_then(|room|room.iter_mut().find(|line|&line.id==target)){
                        line.text=String::new();line.attachment=None;line.session=None;line.redacted=true;
                    }
                    if self.selected.as_ref()==Some(&id)&&self.compose.as_ref().is_some_and(|c|c.target()==target){self.compose=None;self.draft.clear();}
                }
                self.relations.entry(id).or_default().insert(relation);
            }
            Event::Line(mut line)=>{
                if self.relations.get(&id).is_some_and(|r|r.is_redacted(&line.id)){line.text=String::new();line.attachment=None;line.session=None;line.redacted=true;}
                let room=self.room_buffer(id);
                if let Some(old)=room.iter_mut().find(|m|m.id==line.id){
                    if !old.redacted&&(!line.encrypted||old.encrypted){*old=line;}
                    if !history{trim_lines(room,true);}
                    return;
                }
                room.push_back(line);
                if !history{
                    room.make_contiguous().sort_by(|a,b|a.timestamp.cmp(&b.timestamp).then(a.id.cmp(&b.id)));
                    trim_lines(room,true);
                }
            }
        }
    }
    fn stop_typing(&mut self){
        if let Some(room)=self.typing_room.take(){self.send(Command::Typing(room,false));}
        self.last_typed=None;self.last_typing=None;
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
    pub fn panel(&mut self,ctx:&egui::Context,allow_upload:bool){
        if !self.visible{self.downloaded=None;self.download_texture=None;return;}
        if !allow_upload{self.upload_open=false;self.upload_path.clear();self.upload_picker.reset();}
        if allow_upload && self.upload_open{
            if let Some(path)=ctx.input(|i|i.raw.dropped_files.iter().find_map(|f|f.path.clone())){
                self.upload_path=path.to_string_lossy().into_owned();
            }
        }
        self.download_window(ctx);
        egui::SidePanel::right("matrix_chat").default_width(345.).min_width(230.).resizable(true).show(ctx,|ui|{
            ui.horizontal(|ui|{ui.heading("Messagerie");if ui.button("Fermer").clicked(){self.visible=false;}});
            ui.small(&self.status);
            if self.user.is_none(){return;}
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(!self.recovery_pending,egui::Button::new(if self.recovery_open{"Annuler la récupération"}else{"Récupération du chiffrement"})).clicked(){
                    self.recovery_open=!self.recovery_open;self.recovery_key=Zeroizing::default();
                }
                if self.recovery_pending{ui.spinner();}
            });
            let verifying=self.verification.as_ref().is_some_and(VerifyView::active);
            if ui.add_enabled(!verifying&&!self.recovery_pending,egui::Button::new("Vérifier cet appareil")).clicked(){
                if self.send(Command::Verify(matrix_verify::Action::Start)){self.verification=Some(VerifyView::Waiting);}
            }
            if let Some(view)=self.verification.clone(){
                match view{
                    VerifyView::Waiting=>{ui.small("Accepte la demande de vérification sur un autre appareil Matrix de ton compte.");}
                    VerifyView::Code{decimal,emoji}=>{
                        ui.group(|ui|{
                            ui.strong("Compare les codes sur les deux appareils.");
                            if let Some((a,b,c))=decimal{ui.heading(format!("{a}   {b}   {c}"));}
                            if let Some(emoji)=emoji{ui.label(emoji);}
                            if ui.button("Les codes correspondent exactement").clicked(){
                                if self.send(Command::Verify(matrix_verify::Action::Confirm)){self.verification=Some(VerifyView::Confirming);}
                            }
                        });
                    }
                    VerifyView::Confirming=>{ui.small("Attente de la confirmation de l’autre appareil.");}
                    VerifyView::Done=>{ui.colored_label(egui::Color32::LIGHT_GREEN,"Appareil vérifié par Matrix.");}
                    VerifyView::Failed(e)=>{ui.small(e);}
                }
                if verifying&&ui.button("Annuler la vérification").clicked(){if self.send(Command::Verify(matrix_verify::Action::Cancel)){self.verification=None;}}
            }
            if self.recovery_open{
                ui.small("Utilise ta clé ou phrase de récupération Matrix existante. Aucune réinitialisation de la sauvegarde.");
                ui.add(egui::TextEdit::singleline(&mut *self.recovery_key).password(true).hint_text("Clé de récupération Matrix").char_limit(256).desired_width(f32::INFINITY));
                if ui.add_enabled(!self.recovery_pending&&!self.recovery_key.trim().is_empty(),egui::Button::new("Restaurer la session")).clicked(){
                    let key=std::mem::take(&mut self.recovery_key);
                    if self.send(Command::Recover(key)){self.recovery_pending=true;self.status="Récupération des secrets Matrix…".into();}
                }
            }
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
                        let label=if room.invited{format!("Invitation : {}",room.name)}
                            else if room.mentions>0{format!("{} · {} (@{})",room.name,room.unread,room.mentions)}
                            else if room.unread>0{format!("{} · {}",room.name,room.unread)}
                            else{room.name.clone()};
                        ui.selectable_value(&mut self.selected,Some(room.id.clone()),label);
                    }
                });
            if old!=self.selected{self.stop_typing();self.compose=None;self.draft.clear();self.upload_open=false;self.upload_path.clear();self.upload_picker.reset();}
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
                self.messages.remove(&id);self.pagination.insert(id.clone(),None);self.old_history.remove(&id);
                self.pending_history=self.send(Command::History(id.clone(),None));
            }
            if ui.add_enabled(!self.pending_history && self.pagination.get(&id).is_none_or(|token|token.is_some()),egui::Button::new("Messages précédents")).clicked(){
                let from=self.pagination.get(&id).cloned().flatten();
                self.pending_history=self.send(Command::History(id.clone(),from));
                if self.pending_history{self.old_history.insert(id.clone());}
            }
            let sessions=self.messages.get(&id).into_iter().flatten().filter_map(|line|line.session.clone()).collect::<BTreeSet<_>>();
            if !sessions.is_empty()&&ui.add_enabled(!self.recovery_pending,egui::Button::new("Récupérer les clés manquantes")).clicked(){
                if self.send(Command::RestoreKeys(id.clone(),sessions.into_iter().take(24).collect())){
                    self.recovery_pending=true;self.status="Récupération des clés de cette page depuis la sauvegarde…".into();
                }
            }
            let mut download=None;let mut compose=None;let mut command=None;
            let height=(ui.available_height()-if self.upload_open{190.}else{130.}).max(60.);
            let scroll=egui::ScrollArea::vertical().stick_to_bottom(true).max_height(height).show(ui,|ui|{
                if let Some(messages)=self.messages.get(&id){
                    let empty=Relations::default();let relations=self.relations.get(&id).unwrap_or(&empty);
                    let own=self.user.as_deref().unwrap_or("");
                    for line in messages{
                        ui.push_id(&line.id,|ui|{
                            let redacted=line.redacted||relations.is_redacted(&line.id);
                            let (text,edited)=relations.text(line);
                            ui.strong(&line.sender);
                            if let Some(reply)=line.reply.as_ref(){
                                let quoted=messages.iter().find(|m|&m.id==reply).map(|m|relations.text(m).0.chars().take(100).collect::<String>()).unwrap_or("Message précédent".into());
                                if !redacted{ui.weak(format!("↪ {quoted}"));}
                            }
                            ui.label(text);if edited{ui.small("modifié");}
                            if !redacted{
                                if let Some(a)=&line.attachment{
                                    if ui.add_enabled(!self.transfer_pending&&a.allowed(),egui::Button::new(format!("Télécharger {}",a.label()))).clicked(){download=Some(a.clone());}
                                }
                                if !line.encrypted{
                                    let reactions=relations.reactions(line,own);
                                    ui.horizontal_wrapped(|ui|{
                                        for key in ["👍","❤️","😂"]{
                                            let (count,reacted)=reactions.get(key).cloned().unwrap_or_default();
                                            if ui.add(egui::Button::new(format!("{key} {count}")).selected(reacted.is_some()).small()).clicked(){
                                                command=Some(if let Some(event)=reacted{Command::Redact(id.clone(),event)}else{Command::React(id.clone(),line.id.clone(),key.into())});
                                            }
                                        }
                                        for (key,(count,reacted)) in reactions.iter().filter(|(k,_)|!matches!(k.as_str(),"👍"|"❤️"|"😂")){
                                            if ui.add(egui::Button::new(format!("{key} {count}")).selected(reacted.is_some()).small()).clicked(){
                                                command=Some(if let Some(event)=reacted{Command::Redact(id.clone(),event.clone())}else{Command::React(id.clone(),line.id.clone(),key.clone())});
                                            }
                                        }
                                        if ui.small_button("Répondre").clicked(){
                                            compose=Some((Compose::Reply{target:line.id.clone(),sender:line.sender.clone(),excerpt:text.chars().take(240).collect()},None));
                                        }
                                        if line.sender==own{
                                            ui.menu_button("⋯",|ui|{
                                                if line.editable&&ui.button("Modifier").clicked(){compose=Some((Compose::Edit{target:line.id.clone()},Some(text.to_owned())));ui.close_menu();}
                                                if ui.button("Supprimer définitivement").clicked(){command=Some(Command::Redact(id.clone(),line.id.clone()));ui.close_menu();}
                                            });
                                        }
                                    });
                                }
                            }
                            ui.add_space(6.);
                        });
                    }
                }
            });
            // Only acknowledge the latest visible, readable event in a focused
            // window. Browsing an older page must not move the read marker.
            let at_bottom=scroll.state.offset.y+scroll.inner_rect.height()+4.>=scroll.content_size.y;
            if self.visible&&at_bottom&&!self.pending_history&&!self.old_history.contains(&id)&&ctx.input(|i|i.raw.focused)
                &&self.read_pending.is_none()&&self.last_read.is_none_or(|t|t.elapsed()>Duration::from_secs(4)){
                if let Some(event)=self.messages.get(&id).and_then(|r|r.back()).filter(|l|!l.encrypted&&!l.redacted).map(|l|l.id.clone()){
                    if self.read_sent.get(&id)!=Some(&event)&&self.rooms.iter().find(|r|r.id==id).is_some_and(|r|r.unread>0||r.mentions>0){
                        if self.send(Command::Read(id.clone(),event.clone())){let at=Instant::now();self.last_read=Some(at);self.read_pending=Some((id.clone(),event,at));}
                    }
                }
            }
            if let Some(command)=command{self.send(command);}
            if let Some((new,text))=compose{self.compose=Some(new);if let Some(text)=text{self.draft=text;}}
            if let Some(a)=download{
                if self.send(Command::Download(id.clone(),a)){
                    self.downloaded=None;self.download_texture=None;self.download_picker.reset();self.transfer_pending=true;
                    self.status="Téléchargement de la pièce jointe…".into();
                }
            }
            if allow_upload{
                if ui.add_enabled(!self.transfer_pending,egui::Button::new(if self.upload_open{"Annuler la pièce jointe"}else{"Joindre un fichier"})).clicked(){self.upload_open=!self.upload_open;if !self.upload_open{self.upload_picker.reset();}}
                if self.upload_open{
                    ui.small("Glisse ou choisis un fichier (16 Mio maximum).");
                    if let Some(error)=self.upload_picker.path_field(ui,&mut self.upload_path,crate::dialog::Mode::Open,"Joindre un fichier",&id){self.status=error;}
                    if ui.add_enabled(!self.transfer_pending&&!self.upload_picker.pending()&&!self.upload_path.trim().is_empty(),egui::Button::new("Envoyer le fichier")).clicked(){
                        if self.send(Command::Upload(id.clone(),self.upload_path.trim().to_owned())){
                            self.transfer_pending=true;self.status="Envoi de la pièce jointe…".into();
                        }
                    }
                }
            }
            if let Some(compose)=&self.compose{
                let label=compose.label();
                ui.horizontal(|ui|{ui.small(label);if ui.small_button("Annuler").clicked(){self.compose=None;}});
            }
            if self.typing.get(&id).is_some_and(|(users,_)|!users.is_empty()){ui.small("Quelqu’un écrit…");}
            let response=ui.add(egui::TextEdit::singleline(&mut self.draft).hint_text("Message…").char_limit(4000).desired_width(f32::INFINITY));
            if response.changed(){
                if self.draft.trim().is_empty(){self.stop_typing();}
                else{
                    self.last_typed=Some(Instant::now());
                    if self.last_typing.is_none_or(|t|t.elapsed()>Duration::from_secs(3))&&self.send(Command::Typing(id.clone(),true)){
                        self.typing_room=Some(id.clone());self.last_typing=Some(Instant::now());
                    }
                }
            }
            let enter=response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter));
            if (enter||ui.add_enabled(!self.draft.trim().is_empty(),egui::Button::new("Envoyer")).clicked())&&!self.draft.trim().is_empty(){
                if self.send(Command::Post(id,matrix_relations::message(self.draft.trim(),self.compose.as_ref()))){self.draft.clear();self.compose=None;self.stop_typing();response.request_focus();}
            }
        });
    }
    fn download_window(&mut self,ctx:&egui::Context){
        let Some((name,bytes))=self.downloaded.as_ref()else{return;};
        let mut open=true;let mut save=false;
        egui::Window::new(name.clone()).id(egui::Id::new("matrix-attachment-viewer")).open(&mut open).default_width(420.).show(ctx,|ui|{
            if let Some(texture)=&self.download_texture{
                let size=texture.size_vec2();let factor=(ui.available_width()/size.x).min(450./size.y).min(1.0);
                ui.image((texture.id(),size*factor));
            }
            ui.small(format!("{:.2} Mio",bytes.len() as f64/1048576.));
            ui.label("Chemin d’enregistrement");
            if let Some(error)=self.download_picker.path_field(ui,&mut self.download_path,crate::dialog::Mode::Save,"Enregistrer la pièce jointe",name){self.status=error;}
            if ui.add_enabled(!self.download_picker.pending(),egui::Button::new("Enregistrer sans écraser")).clicked(){save=true;}
        });
        if save{self.status=match matrix_media::save(&self.download_path,bytes){Ok(())=>"Fichier enregistré.".into(),Err(e)=>e};}
        if !open{self.downloaded=None;self.download_texture=None;self.download_path.clear();self.download_picker.reset();}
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

#[cfg(test)]
mod budget_tests{
    use super::*;
    fn line(id:usize)->Line{Line{id:id.to_string(),sender:"user".into(),text:"🧪".repeat(4000),timestamp:id as u64,attachment:None,reply:None,editable:true,encrypted:false,redacted:false,session:None}}
    #[test]fn valid_sync_filter(){let filter=sync_filter().unwrap();let value=serde_json::to_value(filter).unwrap();let json:serde_json::Value=serde_json::from_str(value.as_str().unwrap()).unwrap();assert_eq!(json.pointer("/room/timeline/limit").and_then(|v|v.as_u64()),Some(20));assert_eq!(json.pointer("/room/state/lazy_load_members").and_then(|v|v.as_bool()),Some(true));}
    #[test]fn history_keeps_selected_and_caps_payload(){
        let mut ui=MatrixUi::default();ui.selected=Some("chosen".into());
        for i in 0..40{let id=if i==0{"chosen".into()}else{i.to_string()};for n in 0..100{ui.insert_event(id.clone(),Event::Line(line(n)),false);}}
        ui.trim_memory();
        assert!(ui.messages.contains_key("chosen"));
        assert!(ui.messages.values().map(|r|r.iter().map(Line::retained_bytes).sum::<usize>()).sum::<usize>()<=TOTAL_HISTORY_BYTES);
        assert!(ui.messages.values().all(|r|r.iter().map(Line::retained_bytes).sum::<usize>()<=ROOM_HISTORY_BYTES));
        assert_eq!(ui.messages["chosen"].back().unwrap().timestamp,99);
    }
}
