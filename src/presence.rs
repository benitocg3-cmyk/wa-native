//! Bounded, native room-presence state and explicit follow consent.
use crate::{live, protocol::{self, Position}};
use eframe::egui;
use std::{collections::{BTreeMap,BTreeSet,VecDeque},time::{Duration,Instant}};

const MAX_PEERS:usize=4096;
const MAX_GROUPS:usize=512;
const MAX_MEMBERS:usize=128;
const MAX_INVITES:usize=8;
const REQUEST_TTL:Duration=Duration::from_secs(30);

struct Motion{
    origin:Position,
    target:Position,
    started:Instant,
    duration:Duration,
}
impl Motion{
    fn new(position:Position,now:Instant)->Self{
        Self{origin:position,target:position,started:now,duration:Duration::ZERO}
    }
    fn sample(&self,now:Instant)->(Position,bool){
        let age=now.saturating_duration_since(self.started);
        let active=age<self.duration;
        let t=if active{(age.as_secs_f32()/self.duration.as_secs_f32()).clamp(0.,1.)}else{1.};
        let axis=|a:i32,b:i32| (f64::from(a)+(f64::from(b)-f64::from(a))*f64::from(t)).round() as i32;
        let moving=active||(self.target.moving&&age<Duration::from_millis(500));
        (Position{x:axis(self.origin.x,self.target.x),y:axis(self.origin.y,self.target.y),
            direction:self.target.direction,moving},active)
    }
    fn update(&mut self,position:Position,now:Instant){
        let (origin,_)=self.sample(now);
        let dx=i64::from(position.x)-i64::from(origin.x);
        let dy=i64::from(position.y)-i64::from(origin.y);
        let jump=dx.abs()>256||dy.abs()>256;
        let duration=now.saturating_duration_since(self.started).clamp(Duration::from_millis(40),Duration::from_millis(150));
        self.origin=if jump{position}else{origin};
        self.target=position;
        self.started=now;
        self.duration=if jump||(origin.x==position.x&&origin.y==position.y){Duration::ZERO}else{duration};
    }
}

#[derive(Default)]
pub struct Group {
    pub position:Option<protocol::Point>,
    pub locked:Option<bool>,
    pub size:Option<u32>,
    pub members:BTreeSet<i32>,
}
#[derive(Default)]
pub struct Presence{
    motions:BTreeMap<i32,Motion>,
    pub groups:BTreeMap<i32,Group>,
    pub leader:Option<i32>,
    pub leading:bool,
    followers:BTreeSet<i32>,
    invites:BTreeMap<i32,Instant>,
    last_invite:Option<Instant>,
    pub announcements:VecDeque<protocol::Announcement>,
    pub error:String,
}
impl Presence{
    pub fn enter(&mut self,id:i32,p:Option<Position>,now:Instant){
        if let Some(p)=p{
            if self.motions.len()<MAX_PEERS||self.motions.contains_key(&id){self.motions.insert(id,Motion::new(p,now));}
        }
    }
    pub fn movement(&mut self,id:i32,p:Position,now:Instant){
        if let Some(motion)=self.motions.get_mut(&id){motion.update(p,now);}
        else{self.enter(id,Some(p),now);}
    }
    pub fn position(&self,id:i32,fallback:Position,now:Instant)->(Position,bool){
        self.motions.get(&id).map(|p|p.sample(now)).unwrap_or((fallback,false))
    }
    pub fn leave(&mut self,id:i32){
        self.motions.remove(&id);self.invites.remove(&id);self.followers.remove(&id);
    }
    pub fn group(&mut self,update:protocol::GroupUpdate){
        if !self.groups.contains_key(&update.id)&&self.groups.len()>=MAX_GROUPS{return;}
        let group=self.groups.entry(update.id).or_default();
        if let Some(p)=update.position{group.position=Some(p);}
        if let Some(v)=update.locked{group.locked=Some(v.value);}
        if let Some(v)=update.size{group.size=Some(v.value);}
        if !update.members.is_empty(){group.members=update.members.into_iter().filter(|id|*id>0).take(MAX_MEMBERS).collect();}
    }
    pub fn members(&mut self,update:protocol::GroupMembers){
        if !self.groups.contains_key(&update.id)&&self.groups.len()>=MAX_GROUPS{return;}
        self.groups.entry(update.id).or_default().members=update.members.into_iter().filter(|id|*id>0).take(MAX_MEMBERS).collect();
    }
    pub fn group_gone(&mut self,id:i32){self.groups.remove(&id);}
    pub fn local_group(&self,id:i32)->Option<(i32,&Group)>{
        self.groups.iter().find(|(_,g)|g.members.contains(&id)).map(|(id,g)|(*id,g))
    }
    pub fn receive_invite(&mut self,request:protocol::FollowRequest,own:i32,now:Instant)->bool{
        if request.leader<=0||request.leader==own||self.leading||self.leader.is_some(){return false;}
        if self.invites.len()<MAX_INVITES||self.invites.contains_key(&request.leader){
            // Even force-follow requests are surfaced for explicit consent; movement
            // should never be taken over silently by an untrusted map script.
            let fresh=self.invites.get(&request.leader).is_none_or(|until|*until<=now);
            self.invites.insert(request.leader,now+REQUEST_TTL);return fresh;
        }
        false
    }
    pub fn confirmed(&mut self,link:protocol::FollowLink,own:i32){
        if self.leading&&link.leader==own&&link.follower!=own&&link.follower>0&&self.followers.len()<MAX_MEMBERS{
            self.followers.insert(link.follower);
        }
    }
    pub fn aborted(&mut self,link:protocol::FollowLink,own:i32){
        if self.leader==Some(link.leader)&&(link.follower==0||link.follower==own){self.leader=None;}
        if link.leader==own{if link.follower==0{self.followers.clear();self.leading=false;}else{self.followers.remove(&link.follower);}}
        if link.follower==0||link.follower==own{self.invites.remove(&link.leader);}
    }
    pub fn stop_follow(&mut self,session:&live::Session){
        if self.leader.is_some()||self.leading{
            if let Err(e)=session.command(live::Command::StopFollow(self.leader)){self.error=e;}
        }
        self.leader=None;self.leading=false;self.followers.clear();
    }
    pub fn announcement(&mut self,message:protocol::Announcement){
        while self.announcements.len()>=8{self.announcements.pop_front();}
        self.announcements.push_back(message);
    }
    pub fn update(&mut self,ctx:&egui::Context,now:Instant){
        self.invites.retain(|_,until|*until>now);
        if !self.invites.is_empty(){ctx.request_repaint_after(Duration::from_secs(1));}
    }
    fn send(&mut self,session:&live::Session,c:live::Command)->bool{
        match session.command(c){Ok(())=>true,Err(e)=>{self.error=e;false}}
    }
    pub fn has_invites(&self)->bool{!self.invites.is_empty()}
    pub fn controls(&mut self,ui:&mut egui::Ui,session:&live::Session,peers:&BTreeMap<i32,protocol::Peer>,own:i32){
        let group=self.local_group(own).map(|(_,g)|(g.members.len(),g.locked));
        ui.horizontal_wrapped(|ui|{
            if let Some((count,locked))=group{
                ui.label(format!("Groupe · {count} participant(s)"));
                if let Some(locked)=locked{
                    let label=if locked{"Déverrouiller le groupe"}else{"Verrouiller le groupe"};
                    if ui.button(label).clicked(){self.send(session,live::Command::LockGroup(!locked));}
                }
            }
            if let Some(leader)=self.leader{
                let name=peers.get(&leader).map(|p|p.name.as_str()).unwrap_or("un participant");
                ui.label(format!("Tu suis {name}"));
                if ui.button("Arrêter de suivre").clicked(){self.stop_follow(session);}
            }else if self.leading{
                ui.label(format!("{} personne(s) te suivent",self.followers.len()));
                if ui.button("Arrêter de guider").clicked(){self.stop_follow(session);}
            }else if group.is_some()&&self.last_invite.is_none_or(|t|t.elapsed()>Duration::from_secs(5))
                &&ui.button("Inviter le groupe à me suivre").clicked(){
                if self.send(session,live::Command::InviteFollow){self.leading=true;self.last_invite=Some(Instant::now());}
            }
        });
        let mut action=None;
        for id in self.invites.keys().copied(){
            let name=peers.get(&id).map(|p|p.name.as_str()).unwrap_or("Un participant");
            ui.horizontal_wrapped(|ui|{
                ui.label(format!("{name} t’invite à le suivre"));
                if ui.add_enabled(peers.contains_key(&id),egui::Button::new("Accepter").small()).clicked(){action=Some((id,true));}
                if ui.small_button("Refuser").clicked(){action=Some((id,false));}
            });
        }
        if let Some((id,accepted))=action{
            self.invites.remove(&id);
            if accepted&&self.leader.is_none()&&!self.leading&&peers.contains_key(&id)
                &&self.send(session,live::Command::ConfirmFollow(id)){
                self.leader=Some(id);self.invites.clear();
            }
        }
        if !self.error.is_empty(){ui.small(&self.error);}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn pos(x:i32)->Position{Position{x,y:0,direction:1,moving:true}}
    #[test] fn interpolates_without_extrapolation_and_snaps_teleport(){
        let now=Instant::now();
        let mut p=Motion::new(pos(0),now);
        p.update(pos(10),now+Duration::from_millis(100));
        assert_eq!(p.sample(now+Duration::from_millis(150)).0.x,5);
        assert_eq!(p.sample(now+Duration::from_millis(500)).0.x,10);
        p.update(pos(1000),now+Duration::from_millis(600));
        assert_eq!(p.sample(now+Duration::from_millis(600)).0.x,1000);
    }
    #[test] fn groups_use_server_membership_and_confirmed_lock(){
        let mut p=Presence::default();
        p.group(protocol::GroupUpdate{id:3,locked:Some(protocol::BoolValue{value:true}),..Default::default()});
        assert!(p.local_group(42).is_none());
        p.members(protocol::GroupMembers{id:3,members:vec![42,9]});
        assert_eq!(p.local_group(42).unwrap().1.locked,Some(true));
        p.members(protocol::GroupMembers{id:3,members:vec![9]});
        assert!(p.local_group(42).is_none());
    }
    #[test] fn invitations_do_not_auto_move_and_abort_is_scoped(){
        let mut p=Presence::default();
        p.receive_invite(protocol::FollowRequest{leader:7,forced:true},9,Instant::now());
        assert_eq!(p.leader,None);
        assert!(p.invites.contains_key(&7));
        p.leader=Some(7);
        p.aborted(protocol::FollowLink{leader:7,follower:8},9);
        assert_eq!(p.leader,Some(7));
        p.aborted(protocol::FollowLink{leader:7,follower:0},9);
        assert_eq!(p.leader,None);
    }
}
