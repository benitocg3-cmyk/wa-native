//! Native meeting requests (official room protocol), explicit accept/decline,
//! bounded anti-spam log and transient feedback. No media capture on acceptance.
use crate::{live,network,protocol};
use eframe::egui;
use std::{collections::VecDeque,time::{Duration,Instant}};
const WINDOW:Duration=Duration::from_secs(600);
const MAX_TOTAL:usize=50;
const MAX_TARGET:usize=3;
const INVITE_LIFE:Duration=Duration::from_secs(120);

pub(crate) fn valid_uuid(id:&str)->bool{!id.is_empty()&&id.len()<=256&&!id.chars().any(char::is_control)}
pub(crate) fn valid_room(room:&str)->bool{
    room.len()<=2048&&network::validated_url(room).is_ok_and(|url|url.query().is_none()&&url.fragment().is_none())
}
fn display_name(name:&str)->String{
    let name:String=name.chars().filter(|c|!c.is_control()).take(80).collect();
    if name.trim().is_empty(){"Un participant".into()}else{name}
}
#[derive(Default)]
pub struct Invitations{
    incoming:Option<(protocol::MeetingRequestReceived,Instant)>,
    sent:VecDeque<(Instant,String)>,
    notice:Option<(String,Instant)>,
}
impl Invitations{
    pub fn clear(&mut self){self.incoming=None;self.notice=None;}
    pub fn close_incoming(&mut self){self.incoming=None;}
    pub fn peer_left(&mut self,id:i32){
        if self.incoming.as_ref().is_some_and(|(m,_)|m.sender_user_id==Some(id)){self.close_incoming();}
    }
    fn note(&mut self,text:String,now:Instant){self.notice=Some((text,now+Duration::from_secs(7)));}
    fn allowed(&mut self,uuid:&str,now:Instant)->bool{
        self.sent.retain(|(at,_)|now.saturating_duration_since(*at)<WINDOW);
        self.sent.len()<MAX_TOTAL&&self.sent.iter().filter(|(_,id)|id==uuid).count()<MAX_TARGET
    }
    pub fn request(&mut self,uuid:String,local_id:Option<i32>,session:&live::Session){
        let now=Instant::now();
        if !valid_uuid(&uuid){self.note("Participant indisponible.".into(),now);return;}
        if !self.allowed(&uuid,now){self.limit();return;}
        if session.command(live::Command::MeetingInvite(protocol::MeetingRequest{receiver_user_uuid:uuid.clone(),receiver_user_id:local_id.filter(|id|*id>0)})).is_ok(){
            self.sent.push_back((now,uuid));self.note("Invitation transmise au serveur.".into(),now);
        }else{self.note("Impossible d’envoyer l’invitation.".into(),now);}
    }
    pub fn receive(&mut self,mut msg:protocol::MeetingRequestReceived)->bool{
        if !valid_uuid(&msg.sender_user_uuid)||!valid_room(&msg.sender_play_uri){return false;}
        msg.sender_name=display_name(&msg.sender_name);
        msg.sender_user_id=msg.sender_user_id.filter(|id|*id>0);
        let fresh=self.incoming.as_ref().is_none_or(|(old,_)|old.sender_user_uuid!=msg.sender_user_uuid);
        self.incoming=Some((msg,Instant::now()+INVITE_LIFE));fresh
    }
    pub fn result(&mut self,msg:protocol::MeetingResponseReceived){
        if msg.accepted{self.sent.clear();}
        self.note(format!("{} a {} ton invitation.",display_name(&msg.responder_name),if msg.accepted{"accepté"}else{"refusé"}),Instant::now());
    }
    pub fn limit(&mut self){self.note("Limite d’invitations atteinte. Réessaie plus tard.".into(),Instant::now());}
    pub fn ui(&mut self,ctx:&egui::Context,session:&live::Session){
        let now=Instant::now();
        if self.incoming.as_ref().is_some_and(|(_,until)|now>=*until){self.close_incoming();}
        if let Some((request,until))=&self.incoming{
            ctx.request_repaint_after(until.saturating_duration_since(now));
            let mut answer=None;
            egui::Window::new("Invitation à rejoindre").id(egui::Id::new("meeting-invite-native"))
                .anchor(egui::Align2::RIGHT_TOP,egui::vec2(-16.,50.)).collapsible(false).resizable(false).default_width(260.).show(ctx,|ui|{
                    ui.label(format!("{} t’invite à le rejoindre.",request.sender_name));
                    ui.horizontal(|ui|{
                        if ui.button("Accepter").clicked(){answer=Some(true);}
                        if ui.button("Refuser").clicked(){answer=Some(false);}
                    });
                    ui.weak("Ton micro et ta caméra ne seront pas activés par cette invitation.");
                });
            if let Some(accept)=answer{
                if session.command(live::Command::MeetingAnswer{accept,request:request.clone()}).is_ok(){
                    self.close_incoming();
                    if accept{self.note("Invitation acceptée · position demandée au serveur…".into(),now);}
                    else{self.note("Invitation refusée.".into(),now);}
                }else{self.note("Impossible d’envoyer la réponse.".into(),now);}
            }
        }
        if self.notice.as_ref().is_some_and(|(_,until)|now>=*until){self.notice=None;}
        if let Some((notice,until))=&self.notice{
            ctx.request_repaint_after(until.saturating_duration_since(now));
            egui::Window::new("Invitation").id(egui::Id::new("meeting-feedback-native"))
                .anchor(egui::Align2::RIGHT_BOTTOM,egui::vec2(-14.,-64.)).collapsible(false).resizable(false).title_bar(false).show(ctx,|ui|{
                    ui.label(notice);
                });
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn invite_limits_are_bounded_and_expire(){
        let mut inbox=Invitations::default();let now=Instant::now();
        for _ in 0..MAX_TARGET{assert!(inbox.allowed("one",now));inbox.sent.push_back((now,"one".into()));}
        assert!(!inbox.allowed("one",now));assert!(inbox.allowed("two",now));
        assert!(inbox.allowed("one",now+WINDOW));
        for n in 0..MAX_TOTAL{inbox.sent.push_back((now+WINDOW,n.to_string()));}
        assert!(!inbox.allowed("new",now+WINDOW));
    }
    #[test]fn incoming_requires_safe_destination_and_explicit_valid_sender(){
        let mut inbox=Invitations::default();
        let mut msg=protocol::MeetingRequestReceived{sender_user_uuid:"alice".into(),sender_play_uri:"https://play.example/@/world/room".into(),sender_name:"Alice".into(),sender_user_id:Some(5)};
        assert!(inbox.receive(msg.clone()));assert!(!inbox.receive(msg.clone()));inbox.peer_left(5);assert!(inbox.incoming.is_none());
        msg.sender_play_uri="https://play.example/@/world/room?token=secret".into();assert!(!inbox.receive(msg));
    }
}
