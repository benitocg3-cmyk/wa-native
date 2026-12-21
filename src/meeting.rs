//! Server-owned interaction state. The room server sends RFC 6902 deltas.
//! Keep only the small slices needed for the controls below; reject an invalid
//! delta rather than displaying an optimistic or fabricated server state.
use eframe::egui;
use prost::Message;
use serde_json::{Value,json};
use std::{collections::BTreeMap,time::{Duration,Instant}};

#[derive(Clone,PartialEq,Message)]
pub struct Patch{#[prost(string,tag="1")]pub room:String,#[prost(string,tag="2")]pub patch:String}
#[derive(Clone,PartialEq,Message)]
pub struct Query{#[prost(string,tag="1")]pub room:String,#[prost(message,optional,tag="2")]pub query:Option<StateQuery>}
#[derive(Clone,PartialEq,Message)]
pub struct StateQuery{#[prost(oneof="Action",tags="1")]pub action:Option<Action>}
#[derive(Clone,PartialEq,prost::Oneof)]
pub enum Action{#[prost(message,tag="1")]RaiseHand(RaiseHand)}
#[derive(Clone,PartialEq,Message)]
pub struct RaiseHand{#[prost(bool,tag="1")]pub raised:bool}

const MAX_PATCH:usize=1024*1024;
const MAX_STATE:usize=96*1024;
#[derive(Default)]
struct State{own:String,data:Option<Value>,pending:Option<(bool,Instant)>,notice:String}
#[derive(Default)]
pub struct Meetings{rooms:BTreeMap<String,State>}
impl Meetings{
    pub fn open(&mut self,room:String,own:String){
        if self.rooms.len()<24||self.rooms.contains_key(&room){self.rooms.insert(room,State{own,..Default::default()});}
    }
    pub fn close(&mut self,room:&str){self.rooms.remove(room);}
    pub fn patch(&mut self,event:Patch){
        if let Some(state)=self.rooms.get_mut(&event.room){
            if event.patch.len()>MAX_PATCH{state.data=None;return;}
            if let Some(data)=apply(state.data.as_ref(),&event.patch){
                state.data=Some(data);state.notice.clear();
                if let Some((wanted,_))=state.pending{if state.raised()==wanted{state.pending=None;}}
            }else{state.data=None;state.pending=None;state.notice="État de réunion non synchronisé.".into();}
        }
    }
    pub fn result(&mut self,room:&str,ok:bool){
        if let Some(state)=self.rooms.get_mut(room){
            if !ok{state.pending=None;state.notice="Commande de prise de parole refusée.".into();}
        }
    }
    pub fn ui(&mut self,ui:&mut egui::Ui,room:Option<&str>,allow:bool,session:&crate::live::Session){
        let Some(room)=room else{return;};let Some(state)=self.rooms.get_mut(room)else{return;};
        let Some(data)=state.data.as_ref()else{return;};
        // This release implements proximity / regular meetings, not the
        // special floor-promotion transport of megaphone audiences.
        if data.get("kind").and_then(Value::as_str).is_some_and(|k|!matches!(k,"bubble"|"area")){return;}
        let raised=state.raised();
        let recording=data.pointer("/recording/recording").and_then(Value::as_bool)==Some(true);
        let hands=data.get("raisedHands").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        if state.pending.is_some_and(|(_,at)|at.elapsed()>Duration::from_secs(12)){state.pending=None;state.notice="Aucune confirmation du serveur.".into();}
        if state.pending.is_some(){ui.ctx().request_repaint_after(Duration::from_millis(250));}
        if recording{ui.colored_label(egui::Color32::LIGHT_RED,"Enregistrement en cours");}
        if allow||raised{
            if ui.add_enabled(state.pending.is_none(),egui::Button::new(if raised{"Baisser la main"}else{"Lever la main"}).selected(raised)).clicked(){
                match session.command(crate::live::Command::RaiseHand{room:room.to_owned(),raised:!raised}){
                    Ok(())=>{state.pending=Some((!raised,Instant::now()));state.notice.clear();}
                    Err(e)=>state.notice=e,
                }
            }
        }
        if hands>0{
            ui.menu_button(format!("Mains levées · {hands}"),|ui|{
                if let Some(entries)=data.get("raisedHands").and_then(Value::as_array){
                    for entry in entries.iter().take(128){
                        let name=entry.get("name").and_then(Value::as_str).unwrap_or("Participant");
                        let own=entry.get("spaceUserId").and_then(Value::as_str)==Some(state.own.as_str());
                        ui.label(if own{"Toi".into()}else{name.chars().take(80).collect::<String>()});
                    }
                }
            });
        }
        if state.pending.is_some(){ui.spinner();}
        if !state.notice.is_empty(){ui.small(&state.notice);}
    }
}
impl State{
    fn raised(&self)->bool{self.data.as_ref().and_then(|v|v.get("raisedHands")).and_then(Value::as_array).is_some_and(|v|v.iter().any(|e|e.get("spaceUserId").and_then(Value::as_str)==Some(self.own.as_str())))}
}
fn root(value:&Value)->Option<Value>{
    Some(json!({"kind":value.get("kind").cloned().unwrap_or(Value::Null),"raisedHands":value.get("raisedHands")?.clone(),"recording":value.get("recording")?.clone()}))
}
fn apply(previous:Option<&Value>,patch:&str)->Option<Value>{
    let ops:Vec<Value>=serde_json::from_str(patch).ok()?;
    if ops.len()>512{return None;}
    let mut next=previous.cloned();
    for op in ops{
        let kind=op.get("op")?.as_str()?;let path=op.get("path")?.as_str()?;
        if path.is_empty(){
            if kind!="replace"&&kind!="add"{return None;}
            next=Some(root(op.get("value")?)?);continue;
        }
        // Ignore slices not rendered by this release (polls, Q&A, annotations).
        if !["/kind","/raisedHands","/recording"].iter().any(|prefix|path==*prefix||path.strip_prefix(*prefix).is_some_and(|p|p.starts_with('/'))){continue;}
        let value=next.as_mut()?;
        let (parent,key)=path.rsplit_once('/')?;
        // JSON Pointer escapes, not URL escaping.
        let key=key.replace("~1","/").replace("~0","~");
        let target=if parent.is_empty(){value}else{value.pointer_mut(parent)?};
        match target{
            Value::Object(map)=>match kind{
                "add"=>{map.insert(key,op.get("value")?.clone());}
                "replace"=>{*map.get_mut(&key)?=op.get("value")?.clone();}
                "remove"=>{map.remove(&key)?;}
                _=>return None,
            }
            Value::Array(list)=>{
                let i=if key=="-"&&kind=="add"{list.len()}else{key.parse::<usize>().ok()?};
                match kind{
                    "add" if i<=list.len()=>list.insert(i,op.get("value")?.clone()),
                    "replace" if i<list.len()=>list[i]=op.get("value")?.clone(),
                    "remove" if i<list.len()=>{list.remove(i);}
                    _=>return None,
                }
            }
            _=>return None,
        }
    }
    let next=next?;
    let hands=next.get("raisedHands")?.as_array()?;
    if hands.len()>256||hands.iter().any(|x|x.get("spaceUserId").and_then(Value::as_str).is_none_or(|id|id.is_empty()||id.len()>512)||x.get("name").and_then(Value::as_str).is_none_or(|n|n.len()>1024)){return None;}
    if !next.pointer("/recording/recording").is_some_and(Value::is_boolean){return None;}
    if serde_json::to_vec(&next).ok()?.len()>MAX_STATE{return None;}
    Some(next)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn root_queue_and_incremental_confirmations(){
        let root=r#"[{"op":"replace","path":"","value":{"raisedHands":[],"recording":{"recording":false},"annotations":{"ignored":true}}}]"#;
        let s=apply(None,root).unwrap();assert!(s.get("annotations").is_none());
        let delta=r#"[{"op":"add","path":"/raisedHands/0","value":{"spaceUserId":"me","name":"Alice","at":1}}]"#;
        let s=apply(Some(&s),delta).unwrap();let m=State{own:"me".into(),data:Some(s.clone()),..Default::default()};assert!(m.raised());
        let s=apply(Some(&s),r#"[{"op":"remove","path":"/raisedHands/0"},{"op":"replace","path":"/recording/recording","value":true}]"#).unwrap();
        assert_eq!(s["raisedHands"].as_array().unwrap().len(),0);assert_eq!(s["recording"]["recording"],true);
        assert!(apply(Some(&s),r#"[{"op":"remove","path":"/raisedHands/99"}]"#).is_none());
        assert!(apply(None,delta).is_none());
    }
    #[test]fn hand_query_wire(){
        let q=Query{room:"a".into(),query:Some(StateQuery{action:Some(Action::RaiseHand(RaiseHand{raised:true}))})};
        assert_eq!(q.encode_to_vec(),vec![10,1,97,18,4,10,2,8,1]);
    }
}
