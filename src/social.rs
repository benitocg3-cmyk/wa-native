//! Native conversation panel and transient avatar interactions.
use crate::{live, protocol, space};
use eframe::egui;
use std::{collections::BTreeMap,time::{Duration,Instant}};

#[derive(Default)]
pub struct Social {
    pub rooms:BTreeMap<String,space::Conversation>,
    pub blocked_chat:std::collections::BTreeSet<String>,
    selected:Option<String>,
    draft:String,
    quote:Option<space::Quote>,
    typing_since:Option<Instant>,
    typing_room:Option<String>,
    last_typing:Option<Instant>,
    pub self_id:i32,
    pub status:i32,
    pub zone_status:Option<i32>,
    pub speech:BTreeMap<i32,(String,Instant)>,
    pub emotes:BTreeMap<i32,(String,Instant)>,
    pub speech_input:String,
    clear_speech:Option<Instant>,
    pub error:String,
    pub visible:bool,
    pub script_messages:Vec<String>,
    unread:BTreeMap<String,u32>,
}
impl Social {
    pub fn reset(&mut self){*self=Self{status:1,visible:false,..Default::default()};}
    pub fn open(&mut self,name:String,self_id:String,bubble:bool){
        if self.rooms.len()>=24 && !self.rooms.contains_key(&name){return;}
        let room=self.rooms.entry(name.clone()).or_default();room.self_id=self_id;room.bubble=bubble;
        if self.selected.is_none(){self.selected=Some(name);}
    }
    pub fn close(&mut self,name:&str){
        self.rooms.remove(name);self.unread.remove(name);
        if self.selected.as_deref()==Some(name){
            self.selected=self.rooms.keys().next().cloned();
            self.draft.clear();self.quote=None;self.typing_room=None;self.typing_since=None;
        }
    }
    pub fn users(&mut self,users:space::Users){
        if let Some(room)=self.rooms.get_mut(&users.name){
            room.users=users.users.into_iter().take(512).map(|u|(u.id.clone(),u)).collect();
        }
    }
    pub fn user(&mut self,user:space::UserChange){
        if let Some(room)=self.rooms.get_mut(&user.name){room.change(user);}
    }
    pub fn removed(&mut self,left:space::UserLeft){
        if let Some(room)=self.rooms.get_mut(&left.name){room.users.remove(&left.id);room.typing.remove(&left.id);}
    }
    pub fn event(&mut self,event:space::PublicIn){
        if self.blocked_chat.contains(&event.name){return;}
        let Some(room)=self.rooms.get_mut(&event.name) else{return};
        match event.event.and_then(|e|e.kind){
            Some(space::PublicKind::Chat(chat))=>{
                room.typing.remove(&event.sender);
                let is_remote=event.sender!=room.self_id;
                if room.insert(event.sender,chat)&&is_remote&&(!self.visible||self.selected.as_ref()!=Some(&event.name)){
                    let n=self.unread.entry(event.name).or_default();*n=n.saturating_add(1).min(999);
                }
            }
            Some(space::PublicKind::Reaction(reaction))=>room.reaction(event.sender,reaction),
            Some(space::PublicKind::Typing(typing)) if event.sender!=room.self_id=>{
                if typing.typing && room.typing.len()<512{room.typing.insert(event.sender,Instant::now());}
                else{room.typing.remove(&event.sender);}
            }
            _=>{}
        }
    }
    pub fn incoming_say(&mut self,id:i32,say:protocol::Say){
        if say.text.is_empty(){self.speech.remove(&id);}
        else if self.speech.len()<512 || self.speech.contains_key(&id){
            self.speech.insert(id,(say.text.chars().take(240).collect(),Instant::now()+Duration::from_secs(8)));
        }
    }
    pub fn incoming_emote(&mut self,emote:protocol::EmoteEvent){
        if self.emotes.len()<512 || self.emotes.contains_key(&emote.id){
            self.emotes.insert(emote.id,(emote.emote.chars().take(16).collect(),Instant::now()+Duration::from_secs(3)));
        }
    }
    fn send(&mut self,session:&live::Session,command:live::Command)->bool{
        match session.command(command){Ok(())=>true,Err(e)=>{self.error=e;false}}
    }
    pub fn update(&mut self,ctx:&egui::Context,session:&live::Session){
        let now=Instant::now();
        self.speech.retain(|_,(_,until)|*until>now);
        self.emotes.retain(|_,(_,until)|*until>now);
        for room in self.rooms.values_mut(){room.typing.retain(|_,t|t.elapsed()<Duration::from_secs(5));}
        if self.clear_speech.is_some_and(|t|t<=now){
            self.clear_speech=None;
            let _=self.send(session,live::Command::Say(String::new()));
            self.speech.remove(&self.self_id);
        }
        if self.typing_since.is_some_and(|t|t.elapsed()>Duration::from_secs(4)){
            self.stop_typing(session);
        }
        if !self.speech.is_empty() || !self.emotes.is_empty() || self.typing_since.is_some() || self.rooms.values().any(|r|!r.typing.is_empty()){
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
    fn stop_typing(&mut self,session:&live::Session){
        if let Some(room)=self.typing_room.take(){let _=self.send(session,live::Command::Typing{room,typing:false});}
        self.typing_since=None;self.last_typing=None;
    }
    pub fn unread(&self)->u32{self.unread.values().copied().sum()}
    pub fn availability_ui(&mut self,ui:&mut egui::Ui,session:&live::Session){
        let old=self.status;
        if let Some(imposed)=self.zone_status{ui.label(availability(imposed));}else{
            egui::ComboBox::from_id_salt("availability").selected_text(availability(self.status)).show_ui(ui,|ui|{
                for value in [1,2,3,6,8,9,10]{ui.selectable_value(&mut self.status,value,availability(value));}
            });
            if old!=self.status{if !self.send(session,live::Command::Availability(self.status)){self.status=old;}}
        }
    }
    pub fn reaction_ui(&mut self,ui:&mut egui::Ui,session:&live::Session,say_enabled:bool){
        ui.menu_button("Réagir",|ui|{
            for (emoji,label) in [("👋","Saluer"),("👍","J’aime"),("❤️","Cœur"),("😂","Rire"),("🎉","Fêter")]{
                if ui.button(format!("{emoji}  {label}")).clicked(){
                    if self.send(session,live::Command::Emote(emoji.into())){
                        self.incoming_emote(protocol::EmoteEvent{id:self.self_id,emote:emoji.into()});
                    }
                    ui.close_menu();
                }
            }
        });
        if say_enabled{ui.menu_button("Bulle",|ui|{
            let response=ui.add(egui::TextEdit::singleline(&mut self.speech_input).char_limit(240).hint_text("Parler sur la carte"));
            let enter=response.lost_focus() && ui.input(|i|i.key_pressed(egui::Key::Enter));
            if (enter || ui.button("Dire").clicked()) && !self.speech_input.trim().is_empty(){
                let text=self.speech_input.trim().to_owned();
                if self.send(session,live::Command::Say(text.clone())){
                    self.speech_input.clear();self.incoming_say(self.self_id,protocol::Say{text,kind:0});
                    self.clear_speech=Some(Instant::now()+Duration::from_secs(5));ui.close_menu();
                }
            }
        });}
    }
    pub fn script_chat(&mut self,session:&live::Session,message:String){
        if let Some(room)=self.selected.clone().filter(|r|!self.blocked_chat.contains(r)){if !message.trim().is_empty()&&message.len()<=16_000{let _=self.send(session,live::Command::Chat{room,text:message,quote:None});}}
    }
    pub fn panel(&mut self,ctx:&egui::Context,session:&live::Session){
        if !self.visible{return;}
        if self.selected.as_ref().is_none_or(|r|self.blocked_chat.contains(r)){
            self.stop_typing(session);self.draft.clear();self.quote=None;
            self.selected=self.rooms.keys().find(|r|!self.blocked_chat.contains(*r)).cloned();
        }
        egui::SidePanel::left("proximity_chat").default_width(300.).min_width(230.).resizable(true).show(ctx,|ui|{
            ui.horizontal(|ui|{ui.heading("À proximité");if ui.button("Fermer").clicked(){self.visible=false;}});
            if self.rooms.keys().all(|r|self.blocked_chat.contains(r)){
                ui.label("Approche-toi d'un participant pour ouvrir une conversation de proximité.");
                return;
            }
            let previous=self.selected.clone();
            egui::ComboBox::from_id_salt("space_selection").selected_text(self.selected.as_ref().map(|n| room_label(n)).unwrap_or_else(||"Conversation".into())).width(ui.available_width()).show_ui(ui,|ui|{
                for name in self.rooms.keys().filter(|r|!self.blocked_chat.contains(*r)){
                    let count=self.unread.get(name).copied().unwrap_or(0);
                    let label=if count>0{format!("{} · {count}",room_label(name))}else{room_label(name)};
                    ui.selectable_value(&mut self.selected,Some(name.clone()),label);
                }
            });
            if previous!=self.selected {self.stop_typing(session);self.draft.clear();self.quote=None;}
            let Some(name)=self.selected.clone() else{return};
            self.unread.remove(&name);
            let mut action=None;
            let mut quote=None;
            if let Some(room)=self.rooms.get(&name){
                ui.label(format!("{} participant(s)",room.users.len()));
                egui::CollapsingHeader::new("Participants").show(ui,|ui|{
                    for user in room.users.values().take(100){
                        ui.label(format!("{} · {}",user.name,availability(user.availability)));
                    }
                });
                ui.separator();
                let height=(ui.available_height()-120.).max(60.);
                egui::ScrollArea::vertical().stick_to_bottom(true).max_height(height).show(ui,|ui|{
                    for line in &room.messages{
                        ui.push_id(&line.id,|ui|{
                            ui.horizontal(|ui|{
                                ui.strong(&line.sender);
                                if line.mine{ui.weak("Moi");}
                            });
                            if let Some(q)=&line.quote{ui.weak(format!("↪ {}",q.excerpt));}
                            ui.label(&line.text);
                            ui.horizontal_wrapped(|ui|{
                                if ui.small_button("Répondre").clicked(){
                                    quote=Some(space::Quote{id:line.id.clone(),excerpt:line.text.chars().take(200).collect(),sender:Some(line.sender.clone())});
                                }
                                let reacted=line.reactions.get("👍").is_some_and(|users|users.contains(&room.self_id));
                                let count=line.reactions.get("👍").map(Vec::len).unwrap_or(0);
                                if ui.small_button(format!("👍 {count}")).clicked(){action=Some(live::Command::Reaction{room:name.clone(),reaction:space::Reaction{message_id:line.id.clone(),emoji:"👍".into(),added:!reacted}});}
                                for (emoji,senders) in &line.reactions{if emoji!="👍"{ui.label(format!("{emoji} {}",senders.len()));}}
                            });
                            ui.separator();
                        });
                    }
                });
                if !room.typing.is_empty(){ui.small("Quelqu'un écrit…");}
            }
            if let Some(action)=action{let _=self.send(session,action);}
            if quote.is_some(){self.quote=quote;}
            if let Some(q)=&self.quote{
                let excerpt=q.excerpt.clone();
                ui.horizontal(|ui|{ui.small(format!("↪ {excerpt}"));if ui.small_button("×").clicked(){self.quote=None;}});
            }
            let response=ui.add(egui::TextEdit::singleline(&mut self.draft).char_limit(4000).hint_text("Message…").desired_width(f32::INFINITY));
            let enter=response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter));
            if response.changed(){
                if self.draft.trim().is_empty(){self.stop_typing(session);}
                else{
                    self.typing_since=Some(Instant::now());
                    if self.last_typing.is_none_or(|t|t.elapsed()>Duration::from_secs(3)){
                        if self.send(session,live::Command::Typing{room:name.clone(),typing:true}){
                            self.typing_room=Some(name.clone());self.last_typing=Some(Instant::now());
                        }
                    }
                }
            }
            if (enter||ui.add_enabled(!self.draft.trim().is_empty(),egui::Button::new("Envoyer")).clicked())&&!self.draft.trim().is_empty(){
                if self.send(session,live::Command::Chat{room:name,text:self.draft.trim().to_owned(),quote:self.quote.clone()}){
                    if self.script_messages.len()<16{self.script_messages.push(self.draft.trim().to_owned());}
                    self.draft.clear();self.quote=None;self.stop_typing(session);response.request_focus();
                }
            }
            if !self.error.is_empty(){ui.label(&self.error);}
        });
    }
}
pub fn availability(value:i32)->&'static str{
    match value{1=>"Disponible",2=>"Silencieux",3=>"Absent",4=>"En réunion",5=>"En réunion",6=>"Sans proximité",7=>"Présentation",8=>"Occupé",9=>"Ne pas déranger",10=>"De retour bientôt",11=>"En réunion",12=>"Écoute",13=>"Son bloqué",14=>"Inactif",_=>"Statut inconnu"}
}
fn room_label(name:&str)->String{
    // Do not assume the internal space name is a human-readable room name.
    let short=name.rsplit('/').next().unwrap_or(name);
    short.chars().take(48).collect()
}
