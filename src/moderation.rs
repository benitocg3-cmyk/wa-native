//! Native moderation of a visible participant, using the official room
//! protocol. Account bans never include IP addresses and admin rights are
//! rechecked at submit time. No action without explicit confirmation.
use crate::{invitations,live,protocol};
use eframe::egui;
use std::time::{Duration,Instant};

#[derive(Clone,Copy,PartialEq,Eq)]
enum Action{Report,Kick,Ban}
#[derive(Clone,Copy,Default)]
pub struct Permissions{pub report:bool,pub kick:bool,pub ban:bool}
impl Permissions{
    pub fn any(self)->bool{self.report||self.kick||self.ban}
    fn permits(self,action:Action)->bool{match action{Action::Report=>self.report,Action::Kick=>self.kick,Action::Ban=>self.ban}}
}
struct Target{uuid:String,name:String,action:Option<Action>,reason:String,confirmed:bool}
#[derive(Default)]
pub struct Moderation{target:Option<Target>,notice:Option<(String,Instant)>}
fn bounded(value:&str,limit:usize)->String{
    value.chars().filter(|c|!c.is_control()||*c=='\n').take(limit).collect()
}
impl Moderation{
    pub fn clear(&mut self){*self=Self::default();}
    pub fn open(&mut self,uuid:String,name:String){
        if invitations::valid_uuid(&uuid){
            self.target=Some(Target{uuid,name:bounded(&name,80).trim().to_owned(),action:None,reason:String::new(),confirmed:false});
        }
    }
    pub fn ui(&mut self,ctx:&egui::Context,permissions:Permissions,session:&live::Session){
        let now=Instant::now();
        if !permissions.any(){self.target=None;}
        let mut close=false;let mut outgoing=None;
        if let Some(target)=&mut self.target{
            if target.action.is_some_and(|action|!permissions.permits(action)){target.action=None;target.reason.clear();target.confirmed=false;}
            let mut open=true;
            egui::Window::new(format!("Modérer · {}",target.name)).id(egui::Id::new("native-moderation"))
                .open(&mut open).collapsible(false).resizable(false).default_width(340.).show(ctx,|ui|{
                    if let Some(action)=target.action{
                        if ui.small_button("Retour").clicked(){target.action=None;target.reason.clear();target.confirmed=false;return;}
                        let (label,hint)=match action{
                            Action::Report=>("Signaler le participant","Le commentaire est transmis aux modérateurs de l’instance."),
                            Action::Kick=>("Expulser de la salle","Le participant sera déconnecté de cette salle. Il pourra normalement revenir."),
                            Action::Ban=>("Bannir le compte","Le serveur peut bloquer son accès au monde. L’adresse IP ne sera pas bannie."),
                        };
                        ui.strong(label);ui.label(hint);
                        ui.label("Motif");
                        ui.add(egui::TextEdit::multiline(&mut target.reason).desired_width(f32::INFINITY).desired_rows(4).char_limit(2000));
                        if action!=Action::Report{ui.checkbox(&mut target.confirmed,"Je confirme cette mesure de modération.");}
                        let reason=bounded(&target.reason,2000).trim().to_owned();
                        let allowed=permissions.permits(action)&&!reason.is_empty()&&(action==Action::Report||target.confirmed);
                        ui.horizontal(|ui|{
                            if ui.button("Annuler").clicked(){close=true;}
                            if ui.add_enabled(allowed,egui::Button::new("Confirmer")).clicked(){
                                outgoing=Some(match action{
                                    Action::Report=>live::Command::ReportPlayer(protocol::ReportPlayer{reported_user_uuid:target.uuid.clone(),report_comment:reason}),
                                    Action::Kick|Action::Ban=>live::Command::BanPlayer(protocol::BanPlayer{
                                        ban_user_uuid:target.uuid.clone(),ban_user_name:target.name.clone(),kick:action==Action::Kick,reason,by_ip:false,
                                    }),
                                });
                            }
                        });
                    }else{
                        for (action,label) in [(Action::Report,"Signaler"),(Action::Kick,"Expulser de la salle"),(Action::Ban,"Bannir le compte")]{
                            if permissions.permits(action)&&ui.button(label).clicked(){target.action=Some(action);target.reason.clear();target.confirmed=false;}
                        }
                    }
                });
            if !open{close=true;}
        }
        if let Some(command)=outgoing{
            let result=session.command(command);
            if result.is_ok(){close=true;}
            self.notice=Some((if result.is_ok(){"Demande de modération envoyée au serveur.".into()}else{"Impossible de transmettre la demande.".into()},now+Duration::from_secs(8)));
        }
        if close{self.target=None;}
        if self.notice.as_ref().is_some_and(|(_,until)|now>=*until){self.notice=None;}
        if let Some((notice,until))=&self.notice{
            ctx.request_repaint_after(until.saturating_duration_since(now));
            egui::Window::new("Modération").id(egui::Id::new("moderation-feedback"))
                .anchor(egui::Align2::CENTER_TOP,egui::vec2(0.,54.)).collapsible(false).resizable(false).title_bar(false).show(ctx,|ui|{ui.label(notice);});
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn reporting_does_not_grant_admin_actions(){
        let p=Permissions{report:true,kick:false,ban:false};
        assert!(p.permits(Action::Report));assert!(!p.permits(Action::Kick));assert!(!p.permits(Action::Ban));
        let p=Permissions{report:false,kick:true,ban:false};
        assert!(p.permits(Action::Kick));assert!(!p.permits(Action::Ban));
        assert_eq!(bounded("test\u{0000}",10),"test");
    }
}
