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
pub struct StateQuery{#[prost(oneof="Action",tags="1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19")]pub action:Option<Action>}
#[derive(Clone,PartialEq,prost::Oneof)]
pub enum Action{
    #[prost(message,tag="1")]RaiseHand(RaiseHand),
    #[prost(message,tag="2")]LowerHand(FloorTarget),
    #[prost(message,tag="3")]GiveFloor(FloorTarget),
    #[prost(message,tag="4")]RevokeFloor(FloorTarget),
    #[prost(message,tag="5")]StartRecording(crate::protocol::Empty),
    #[prost(message,tag="6")]StopRecording(crate::protocol::Empty),
    #[prost(message,tag="15")]SetKind(SetKind),
    #[prost(message,tag="7")]CreatePoll(crate::activities::CreatePoll),
    #[prost(message,tag="8")]VotePoll(crate::activities::VotePoll),
    #[prost(message,tag="9")]ClosePoll(crate::activities::ClosePoll),
    #[prost(message,tag="10")]DeletePoll(crate::activities::Id),
    #[prost(message,tag="11")]AskQuestion(crate::activities::Ask),
    #[prost(message,tag="12")]UpvoteQuestion(crate::activities::Upvote),
    #[prost(message,tag="13")]AnswerQuestion(crate::activities::Id),
    #[prost(message,tag="14")]DeleteQuestion(crate::activities::Id),
    #[prost(message,tag="16")]AnnotationPermission(annotation::Permission),
    #[prost(message,tag="17")]UpsertAnnotation(annotation::Upsert),
    #[prost(message,tag="18")]RemoveAnnotation(annotation::Remove),
    #[prost(message,tag="19")]ClearAnnotations(crate::protocol::Empty),
}
#[derive(Clone,PartialEq,Message)]
pub struct RaiseHand{#[prost(bool,tag="1")]pub raised:bool}
#[derive(Clone,PartialEq,Message)]
pub struct FloorTarget{#[prost(string,tag="1")]pub target_space_user_id:String}
#[derive(Clone,PartialEq,Message)]
pub struct SetKind{#[prost(string,tag="1")]pub kind:String}
pub fn valid_action(action:&Action)->bool{match action{
    Action::LowerHand(t)|Action::GiveFloor(t)|Action::RevokeFloor(t)=>!t.target_space_user_id.is_empty()&&t.target_space_user_id.len()<=512,
    Action::SetKind(k)=>matches!(k.kind.as_str(),"bubble"|"area"|"speaker_zone"|"megaphone"),
    _=>true,
}}

const MAX_PATCH:usize=1024*1024;
const MAX_STATE:usize=96*1024;
const MAX_ACTIVITIES:usize=192*1024;
use crate::{activities::{self,Completed},annotation};
struct Pending{request:u64,kind:Completed,at:Instant,timeout:Duration}
#[derive(Default)]
struct State{own:String,data:Option<Value>,activities:Option<Value>,annotations:Option<Value>,drafts:annotation::Drafts,pending:Option<Pending>,notice:String}
#[derive(Default)]
pub struct Meetings{rooms:BTreeMap<String,State>,next_request:u64,activity_ui:activities::Ui,canvas:annotation::Canvas}
impl Meetings{
    pub fn has_room(&self,room:&str)->bool{self.rooms.contains_key(room)}
    pub fn open(&mut self,room:String,own:String){
        if self.rooms.len()<24||self.rooms.contains_key(&room){self.rooms.insert(room,State{own,..Default::default()});}
    }
    pub fn close(&mut self,room:&str){
        self.rooms.remove(room);
        if self.activity_ui.room.as_deref()==Some(room){self.activity_ui.room_changed(None);}
        if self.rooms.is_empty(){self.activity_ui.visible=false;}
    }
    pub fn patch(&mut self,event:Patch){
        if let Some(state)=self.rooms.get_mut(&event.room){
            let ops=if event.patch.len()<=MAX_PATCH{serde_json::from_str::<Vec<Value>>(&event.patch).ok().filter(|o|o.len()<=512)}else{None};
            if let Some(ops)=ops{
                if touches(&ops,&["kind","raisedHands","floorHolders","recording"]){
                    state.data=apply_ops(state.data.as_ref(),&ops,&["kind","raisedHands","floorHolders","recording"],root)
                        .filter(|data|valid_state(data)&&within(data,MAX_STATE));
                }
                // The activity budget is independent: an enormous poll must
                // not disable basic hand-raising or recording status.
                if touches(&ops,&["polls","questions"]){
                    state.activities=apply_ops(state.activities.as_ref(),&ops,&["polls","questions"],activities_root)
                        .filter(|data|within(data,MAX_ACTIVITIES)&&activities::valid_snapshot(data));
                }
                if touches(&ops,&["annotations"]){
                    state.annotations=apply_ops(state.annotations.as_ref(),&ops,&["annotations"],annotation_root)
                        .filter(|data|within(data,384*1024)&&annotation::validate(data));
                }
                if state.data.is_none(){state.notice="État de réunion non synchronisé.".into();}
            }else{
                state.data=None;state.activities=None;state.annotations=None;
                state.notice="État de réunion non synchronisé.".into();
            }
        }
    }
    pub fn result(&mut self,room:&str,request:u64,ok:bool){
        if let Some(state)=self.rooms.get_mut(room){
            if state.pending.as_ref().is_none_or(|p|p.request!=request){return;}
            let pending=state.pending.take().unwrap();
            if !ok{state.notice="Action refusée par le serveur.".into();}else{state.notice.clear();}
            if self.activity_ui.room.as_deref()==Some(room){self.activity_ui.complete(pending.kind,ok);}
        }
    }
    pub fn tick(&mut self,ctx:&egui::Context){
        for state in self.rooms.values_mut(){
            if state.pending.as_ref().is_some_and(|p|p.at.elapsed()>p.timeout){state.pending=None;state.notice="Aucune confirmation du serveur.".into();}
            if state.pending.is_some(){ctx.request_repaint_after(Duration::from_millis(250));}
            state.drafts.tick(ctx);
        }
    }
    fn send(&mut self,room:&str,action:Action,kind:Completed,session:&crate::live::Session){
        let Some(state)=self.rooms.get_mut(room)else{return;};
        if state.pending.is_some()||!activities::valid_action(&action)||!annotation::valid_action(&action)||!valid_action(&action){return;}
        self.next_request=self.next_request.wrapping_add(1).max(1);
        let request=self.next_request;
        let timeout=Duration::from_secs(if matches!(&action,Action::StartRecording(_)|Action::StopRecording(_)){60}else{12});
        match session.command(crate::live::Command::MeetingAction{room:room.to_owned(),request,action}){
            Ok(())=>{state.pending=Some(Pending{request,kind,at:Instant::now(),timeout});state.notice.clear();}
            Err(e)=>state.notice=e,
        }
    }
    pub fn public(&mut self,event:&crate::space::PublicIn){
        if let Some(state)=self.rooms.get_mut(&event.name){
            if let Some(crate::space::PublicKind::Annotation(e))=event.event.as_ref().and_then(|e|e.kind.as_ref()){
                if let Some(data)=&state.annotations{state.drafts.event(&event.sender,e,&state.own,data);}
            }
        }
    }
    pub fn user_left(&mut self,room:&str,user:&str){if let Some(state)=self.rooms.get_mut(room){state.drafts.remove(user);}}
    pub fn floor(&self,room:&str)->bool{self.rooms.get(room).is_some_and(State::floor)}
    pub fn own(&self,room:&str)->Option<&str>{self.rooms.get(room).map(|s|s.own.as_str())}
    pub fn paint_annotations(&self,ui:&egui::Ui,rect:egui::Rect,room:&str,target:&str){
        if let Some(state)=self.rooms.get(room){annotation::paint(ui,rect,target,state.annotations.as_ref(),&state.drafts);}
    }
    pub fn screen_controls(&mut self,ui:&mut egui::Ui,room:&str,session:&crate::live::Session){
        let Some(state)=self.rooms.get(room)else{return;};
        let Some(data)=&state.annotations else{return;};
        let allowed=annotation::screen(data,&state.own).is_some_and(|s|s.others_allowed);
        let mut action=None;
        if ui.add_enabled(state.pending.is_none(),egui::Button::new(if allowed{"Réserver les annotations"}else{"Autoriser les annotations"}).selected(allowed)).clicked(){
            action=Some(Action::AnnotationPermission(annotation::Permission{allowed:!allowed}));
        }
        if ui.add_enabled(state.pending.is_none(),egui::Button::new("Effacer les annotations")).clicked(){action=Some(Action::ClearAnnotations(crate::protocol::Empty{}));}
        if let Some(a)=action{self.send(room,a,Completed::Other,session);}
    }
    pub fn annotation_canvas(&mut self,ui:&mut egui::Ui,texture:&egui::TextureHandle,room:&str,target:&str,session:&crate::live::Session){
        let Some(state)=self.rooms.get(room)else{return;};
        let Some(data)=&state.annotations else{
            ui.small("Annotations non synchronisées.");
            let size=texture.size_vec2();ui.image((texture.id(),size*(ui.available_width()/size.x).min(ui.available_height().max(100.)/size.y)));
            return;
        };
        let action=self.canvas.ui(ui,texture,room,target,&state.own,data,&state.drafts,state.pending.is_some(),session);
        if let Some(a)=action{self.send(room,a,Completed::Other,session);}
    }
    pub fn reset_canvas(&mut self){self.canvas.reset();}
    pub fn toggle_activities(&mut self,ui:&mut egui::Ui,blocked:&std::collections::BTreeSet<String>){
        if self.rooms.iter().any(|(room,s)|s.activities.is_some()&&!blocked.contains(room)){
            if ui.button("Activités").clicked(){self.activity_ui.visible=!self.activity_ui.visible;}
        }
    }
    pub fn activities_window(&mut self,ctx:&egui::Context,rooms:&BTreeMap<String,crate::space::Conversation>,blocked:&std::collections::BTreeSet<String>,session:&crate::live::Session){
        if !self.activity_ui.visible{return;}
        let available=self.rooms.iter().filter(|(room,s)|s.activities.is_some()&&!blocked.contains(*room)).map(|(r,_)|r.clone()).collect::<Vec<_>>();
        let mut target=self.activity_ui.room.as_ref().filter(|r|available.contains(r)).cloned().or_else(||available.first().cloned());
        let mut open=true;let mut action=None;
        egui::Window::new("Activités de conversation").id(egui::Id::new("native-activities")).open(&mut open).default_width(430.).collapsible(false).show(ctx,|ui|{
            if available.is_empty(){ui.label("Aucune activité synchronisée.");return;}
            egui::ComboBox::from_id_salt("activity-room").selected_text(target.as_deref().map(room_label).unwrap_or_default()).show_ui(ui,|ui|{
                for room in &available{ui.selectable_value(&mut target,Some(room.clone()),room_label(room));}
            });
            self.activity_ui.room_changed(target.clone());
            let Some(room)=target.as_deref()else{return;};
            let Some(state)=self.rooms.get(room)else{return;};
            let Some(data)=state.activities.as_ref()else{return;};
            let own=rooms.get(room).and_then(|r|r.users.get(&r.self_id));
            let voter=own.map(|u|if u.uuid.is_empty(){u.id.as_str()}else{u.uuid.as_str()});
            let admin=own.is_some_and(|u|u.tags.iter().any(|s|s=="admin"));
            let speaker=own.is_some_and(|u|u.megaphone);
            if voter.is_none(){ui.weak("Identité du participant en cours de synchronisation.");}
            if state.pending.is_some(){ui.spinner();}
            if !state.notice.is_empty(){ui.small(&state.notice);}
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-170.).max(200.)).show(ui,|ui|{
                ui.add_enabled_ui(state.pending.is_none(),|ui|{action=self.activity_ui.contents(ui,data,voter,admin,speaker);});
            });
        });
        self.activity_ui.visible=open;
        if let (Some(room),Some((a,kind)))=(target,action){self.send(&room,a,kind,session);}
    }
    pub fn recording_active(&self,room:Option<&str>)->bool{
        room.and_then(|r|self.rooms.get(r)).and_then(|s|s.data.as_ref()).is_some_and(|d|d.pointer("/recording/recording").and_then(Value::as_bool)==Some(true)||d.pointer("/recording/status").and_then(Value::as_str)==Some("starting"))
    }
    pub fn ui(&mut self,ui:&mut egui::Ui,room:Option<&str>,allow:bool,host:bool,admin:bool,can_record:bool,session:&crate::live::Session){
        let Some(room)=room else{return;};let Some(state)=self.rooms.get(room)else{return;};
        let Some(data)=state.data.as_ref()else{return;};
        let broadcast=matches!(data.get("kind").and_then(Value::as_str),Some("speaker_zone"|"megaphone"));
        let floor=state.floor();
        let moderate=admin||!broadcast||host&&!floor;
        let raised=state.raised();
        let recording=data.pointer("/recording/recording").and_then(Value::as_bool)==Some(true);
        let hands=data.get("raisedHands").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        let mut action=None;
        let recording_status=data.pointer("/recording/status").and_then(Value::as_str).unwrap_or(if recording{"recording"}else{"idle"});
        if recording||recording_status=="starting"{ui.colored_label(egui::Color32::LIGHT_RED,match recording_status{"starting"=>"Démarrage de l’enregistrement","stopping"=>"Arrêt de l’enregistrement",_=>"Enregistrement en cours"});}
        let recorder=data.pointer("/recording/recorder").and_then(Value::as_str);
        if recording_status=="recording"&&recorder==Some(state.own.as_str()){
            if ui.add_enabled(state.pending.is_none(),egui::Button::new("Arrêter l’enregistrement")).clicked(){action=Some(Action::StopRecording(crate::protocol::Empty{}));}
        }else if recording_status=="idle"&&can_record{
            ui.add_enabled_ui(state.pending.is_none(),|ui|{
                ui.menu_button("Enregistrer la réunion",|ui|{
                    ui.label("L’enregistrement sera réalisé par le serveur de réunion.");
                    if ui.button("Démarrer l’enregistrement").clicked(){action=Some(Action::StartRecording(crate::protocol::Empty{}));ui.close_menu();}
                });
            });
        }
        if (allow||raised)&&ui.add_enabled(state.pending.is_none(),egui::Button::new(if raised{"Baisser la main"}else{"Lever la main"}).selected(raised)).clicked(){
            action=Some(Action::RaiseHand(RaiseHand{raised:!raised}));
        }
        if hands>0{
            ui.menu_button(format!("Mains levées · {hands}"),|ui|{
                if let Some(entries)=data.get("raisedHands").and_then(Value::as_array){
                    for entry in entries.iter().take(128){
                        let name=entry.get("name").and_then(Value::as_str).unwrap_or("Participant");
                        let own=entry.get("spaceUserId").and_then(Value::as_str)==Some(state.own.as_str());
                        ui.horizontal(|ui|{
                            ui.label(if own{"Toi".into()}else{name.chars().take(80).collect::<String>()});
                            if moderate&&!own&&state.pending.is_none(){
                                if let Some(id)=entry.get("spaceUserId").and_then(Value::as_str){
                                    if ui.small_button(if broadcast{"Donner la parole"}else{"Baisser"}).clicked(){action=Some(if broadcast{Action::GiveFloor(FloorTarget{target_space_user_id:id.into()})}else{Action::LowerHand(FloorTarget{target_space_user_id:id.into()})});}
                                    if broadcast&&ui.small_button("Baisser").clicked(){action=Some(Action::LowerHand(FloorTarget{target_space_user_id:id.into()}));}
                                }
                            }
                        });
                    }
                }
            });
        }
        if floor&&ui.add_enabled(state.pending.is_none(),egui::Button::new("Rendre la parole")).clicked(){action=Some(Action::RevokeFloor(FloorTarget{target_space_user_id:state.own.clone()}));}
        if broadcast&&moderate{
            if let Some(list)=data.get("floorHolders").and_then(Value::as_array).filter(|l|!l.is_empty()){
                ui.menu_button("Intervenants invités",|ui|{
                    for e in list.iter().take(128){
                        let Some(id)=e.get("spaceUserId").and_then(Value::as_str)else{continue;};
                        ui.horizontal(|ui|{
                            ui.label(e.get("name").and_then(Value::as_str).unwrap_or("Participant").chars().take(80).collect::<String>());
                            if ui.add_enabled(state.pending.is_none(),egui::Button::new("Reprendre la parole")).clicked(){action=Some(Action::RevokeFloor(FloorTarget{target_space_user_id:id.into()}));}
                        });
                    }
                });
            }
        }
        if state.pending.is_some(){ui.spinner();}
        if !state.notice.is_empty(){ui.small(&state.notice);}
        if let Some(action)=action{self.send(room,action,Completed::Hand,session);}
    }
}
fn room_label(name:&str)->String{name.rsplit('/').next().unwrap_or(name).chars().take(48).collect()}
impl State{
    fn floor(&self)->bool{self.data.as_ref().and_then(|v|v.get("floorHolders")).and_then(Value::as_array).is_some_and(|v|v.iter().any(|e|e.get("spaceUserId").and_then(Value::as_str)==Some(self.own.as_str())))}
    fn raised(&self)->bool{self.data.as_ref().and_then(|v|v.get("raisedHands")).and_then(Value::as_array).is_some_and(|v|v.iter().any(|e|e.get("spaceUserId").and_then(Value::as_str)==Some(self.own.as_str())))}
}
fn root(value:&Value)->Option<Value>{
    Some(json!({"kind":value.get("kind").cloned().unwrap_or(Value::Null),"raisedHands":value.get("raisedHands")?.clone(),"floorHolders":value.get("floorHolders").cloned().unwrap_or_else(||json!([])),"recording":value.get("recording")?.clone()}))
}
fn annotation_root(value:&Value)->Option<Value>{Some(json!({"annotations":value.get("annotations")?.clone()}))}
fn activities_root(value:&Value)->Option<Value>{Some(json!({"polls":value.get("polls")?.clone(),"questions":value.get("questions")?.clone()}))}
fn within(value:&Value,limit:usize)->bool{serde_json::to_vec(value).ok().is_some_and(|v|v.len()<=limit)}
fn valid_state(next:&Value)->bool{
    let Some(hands)=next.get("raisedHands").and_then(Value::as_array)else{return false;};
    hands.len()<=256&&!hands.iter().any(|x|x.get("spaceUserId").and_then(Value::as_str).is_none_or(|id|id.is_empty()||id.len()>512)||x.get("name").and_then(Value::as_str).is_none_or(|n|n.len()>1024))
        &&next.pointer("/recording/recording").is_some_and(Value::is_boolean)
        &&next.get("floorHolders").and_then(Value::as_array).is_some_and(|v|v.len()<=256&&v.iter().all(|e|e.get("spaceUserId").and_then(Value::as_str).is_some_and(|id|!id.is_empty()&&id.len()<=512)&&e.get("name").and_then(Value::as_str).is_some_and(|n|n.len()<=1024)))
}
fn touches(ops:&[Value],keys:&[&str])->bool{
    ops.iter().any(|op|op.get("path").and_then(Value::as_str).is_none_or(|path|path.is_empty()||path.strip_prefix('/').and_then(|p|p.split('/').next()).is_none_or(|k|keys.contains(&k))))
}
fn apply_ops(previous:Option<&Value>,ops:&[Value],keys:&[&str],root:fn(&Value)->Option<Value>)->Option<Value>{
    let mut next=previous.cloned();
    for op in ops{
        let kind=op.get("op")?.as_str()?;let path=op.get("path")?.as_str()?;
        if path.is_empty(){
            if kind!="replace"&&kind!="add"{return None;}
            next=Some(root(op.get("value")?)?);continue;
        }
        // Only retain the independently validated slices used by the native UI.
        let first=path.strip_prefix('/')?.split('/').next()?;
        if !keys.contains(&first){continue;}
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
    next
}
#[cfg(test)]
fn apply(previous:Option<&Value>,patch:&str)->Option<Value>{
    let ops:Vec<Value>=serde_json::from_str(patch).ok()?;
    apply_ops(previous,&ops,&["kind","raisedHands","floorHolders","recording"],root).filter(|data|valid_state(data)&&within(data,MAX_STATE))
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
    #[test]fn activity_slice_is_independent_and_authoritative(){
        use crate::activities::Ask;
        let mut m=Meetings::default();m.open("space".into(),"me".into());
        m.patch(Patch{room:"space".into(),patch:r#"[{"op":"replace","path":"","value":{"raisedHands":[],"recording":{"recording":false},"polls":{},"questions":{}}}]"#.into()});
        assert!(m.rooms["space"].data.is_some()&&m.rooms["space"].activities.is_some());
        m.patch(Patch{room:"space".into(),patch:r#"[{"op":"add","path":"/questions/q","value":{"id":"q","body":"Question","senderId":"me","createdAt":0,"upvotes":{}}}]"#.into()});
        assert!(m.rooms["space"].activities.as_ref().unwrap().pointer("/questions/q").is_some());
        m.patch(Patch{room:"space".into(),patch:r#"[{"op":"remove","path":"/questions/missing"}]"#.into()});
        assert!(m.rooms["space"].activities.is_none()&&m.rooms["space"].data.is_some());
        let q=StateQuery{action:Some(Action::AskQuestion(Ask{body:"x".into()}))};
        assert_eq!(q.encode_to_vec(),vec![90,3,10,1,120]);
    }
    #[test]fn hand_query_wire(){
        let q=Query{room:"a".into(),query:Some(StateQuery{action:Some(Action::RaiseHand(RaiseHand{raised:true}))})};
        assert_eq!(q.encode_to_vec(),vec![10,1,97,18,4,10,2,8,1]);
    }
}
