//! Map editor protocol, native area editing and server-driven scene updates.
//! Only a server-confirmed command changes the displayed scene.
use crate::{wam,world::World,live,protocol::ErrorText};
use eframe::egui;
use prost::Message;
use prost_types::{Value,value::Kind};
use serde_json::{Value as Json,Number};
use std::collections::VecDeque;
use std::time::{Duration,Instant};
#[derive(Clone,PartialEq,Message)]
pub struct Connected{
    #[prost(message,optional,tag="13")] pub changes:Option<Changes>,
    #[prost(string,repeated,tag="5")] pub tags:Vec<String>,
    #[prost(bool,tag="14")] pub can_edit:bool,
}
#[derive(Clone,PartialEq,Message)]
pub struct Changes{
    #[prost(message,repeated,tag="1")] pub edits:Vec<Edit>,
}
#[derive(Clone,PartialEq,Message)]
pub struct Edit{
    #[prost(string,tag="1")] pub id:String,
    #[prost(message,optional,tag="2")] pub message:Option<EditMessage>,
}
#[derive(Clone,PartialEq,Message)]
pub struct EditMessage{
    #[prost(oneof="Action",tags="1,2,3,4,5,6,8")] pub action:Option<Action>,
}
#[derive(Clone,PartialEq,prost::Oneof)]
pub enum Action{
    #[prost(message,tag="1")] AreaUpdate(AreaUpdate),
    #[prost(message,tag="2")] AreaCreate(AreaCreate),
    #[prost(message,tag="3")] AreaDelete(Id),
    #[prost(message,tag="4")] ObjectUpdate(ObjectUpdate),
    #[prost(message,tag="5")] ObjectCreate(ObjectCreate),
    #[prost(message,tag="6")] ObjectDelete(Id),
    #[prost(message,tag="8")] Error(ErrorText),
}
#[derive(Clone,PartialEq,Message)]
pub struct Id{#[prost(string,tag="1")] pub id:String}
#[derive(Clone,PartialEq,Message)]
pub struct AreaUpdate{
    #[prost(string,tag="1")] pub id:String,
    #[prost(string,optional,tag="2")] pub name:Option<String>,
    #[prost(int32,optional,tag="3")] pub x:Option<i32>,
    #[prost(int32,optional,tag="4")] pub y:Option<i32>,
    #[prost(uint32,optional,tag="5")] pub width:Option<u32>,
    #[prost(uint32,optional,tag="6")] pub height:Option<u32>,
    #[prost(message,repeated,tag="7")] pub properties:Vec<Value>,
    #[prost(bool,optional,tag="8")] pub modify_properties:Option<bool>,
    #[prost(bool,optional,tag="9")] pub modify_server_data:Option<bool>,
}
#[derive(Clone,PartialEq,Message)]
pub struct AreaCreate{
    #[prost(string,tag="1")] pub id:String,
    #[prost(int32,tag="2")] pub x:i32,
    #[prost(int32,tag="3")] pub y:i32,
    #[prost(uint32,tag="4")] pub width:u32,
    #[prost(uint32,tag="5")] pub height:u32,
    #[prost(string,tag="6")] pub name:String,
    #[prost(message,repeated,tag="7")] pub properties:Vec<Value>,
    #[prost(bool,optional,tag="8")] pub modify_server_data:Option<bool>,
}
#[derive(Clone,PartialEq,Message)]
pub struct ObjectUpdate{
    #[prost(string,tag="1")] pub id:String,
    #[prost(int32,tag="2")] pub x:i32,
    #[prost(int32,tag="3")] pub y:i32,
    #[prost(message,repeated,tag="4")] pub properties:Vec<Value>,
    #[prost(bool,optional,tag="5")] pub modify_properties:Option<bool>,
    #[prost(string,optional,tag="6")] pub name:Option<String>,
    #[prost(uint32,tag="7")] pub width:u32,
    #[prost(uint32,tag="8")] pub height:u32,
}
#[derive(Clone,PartialEq,Message)]
pub struct ObjectCreate{
    #[prost(string,tag="1")] pub id:String,
    #[prost(int32,tag="2")] pub x:i32,
    #[prost(int32,tag="3")] pub y:i32,
    #[prost(string,tag="4")] pub collection:String,
    #[prost(string,tag="5")] pub prefab:String,
    #[prost(message,repeated,tag="6")] pub properties:Vec<Value>,
    #[prost(string,optional,tag="7")] pub name:Option<String>,
    #[prost(uint32,tag="8")] pub width:u32,
    #[prost(uint32,tag="9")] pub height:u32,
    #[prost(bool,optional,tag="10")] pub modify_server_data:Option<bool>,
}
fn json(value:Value,depth:usize)->Json{
    if depth>=24{return Json::Null;}
    match value.kind{
        Some(Kind::NumberValue(n))=>Number::from_f64(n).map(Json::Number).unwrap_or(Json::Null),
        Some(Kind::StringValue(s))=>Json::String(s),
        Some(Kind::BoolValue(b))=>Json::Bool(b),
        Some(Kind::ListValue(l))=>Json::Array(l.values.into_iter().take(2048).map(|v|json(v,depth+1)).collect()),
        Some(Kind::StructValue(s))=>Json::Object(s.fields.into_iter().take(2048).map(|(k,v)|(k,json(v,depth+1))).collect()),
        _=>Json::Null
    }
}
fn values(v:Vec<Value>)->Vec<Json>{v.into_iter().take(128).map(|v|json(v,0)).collect()}
fn valid(id:&str)->bool{!id.is_empty()&&id.len()<=512}
fn area_properties(v:Vec<Value>)->Vec<Json>{values(v).into_iter().filter(Json::is_object).collect()}
pub fn apply(edit:&Edit,scene:&mut wam::Scene,world:&mut World)->bool{
    let Some(action)=edit.message.as_ref().and_then(|m|m.action.clone()) else{return false};
    match action{
        Action::AreaCreate(a) if valid(&a.id)=>{
            if scene.areas.len()>=10000&&!scene.areas.iter().any(|old|old.id==a.id){return false;}
            let area=wam::Area{id:a.id.clone(),name:a.name,x:a.x as f32,y:a.y as f32,width:a.width as f32,height:a.height as f32,properties:area_properties(a.properties)};
            if let Some(old)=scene.areas.iter_mut().find(|old|old.id==a.id){*old=area;}else{scene.areas.push(area);}
        }
        Action::AreaUpdate(a)=>{
            let Some(old)=scene.areas.iter_mut().find(|old|old.id==a.id) else{return false};
            if let Some(n)=a.name{old.name=n;}
            if let Some(x)=a.x{old.x=x as f32;}if let Some(y)=a.y{old.y=y as f32;}
            if let Some(w)=a.width{old.width=w as f32;}if let Some(h)=a.height{old.height=h as f32;}
            if a.modify_properties==Some(true)||a.modify_server_data==Some(true){old.properties=area_properties(a.properties);}
        }
        Action::AreaDelete(a)=>scene.areas.retain(|old|old.id!=a.id),
        Action::ObjectCreate(a) if valid(&a.id)=>{
            if !scene.upsert_object(a.id.clone(),a.x,a.y,a.collection,a.prefab){scene.unresolved=scene.unresolved.saturating_add(1);return false;}
            if let Some(o)=scene.objects.iter_mut().find(|o|o.id==a.id){
                o.interaction=crate::objects::Info::parse(a.name,area_properties(a.properties));
                if a.width>0&&a.height>0{o.size=(a.width.min(2048) as f32,a.height.min(2048) as f32);}
            }
        }
        Action::ObjectUpdate(a)=>{
            let Some(old)=scene.objects.iter_mut().find(|o|o.id==a.id)else{return false};
            old.x=a.x as f32;old.y=a.y as f32;
            if a.width>0&&a.height>0{old.size=(a.width.min(2048) as f32,a.height.min(2048) as f32);}
            if a.modify_properties==Some(true){
                let name=a.name.or_else(||old.interaction.as_ref().map(|i|i.name.clone()));
                old.interaction=crate::objects::Info::parse(name,area_properties(a.properties));
            }else if let (Some(name),Some(info))=(a.name,old.interaction.as_mut()){info.name=name.chars().take(128).collect();}
        }
        Action::ObjectDelete(a)=>scene.objects.retain(|o|o.id!=a.id),
        _=>return false,
    }
    scene.refresh_collisions(world);true
}
#[derive(Clone)]
struct Form{id:String,name:String,x:i32,y:i32,w:u32,h:u32}
impl Form{
    fn new(x:i32,y:i32)->Self{Self{id:String::new(),name:String::new(),x,y,w:96,h:96}}
    fn from(a:&wam::Area)->Self{Self{id:a.id.clone(),name:a.name.clone(),x:a.x as i32,y:a.y as i32,w:a.width.max(1.) as u32,h:a.height.max(1.) as u32}}
    fn action(&self)->Option<Action>{
        if self.name.trim().is_empty()||self.name.len()>128||self.w==0||self.h==0||self.w>16384||self.h>16384{return None;}
        if self.id.is_empty(){Some(Action::AreaCreate(AreaCreate{id:uuid::Uuid::new_v4().to_string(),name:self.name.clone(),x:self.x,y:self.y,width:self.w,height:self.h,properties:vec![],modify_server_data:None}))}
        else{Some(Action::AreaUpdate(AreaUpdate{id:self.id.clone(),name:Some(self.name.clone()),x:Some(self.x),y:Some(self.y),width:Some(self.w),height:Some(self.h),..Default::default()}))}
    }
}
#[derive(Default)]
pub struct Editor{
    pub allowed:bool,pub visible:bool,
    form:Option<Form>,pending:Option<(String,Instant)>,status:String,
    // Small dedup window allows server replay during connection without applying commands twice.
    seen:VecDeque<String>,
}
impl Editor{
    pub fn incoming(&mut self,edit:Edit,scene:&mut wam::Scene,world:&mut World){
        if self.seen.iter().any(|id|id==&edit.id){return;}
        if !edit.id.is_empty(){self.seen.push_back(edit.id.clone());while self.seen.len()>256{self.seen.pop_front();}}
        let own=self.pending.as_ref().is_some_and(|(id,_)|id==&edit.id);
        if own{self.pending=None;}
        if let Some(Action::Error(err))=edit.message.as_ref().and_then(|m|m.action.as_ref()){
            if own{self.status=format!("Modification refusée : {}",err.message.chars().take(200).collect::<String>());}return;
        }
        if apply(&edit,scene,world)&&own{self.status="Modification confirmée par le serveur.".into();self.form=None;}
    }
    fn send(&mut self,session:&live::Session,action:Action){
        let id=uuid::Uuid::new_v4().to_string();
        let data=Edit{id:id.clone(),message:Some(EditMessage{action:Some(action)})};
        if self.allowed&&self.pending.is_none(){
            if session.command(live::Command::Edit(data)).is_ok(){self.pending=Some((id,Instant::now()));self.status="En attente du serveur…".into();}
            else{self.status="Commande non envoyée.".into();}
        }
    }
    pub fn ui(&mut self,ctx:&egui::Context,scene:&wam::Scene,session:&live::Session,x:i32,y:i32){
        if !self.allowed||!self.visible||!scene.editable{return;}
        if self.pending.as_ref().is_some_and(|(_,t)|t.elapsed()>Duration::from_secs(20)){self.pending=None;self.status="Aucune confirmation du serveur.".into();}
        if self.pending.is_some(){ctx.request_repaint_after(Duration::from_secs(1));}
        egui::SidePanel::left("area_editor").default_width(260.).resizable(true).show(ctx,|ui|{
            ui.heading("Éditeur de zones");
            ui.small(&self.status);
            ui.add_enabled_ui(self.pending.is_none(),|ui|{
                if ui.button("Nouvelle zone").clicked(){self.form=Some(Form::new(x,y));}
                egui::ScrollArea::vertical().max_height(160.).show(ui,|ui|{
                    for a in scene.areas.iter().filter(|a|valid(&a.id)).take(250){
                        if ui.selectable_label(self.form.as_ref().is_some_and(|f|f.id==a.id),a.name.as_str()).clicked(){self.form=Some(Form::from(a));}
                    }
                });
                let mut action=None;
                if let Some(form)=&mut self.form{
                    ui.separator();ui.label("Nom");ui.text_edit_singleline(&mut form.name);
                    ui.horizontal(|ui|{ui.label("X");ui.add(egui::DragValue::new(&mut form.x));ui.label("Y");ui.add(egui::DragValue::new(&mut form.y));});
                    ui.horizontal(|ui|{ui.label("L");ui.add(egui::DragValue::new(&mut form.w).range(1..=16384));ui.label("H");ui.add(egui::DragValue::new(&mut form.h).range(1..=16384));});
                    if ui.button("Enregistrer").clicked(){action=form.action();}
                    if !form.id.is_empty(){
                        ui.menu_button("Supprimer",|ui|{if ui.button("Confirmer la suppression").clicked(){action=Some(Action::AreaDelete(Id{id:form.id.clone()}));ui.close_menu();}});
                    }
                }
                if let Some(action)=action{self.send(session,action);}
            });
        });
    }
}
#[cfg(test)]
mod tests{
    #[test]fn updates_only_declared_fields(){
        let mut world=crate::world::World::demo();
        let mut scene=crate::wam::Scene::default();
        scene.areas.push(serde_json::from_str(r#"{"id":"a","x":0,"y":0,"width":32,"height":32,"properties":[{"type":"silent"}]}"#).unwrap());
        let e=super::Edit{id:"c".into(),message:Some(super::EditMessage{action:Some(super::Action::AreaUpdate(super::AreaUpdate{id:"a".into(),x:Some(64),..Default::default()}))})};
        assert!(super::apply(&e,&mut scene,&mut world));assert_eq!(scene.areas[0].x,64.);assert_eq!(scene.areas[0].properties.len(),1);
    }
}
