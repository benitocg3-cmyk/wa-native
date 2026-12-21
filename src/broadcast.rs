//! Map-declared speaker/listener zones and global megaphone configuration.
//! A listener never receives publication permission merely from entering a zone.
use crate::{live,meeting,space,wam};
use serde::Deserialize;
use std::collections::{BTreeMap,BTreeSet};
use unicode_normalization::{UnicodeNormalization,char::is_combining_mark};

#[derive(Default,Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Settings{pub megaphone:Option<Megaphone>,recording:Option<RecordingRights>}
#[derive(Deserialize)]
struct RecordingRights{rights:Option<Vec<String>>,enabled:Option<bool>}
impl Settings{
    pub fn can_record(&self,tags:&[String],global:bool)->bool{
        let matching=|rights:Option<&Vec<String>>|rights.is_none_or(|r|r.is_empty()||r.iter().any(|tag|tags.contains(tag)));
        let record_right=|rights:Option<&Vec<String>>|tags.iter().any(|t|t=="admin")||matching(rights);
        if !record_right(self.recording.as_ref().and_then(|r|r.rights.as_ref())){return false;}
        if global{
            let Some(m)=self.megaphone.as_ref().filter(|m|m.enabled)else{return false;};
            let Some(rec)=m.recording.as_ref().filter(|r|r.enabled==Some(true))else{return false;};
            matching(m.rights.as_ref())&&record_right(rec.rights.as_ref())
        }else{true}
    }
}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Megaphone{
    enabled:bool,title:Option<String>,scope:Option<String>,rights:Option<Vec<String>>,audience_video_feedback_activated:Option<bool>,recording:Option<RecordingRights>,
}
fn slug(name:&str)->String{
    let filtered:String=name.nfd().filter(|c|!is_combining_mark(*c)).flat_map(char::to_lowercase)
        .filter(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||matches!(c,'-'|'_'|' ')).collect();
    filtered.split_whitespace().collect::<Vec<_>>().join("-")
}
#[derive(Clone,Copy,PartialEq,Eq)]
struct Role{speaker:bool,feedback:bool,global:bool,can_host:bool,chat:bool,hand:bool,allow_talking:bool}
impl Role{fn filter(self)->i32{if self.feedback{2}else{1}}}
fn field<'a>(p:&'a serde_json::Value,k:&str)->&'a str{p.get(k).and_then(|v|v.as_str()).unwrap_or("")}
fn flag(p:&serde_json::Value,k:&str,default:bool)->bool{p.get(k).and_then(|v|v.as_bool()).unwrap_or(default)}
fn global(scene:&wam::Scene,room:&str)->Option<(String,Role)>{
    let config=scene.settings.megaphone.as_ref().filter(|m|m.enabled)?;
    let scope=config.scope.as_deref()?;
    let title=config.title.as_deref().unwrap_or("undefined");
    if title.len()>256{return None;}
    let url=url::Url::parse(room).ok()?;
    let authority=match url.port(){Some(port)=>format!("{}:{port}",url.host_str()?),None=>url.host_str()?.into()};
    let raw=format!("{}/megaphone-{title}",if scope=="ROOM"{room.strip_prefix("https://").or_else(||room.strip_prefix("http://")).unwrap_or(room)}else{authority.as_str()});
    let name=slug(&raw.replace('/',"-"));if name.is_empty()||name.len()>1024{return None;}
    let can_host=config.rights.as_ref().is_none_or(|rights|rights.is_empty()||rights.iter().any(|r|scene.tags.contains(r)));
    Some((name,Role{speaker:false,feedback:config.audience_video_feedback_activated.unwrap_or(false),global:true,can_host,chat:false,hand:true,allow_talking:true}))
}
fn local(scene:&wam::Scene,position:(f32,f32))->BTreeMap<String,Role>{
    let mut desired=BTreeMap::new();
    for area in scene.areas.iter().filter(|a|a.contains(position.0,position.1)&&scene.can_enter(a)).take(128){
        for p in area.properties.iter().take(64){
            let mut role=Role{speaker:false,feedback:false,global:false,can_host:false,chat:flag(p,"chatEnabled",false),hand:true,allow_talking:false};
            let name=match field(p,"type"){
                "speakerMegaphone"=>{role.speaker=true;role.can_host=true;role.feedback=flag(p,"seeAttendees",false);field(p,"name")}
                "listenerMegaphone"=>{
                    let id=field(p,"speakerZoneName");
                    let Some(speaker)=scene.areas.iter().find(|a|a.id==id).and_then(|a|a.properties.iter().find(|p|field(p,"type")=="speakerMegaphone"))else{continue;};
                    role.feedback=flag(speaker,"seeAttendees",false);role.hand=flag(p,"raiseHandEnabled",true);role.allow_talking=flag(p,"allowTalking",false);
                    field(speaker,"name")
                }
                _=>continue,
            };
            let name=slug(name);if name.is_empty()||name.len()>1024{continue;}
            if desired.len()<8||desired.contains_key(&name){
                if !desired.get(&name).is_some_and(|old:&Role|old.speaker){desired.insert(name,role);}
            }
        }
    }
    desired
}
#[derive(Default)]
pub struct Broadcasts{
    desired:BTreeMap<String,Role>,requested:BTreeMap<String,i32>,sent:BTreeMap<String,(bool,bool)>,
    global_requested:bool,global_name:Option<String>,global_can_host:bool,departing:BTreeSet<String>,
}
impl Broadcasts{
    pub fn update(&mut self,scene:&wam::Scene,room:&str,position:(f32,f32),meetings:&meeting::Meetings,rooms:&BTreeMap<String,space::Conversation>,session:&live::Session){
        let mut desired=local(scene,position);
        self.global_name=None;self.global_can_host=false;
        if let Some((name,mut role))=global(scene,room){
            self.global_name=Some(name.clone());self.global_can_host=role.can_host;
            if !role.can_host{self.global_requested=false;}
            role.speaker=self.global_requested&&role.can_host;
            desired.entry(name).or_insert(role);
        }else{self.global_requested=false;}
        for name in self.requested.keys().filter(|name|desired.get(*name).is_none_or(|role|Some(role.filter())!=self.requested.get(*name).copied())).cloned().collect::<Vec<_>>(){
            if session.command(live::Command::ExitArea(name.clone())).is_ok(){self.requested.remove(&name);self.sent.remove(&name);self.departing.insert(name);}
        }
        for (name,role) in &desired{
            if !self.requested.contains_key(name){
                let mut properties=vec!["screenSharingState".into(),"cameraState".into(),"microphoneState".into(),"megaphoneState".into()];
                if role.feedback{properties.push("attendeesState".into());}
                if session.command(live::Command::EnterBroadcast{request:space::Request{name:name.clone(),properties},filter:role.filter(),global:role.global}).is_ok(){
                    self.requested.insert(name.clone(),role.filter());
                }
            }
            if let Some(conversation)=rooms.get(name){
                let speaker=role.speaker||meetings.floor(name);
                let attendees=role.feedback&&!speaker&&conversation.users.values().any(|u|u.id!=conversation.self_id&&u.megaphone);
                let wanted=(speaker,attendees);
                if self.sent.get(name)!=Some(&wanted)&&session.command(live::Command::BroadcastState{room:name.clone(),speaker,attendees}).is_ok(){self.sent.insert(name.clone(),wanted);}
            }else{self.sent.remove(name);}
        }
        self.desired=desired;
    }
    pub fn closed(&mut self,room:&str){self.sent.remove(room);self.departing.remove(room);}
    pub fn imposed(&self)->Option<i32>{
        if self.desired.values().any(|r|r.speaker&&!r.global){Some(7)}
        else if self.desired.values().any(|r|!r.global&&!r.allow_talking){Some(12)}
        else{None}
    }
    pub fn blocked_chat(&self)->BTreeSet<String>{self.desired.iter().filter(|(_,r)|!r.chat).map(|(name,_)|name.clone()).chain(self.departing.iter().cloned()).collect()}
    pub fn is_broadcast(&self,room:&str)->bool{self.desired.contains_key(room)}
    pub fn host(&self,room:&str)->bool{self.desired.get(room).is_some_and(|r|r.speaker)}
    pub fn hand_allowed(&self,room:&str)->bool{self.desired.get(room).is_none_or(|r|r.hand&&!r.speaker)}
    pub fn permissions(&self,room:&str,meetings:&meeting::Meetings)->Option<(bool,bool,bool)>{
        let Some(role)=self.desired.get(room)else{return self.departing.contains(room).then_some((false,false,false));};
        let speaker=role.speaker||meetings.floor(room);
        Some((speaker,speaker||role.feedback&&self.sent.get(room).is_some_and(|(_,a)|*a),speaker))
    }
    pub fn ui(&mut self,ui:&mut eframe::egui::Ui){
        if self.global_name.is_some()&&self.global_can_host{
            if ui.button(if self.global_requested{"Arrêter le mégaphone"}else{"Mégaphone"}).clicked(){self.global_requested=!self.global_requested;}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn listener_uses_speaker_id_and_filter(){
        let mut scene=wam::Scene::default();
        scene.areas.push(serde_json::from_str(r#"{"id":"speaker","x":0,"y":0,"width":32,"height":32,"properties":[{"type":"speakerMegaphone","name":"Salle Démo","seeAttendees":true}]}"#).unwrap());
        scene.areas.push(serde_json::from_str(r#"{"id":"listener","x":32,"y":0,"width":32,"height":32,"properties":[{"type":"listenerMegaphone","speakerZoneName":"speaker","raiseHandEnabled":false}]}"#).unwrap());
        let host=local(&scene,(3.,3.));let listener=local(&scene,(35.,3.));
        assert!(host["salle-demo"].speaker);assert!(!listener["salle-demo"].speaker);assert_eq!(listener["salle-demo"].filter(),2);assert!(!listener["salle-demo"].hand);
    }
}
