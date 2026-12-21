//! Map-declared area behavior. Server permission checks remain authoritative.
use crate::{wam,world::World,live,space};
use std::collections::{BTreeMap,BTreeSet};
use unicode_normalization::{UnicodeNormalization,char::is_combining_mark};

#[derive(Default)]
pub struct Zones{
    pub matrix:BTreeMap<String,bool>,
    meetings:BTreeSet<String>,
    exits:BTreeSet<String>,
    pub imposed:Option<i32>,
    sent_status:Option<i32>,
}
#[derive(Default)]
struct Current{
    matrix:BTreeMap<String,bool>,
    meetings:BTreeSet<String>,
    exits:BTreeSet<String>,
    silent:bool,
}
fn base36(mut x:u32)->String{
    if x==0{return "0".into();}
    let mut result=Vec::new();while x>0{let r=(x%36) as u8;result.push(if r<10{b'0'+r}else{b'a'+r-10});x/=36;}
    result.reverse();String::from_utf8(result).unwrap_or_default()
}
/// Public room identifier convention: signed 32-bit UTF-16 polynomial hash and Latin slug.
fn conference_name(room:&str,name:&str)->String{
    let hash=room.encode_utf16().fold(0i32,|h,c|h.wrapping_mul(31).wrapping_add(c as i32));
    let raw=format!("{}-{name}",base36(hash.unsigned_abs()));
    let mut out=String::new();let mut space=false;
    for c in raw.nfd().filter(|c|!is_combining_mark(*c)).flat_map(char::to_lowercase){
        if c==' '{space=true;continue;}
        if c.is_ascii_lowercase()||c.is_ascii_digit()||c=='-'||c=='_'{
            if space&&!out.is_empty(){out.push('-');}space=false;out.push(c);
        }
    }
    out
}
fn properties(scene:&wam::Scene,room:&str,x:f32,y:f32)->Current{
    let mut c=Current::default();
    for area in scene.areas.iter().filter(|a|a.contains(x,y)&&scene.can_enter(a)).take(128){
        for p in area.properties.iter().take(64){
            let text=|key:&str|p.get(key).and_then(|v|v.as_str()).unwrap_or("");
            match text("type"){
                "silent"=>c.silent=true,
                "livekitRoomProperty"=>{
                    let name=text("roomName");
                    let name=if name.trim().is_empty(){text("id")}else{name};
                    if !name.is_empty()&&name.len()<=256{c.meetings.insert(conference_name(room,name));}
                }
                "matrixRoomPropertyData"=>{
                    if let Some(id)=p.get("serverData").and_then(|v|v.get("matrixRoomId")).and_then(|v|v.as_str()).filter(|id|id.starts_with('!')&&id.len()<=1024){
                        c.matrix.insert(id.to_owned(),p.get("shouldOpenAutomatically").and_then(|v|v.as_bool()).unwrap_or(false));
                    }
                }
                "exit"=>{
                    let target=text("url");
                    if !target.is_empty()&&target.len()<=2048{
                        let area=text("areaName");c.exits.insert(if !area.is_empty(){format!("{target}#{area}")}else{target.to_owned()});
                    }
                }
                _=>{}
            }
        }
    }
    c
}
impl Zones{
    pub fn prime(&mut self,scene:&wam::Scene,room:&str,x:f32,y:f32){
        self.exits=properties(scene,room,x,y).exits;
    }
    /// Reconcile overlapping zones instead of triggering enter actions every frame.
    pub fn update(&mut self,scene:&wam::Scene,room:&str,x:f32,y:f32,status:i32,matrix_ready:bool,session:&live::Session)->(Option<String>,Vec<String>){
        let now=properties(scene,room,x,y);
        for name in self.meetings.difference(&now.meetings).cloned().collect::<Vec<_>>(){
            if session.command(live::Command::ExitArea(name.clone())).is_ok(){self.meetings.remove(&name);}
        }
        for name in now.meetings.difference(&self.meetings).cloned().take(8).collect::<Vec<_>>(){
            if session.command(live::Command::EnterArea(space::Request{name:name.clone(),properties:vec!["cameraState".into(),"microphoneState".into(),"screenSharingState".into()]})).is_ok(){self.meetings.insert(name);}
        }
        self.imposed=if !self.meetings.is_empty(){Some(11)}else if now.silent{Some(2)}else{None};
        let wanted=self.imposed.unwrap_or(status.max(1));
        if self.sent_status!=Some(wanted)&&session.command(live::Command::Availability(wanted)).is_ok(){self.sent_status=Some(wanted);}
        let mut left=Vec::new();
        for name in self.matrix.keys().filter(|id|!now.matrix.contains_key(*id)).cloned().collect::<Vec<_>>(){
            if session.command(live::Command::MatrixAreaLeave(name.clone())).is_ok(){self.matrix.remove(&name);left.push(name);}
        }
        if matrix_ready{
            for (id,open) in now.matrix.iter().filter(|(id,_)|!self.matrix.contains_key(*id)).take(8).map(|(id,open)|(id.clone(),*open)).collect::<Vec<_>>(){
                if session.command(live::Command::MatrixAreaEnter(id.clone())).is_ok(){self.matrix.insert(id,open);}
            }
        }
        let exit=now.exits.difference(&self.exits).next().cloned();self.exits=now.exits;
        (exit,left)
    }
}
pub fn spawn_at(scene:&wam::Scene,world:&World,name:&str)->Option<(i32,i32)>{
    if name.is_empty(){return None;}
    let zone=scene.areas.iter().find(|a|scene.can_enter(a)&&(a.name==name||a.id==name))?;
    let tw=world.tile_width as f32;let th=world.tile_height as f32;
    let x0=(zone.x/tw).floor().clamp(0.,world.width as f32) as i32;
    let y0=(zone.y/th).floor().clamp(0.,world.height as f32) as i32;
    let x1=((zone.x+zone.width)/tw).ceil().clamp(0.,world.width as f32) as i32;
    let y1=((zone.y+zone.height)/th).ceil().clamp(0.,world.height as f32) as i32;
    for y in y0..y1{for x in x0..x1{if world.can_walk(x,y)&&zone.contains((x as f32+0.5)*tw,(y as f32+0.5)*th){return Some((x,y));}}}
    None
}
#[cfg(test)]
mod tests{
    #[test]fn room_prefix(){assert_eq!(super::conference_name("abc","Réunion A"),"22ci-reunion-a");}
    #[test]fn overlapping_area_rules(){
        let a=serde_json::from_str(r#"{"x":0,"y":0,"width":100,"height":100,"properties":[{"type":"silent"},{"type":"matrixRoomPropertyData","serverData":{"matrixRoomId":"!a:example.org"},"shouldOpenAutomatically":true}]}"#).unwrap();
        let b=serde_json::from_str(r#"{"x":80,"y":0,"width":100,"height":100,"properties":[{"type":"exit","url":"/room","areaName":"entry"}]}"#).unwrap();
        let scene=crate::wam::Scene{areas:vec![a,b],..Default::default()};
        let c=super::properties(&scene,"https://wa.example/room",90.,10.);
        assert!(c.silent);assert_eq!(c.matrix.get("!a:example.org"),Some(&true));assert!(c.exits.contains("/room#entry"));
        let c=super::properties(&scene,"https://wa.example/room",110.,10.);assert!(!c.silent);assert!(c.matrix.is_empty());
    }
}
