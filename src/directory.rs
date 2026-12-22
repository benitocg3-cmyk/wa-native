//! Server-backed world room and member directory. No continuous presence polling,
//! thumbnails or global member cache; one explicit query and one bounded result.
use crate::{live,space,protocol::Empty};
use eframe::egui;
use prost::Message;
use std::time::{Duration,Instant};
#[derive(Clone,PartialEq,Message)]
pub struct Text{#[prost(string,tag="1")] pub text:String}
#[derive(Clone,PartialEq,Message)]
pub struct Member{
    #[prost(string,tag="1")] pub id:String,
    #[prost(string,optional,tag="2")] pub name:Option<String>,
    #[prost(string,optional,tag="4")] pub card:Option<String>,
    #[prost(string,optional,tag="5")] pub chat_id:Option<String>,
}
#[derive(Clone,PartialEq,Message)]
pub struct Members{#[prost(message,repeated,tag="1")] pub members:Vec<Member>}
#[derive(Clone,PartialEq,Message)]
pub struct MemberAnswer{#[prost(message,optional,tag="1")] pub member:Option<Member>}
#[derive(Clone,PartialEq,Message)]
pub struct Room{
    #[prost(string,tag="1")] pub name:String,
    #[prost(string,tag="2")] pub url:String,
    #[prost(string,optional,tag="4")] pub description:Option<String>,
}
#[derive(Clone,PartialEq,Message)]
pub struct Rooms{#[prost(message,repeated,tag="1")] pub rooms:Vec<Room>}
#[derive(Clone)]
pub enum Request{Rooms,Search(String),Member(String)}
pub enum Reply{Rooms(Vec<Room>),Members(Vec<Member>),Member(Member)}
fn short(s:&str,n:usize)->String{s.chars().filter(|c|!c.is_control()).take(n).collect()}
fn clean_member(mut m:Member)->Option<Member>{
    if m.id.is_empty()||m.id.len()>256||m.id.chars().any(char::is_control){return None;}
    m.name=m.name.map(|s|short(&s,96));
    m.card=m.card.filter(|s|s.len()<=2048&&crate::network::validated_url(s).is_ok());
    m.chat_id=m.chat_id.filter(|s|s.len()<=1024&&s.starts_with('@')&&!s.chars().any(char::is_control));
    Some(m)
}
impl Request{
    pub fn query(&self)->Option<space::QueryKind>{
        match self{
            Self::Rooms=>Some(space::QueryKind::DirectoryRooms(Empty{})),
            Self::Search(s) if (2..=256).contains(&s.len())&&s.trim().len()>=2=>Some(space::QueryKind::DirectorySearch(Text{text:s.trim().into()})),
            Self::Member(s) if !s.is_empty()&&s.len()<=256&&!s.chars().any(char::is_control)=>Some(space::QueryKind::DirectoryMember(Text{text:s.clone()})),
            _=>None,
        }
    }
    pub fn answer(self,kind:Option<space::AnswerKind>)->Result<Reply,String>{
        match (self,kind){
            (Self::Rooms,Some(space::AnswerKind::DirectoryRooms(a)))=>Ok(Reply::Rooms(a.rooms.into_iter().take(256).filter_map(|mut r|{
                if r.url.len()>2048||crate::network::validated_url(&r.url).ok()?.query().is_some(){return None;}
                r.name=short(&r.name,96);r.description=r.description.map(|s|short(&s,240));Some(r)
            }).collect())),
            (Self::Search(_),Some(space::AnswerKind::DirectorySearch(a)))=>Ok(Reply::Members(a.members.into_iter().take(128).filter_map(clean_member).collect())),
            (Self::Member(id),Some(space::AnswerKind::DirectoryMember(a)))=>a.member.and_then(clean_member).filter(|m|m.id==id).map(Reply::Member).ok_or("Fiche membre indisponible.".into()),
            (_,Some(space::AnswerKind::Error(e)))=>Err(short(&e.message,180)),
            _=>Err("Annuaire non disponible sur cette instance.".into()),
        }
    }
}
#[derive(Default)]
pub struct Directory{
    pub visible:bool,rooms_tab:bool,query:String,filter:String,
    members:Vec<Member>,rooms:Vec<Room>,member:Option<Member>,
    pending:Option<(u64,Instant)>,sequence:u64,status:String,
    fetch_rooms:bool,fetch_member:Option<String>,
}
pub enum Action{Travel(String),Chat(String),Invite(String)}
impl Directory{
    pub fn open_rooms(&mut self){self.visible=true;self.rooms_tab=true;if self.rooms.is_empty(){self.fetch_rooms=true;}}
    pub fn open_member(&mut self,id:String){self.visible=true;self.rooms_tab=false;self.member=None;self.fetch_member=Some(id);}
    pub fn open_people(&mut self){self.visible=true;self.rooms_tab=false;}
    fn send(&mut self,query:Request,session:&live::Session){
        if self.pending.is_some(){return;}
        self.sequence=self.sequence.wrapping_add(1);let id=self.sequence;
        match session.command(live::Command::Directory{request:id,query}){
            Ok(())=>{self.pending=Some((id,Instant::now()));self.status="Recherche…".into();}
            Err(e)=>self.status=e,
        }
    }
    pub fn result(&mut self,id:u64,result:Result<Reply,String>){
        if !self.pending.is_some_and(|(r,_)|id==r){return;}
        self.pending=None;
        match result{
            Ok(Reply::Rooms(rooms))=>{self.status=format!("{} salons",rooms.len());self.rooms=rooms;}
            Ok(Reply::Members(members))=>{self.status=format!("{} contacts",members.len());self.members=members;self.member=None;}
            Ok(Reply::Member(member))=>{self.status.clear();self.member=Some(member);}
            Err(e)=>self.status=e,
        }
    }
    pub fn ui(&mut self,ctx:&egui::Context,room:&str,people:bool,chat:bool,session:&live::Session)->Option<Action>{
        if self.pending.is_some_and(|(_,at)|at.elapsed()>Duration::from_secs(21)){self.pending=None;self.status="Aucune réponse de l’annuaire.".into();}
        if !self.visible{return None;}
        if !people{self.rooms_tab=true;self.fetch_member=None;self.member=None;self.members.clear();}
        if self.pending.is_none(){
            if let Some(id)=self.fetch_member.take(){self.send(Request::Member(id),session);}
            else if self.fetch_rooms{self.fetch_rooms=false;self.send(Request::Rooms,session);}
        }
        if self.pending.is_some(){ctx.request_repaint_after(Duration::from_millis(250));}
        let mut open=true;let mut request=None;let mut action=None;let mut card=None;let mut back=false;
        egui::Window::new("Annuaire du monde").id(egui::Id::new("world-directory")).open(&mut open).default_width(420.).show(ctx,|ui|{
            ui.horizontal(|ui|{
                if people&&ui.selectable_label(!self.rooms_tab,"Contacts").clicked(){self.rooms_tab=false;}
                if ui.selectable_label(self.rooms_tab,"Salons").clicked(){self.rooms_tab=true;if self.rooms.is_empty(){self.fetch_rooms=true;}}
            });
            ui.separator();
            if self.rooms_tab{
                ui.horizontal(|ui|{
                    ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filtrer les salons").char_limit(96));
                    if ui.add_enabled(self.pending.is_none(),egui::Button::new("Actualiser")).clicked(){request=Some(Request::Rooms);}
                });
                let q=self.filter.trim().to_lowercase();
                egui::ScrollArea::vertical().max_height(380.).show(ui,|ui|{
                    for r in self.rooms.iter().filter(|r|r.name.to_lowercase().contains(&q)||r.description.as_ref().is_some_and(|s|s.to_lowercase().contains(&q))){
                        ui.horizontal_wrapped(|ui|{
                            ui.strong(if r.name.is_empty(){"Salon"}else{r.name.as_str()});
                            if r.url==room{ui.small("Salon actuel");}
                            else if ui.button("Rejoindre").clicked(){action=Some(Action::Travel(r.url.clone()));}
                        });
                        if let Some(s)=&r.description{ui.small(s);}
                        ui.separator();
                    }
                });
            }else{
                ui.horizontal(|ui|{
                    let edit=ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Nom ou adresse e-mail").char_limit(80));
                    let enabled=self.pending.is_none()&&self.query.trim().len()>=2;
                    if ui.add_enabled(enabled,egui::Button::new("Rechercher")).clicked()||(enabled&&edit.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter))){
                        request=Some(Request::Search(self.query.trim().into()));self.member=None;self.members.clear();
                    }
                });
                if let Some(m)=&self.member{
                    ui.group(|ui|{
                        ui.strong(m.name.as_deref().unwrap_or("Contact"));
                        if let Some(url)=&m.card{if ui.button("Carte de visite").clicked(){card=Some(url.clone());}}
                        if ui.button("Inviter à rejoindre (dans la salle)").clicked(){action=Some(Action::Invite(m.id.clone()));}
                        if chat{if let Some(id)=&m.chat_id{if ui.button("Message privé").clicked(){action=Some(Action::Chat(id.clone()));}}}
                        if ui.small_button("Retour aux résultats").clicked(){back=true;}
                    });
                }
                egui::ScrollArea::vertical().max_height(320.).show(ui,|ui|{
                    for m in &self.members{
                        ui.horizontal(|ui|{
                            ui.label(m.name.as_deref().unwrap_or("Contact"));
                            if ui.add_enabled(self.pending.is_none(),egui::Button::new("Consulter")).clicked(){request=Some(Request::Member(m.id.clone()));self.member=None;}
                        });ui.separator();
                    }
                });
            }
            if self.pending.is_some(){ui.spinner();}
            if !self.status.is_empty(){ui.small(&self.status);}
        });
        if back{self.member=None;}
        if let Some(req)=request{self.send(req,session);}
        if let Some(card)=card{if let Ok(url)=crate::network::validated_url(&card){if let Err(e)=crate::auth::launch(&url){self.status=e;}}}
        self.visible=open&&action.is_none();
        if !self.visible{self.member=None;self.members.clear();self.rooms.clear();self.query.clear();self.filter.clear();self.pending=None;self.fetch_member=None;self.fetch_rooms=false;}
        action
    }
}
#[cfg(test)]
mod tests{
    #[test]fn bounds_and_identity(){
        use super::*;
        assert!(Request::Search("a".into()).query().is_none());
        let reply=Request::Member("one".into()).answer(Some(space::AnswerKind::DirectoryMember(MemberAnswer{member:Some(Member{id:"two".into(),..Default::default()})})));
        assert!(reply.is_err());
        let rooms=Rooms{rooms:vec![Room{name:"A".into(),url:"https://wa.example/a?token=x".into(),description:None},Room{name:"B".into(),url:"https://wa.example/b".into(),description:None}]};
        assert!(matches!(Request::Rooms.answer(Some(space::AnswerKind::DirectoryRooms(rooms))),Ok(Reply::Rooms(r)) if r.len()==1));
    }
}
