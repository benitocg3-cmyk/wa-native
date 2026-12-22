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
    #[prost(oneof="Action",tags="1,2,3,4,5,6,8,13")] pub action:Option<Action>,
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
    #[prost(message,tag="13")] UploadFile(UploadFile),
}
pub const UPLOAD_LIMIT:usize=1024*1024;
#[derive(Clone,PartialEq,Message)]
pub struct UploadFile{
    #[prost(bytes="vec",tag="1")] pub file:Vec<u8>,
    #[prost(string,tag="2")] pub id:String,
    #[prost(string,tag="3")] pub name:String,
    #[prost(string,tag="4")] pub property_id:String,
    #[prost(string,optional,tag="5")] pub area_id:Option<String>,
    #[prost(string,optional,tag="6")] pub entity_id:Option<String>,
    #[prost(int32,tag="7")] pub kind:i32,
}
impl Edit{
    pub fn uploads_file(&self)->bool{matches!(self.message.as_ref().and_then(|m|m.action.as_ref()),Some(Action::UploadFile(_)))}
    pub fn strip_upload(&mut self){
        if let Some(Action::UploadFile(file))=self.message.as_mut().and_then(|m|m.action.as_mut()){file.file=Vec::new();}
    }
}
#[derive(Clone)]
struct UploadTarget{property:String,name:String,link:String,kind:i32,upload_id:String}
fn upload_target(root:&url::Url,property:&str,name:&str,kind:i32)->Result<UploadTarget,String>{
    if property.is_empty()||property.len()>128||!property.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_')){
        return Err("Identifiant de propriété incompatible avec un fichier.".into());
    }
    if name.len()>180||name.starts_with('.')||name.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|'%'|'?'|'#'|':'|'*'|'"'|'<'|'>'|'|')){
        return Err("Nom de fichier incompatible.".into());
    }
    let (stem,ext)=name.rsplit_once('.').filter(|(s,e)|!s.is_empty()&&!e.is_empty()).ok_or("Extension de fichier absente.")?;
    let ext_lower=ext.to_ascii_lowercase();
    let folder=match kind{
        0 if matches!(ext_lower.as_str(),"pdf"|"jpg"|"jpeg"|"png"|"gif"|"webp"|"bmp"|"svg")=>"private/files/",
        1 if matches!(ext_lower.as_str(),"mp3"|"ogg"|"wav"|"m4a"|"flac")=>"assets/sounds/",
        _=>return Err("Format non pris en charge par map-storage.".into()),
    };
    let mut link=root.join(folder).map_err(|_|"Stockage de carte invalide.")?;
    {let mut seg=link.path_segments_mut().map_err(|_|"Stockage de carte invalide.")?;
        seg.pop_if_empty().push(&format!("{stem}-{property}.{ext}"));}
    if link.origin()!=root.origin(){return Err("Stockage de carte invalide.".into());}
    Ok(UploadTarget{property:property.into(),name:name.into(),link:link.to_string(),kind,upload_id:uuid::Uuid::new_v4().to_string()})
}
fn prepare_upload(root:&url::Url,property:&str,path:&str,kind:i32)->Result<(UploadTarget,UploadFile),String>{
    use std::io::Read;
    let path=std::path::Path::new(path.trim());
    let name=path.file_name().and_then(|n|n.to_str()).ok_or("Nom du fichier invalide.")?;
    let target=upload_target(root,property,name,kind)?;
    let meta=std::fs::metadata(path).map_err(|_|"Fichier inaccessible.")?;
    if !meta.is_file()||meta.len()==0||meta.len()>UPLOAD_LIMIT as u64{return Err("Choisis un fichier non vide de 1 Mio maximum.".into());}
    let file=std::fs::File::open(path).map_err(|_|"Fichier inaccessible.")?;
    if !file.metadata().map_err(|_|"Fichier inaccessible.")?.is_file(){return Err("Fichier ordinaire requis.".into());}
    let mut bytes=Vec::new();
    file.take(UPLOAD_LIMIT as u64+1).read_to_end(&mut bytes).map_err(|_|"Lecture du fichier interrompue.")?;
    if bytes.is_empty()||bytes.len()>UPLOAD_LIMIT{return Err("Fichier non vide de 1 Mio maximum requis.".into());}
    let upload=UploadFile{file:bytes,id:target.upload_id.clone(),name:target.name.clone(),property_id:target.property.clone(),area_id:None,entity_id:None,kind};
    Ok((target,upload))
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
pub(crate) fn json(value:Value,depth:usize)->Json{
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
            let complete=a.properties.len()<=128;
            scene.object_metadata(&a.id,a.name,Some(area_properties(a.properties)),complete);
            if let Some(o)=scene.objects.iter_mut().find(|o|o.id==a.id){
                if a.width>0&&a.height>0{o.size=(a.width.min(2048) as f32,a.height.min(2048) as f32);}
            }
        }
        Action::ObjectUpdate(a)=>{
            let Some(old)=scene.objects.iter_mut().find(|o|o.id==a.id)else{return false};
            old.x=a.x as f32;old.y=a.y as f32;
            if a.width>0&&a.height>0{old.size=(a.width.min(2048) as f32,a.height.min(2048) as f32);}
            let complete=a.properties.len()<=128;
            let properties=if a.modify_properties==Some(true){Some(area_properties(a.properties))}else{None};
            scene.object_metadata(&a.id,a.name,properties,complete);
        }
        Action::ObjectDelete(a)=>scene.remove_object(&a.id),
        _=>return false,
    }
    scene.refresh_collisions(world);true
}
// Convert only a bounded, complete property document. Server schema validation
// remains authoritative; unchanged properties are never included in an update.
fn proto_value(value:&Json,depth:usize)->Option<Value>{
    if depth>24{return None;}
    let kind=match value{
        Json::Null=>Kind::NullValue(0),
        Json::Bool(v)=>Kind::BoolValue(*v),
        Json::Number(v)=>Kind::NumberValue(v.as_f64()?),
        Json::String(v)=>Kind::StringValue(v.clone()),
        Json::Array(v)=>Kind::ListValue(prost_types::ListValue{values:v.iter().map(|x|proto_value(x,depth+1)).collect::<Option<Vec<_>>>()?}),
        Json::Object(v)=>Kind::StructValue(prost_types::Struct{fields:v.iter().map(|(k,x)|Some((k.clone(),proto_value(x,depth+1)?))).collect::<Option<_>>()?}),
    };
    Some(Value{kind:Some(kind)})
}
pub(crate) fn encode_properties(p:&[Json])->Option<Vec<Value>>{
    if p.len()>128||serde_json::to_string(p).ok()?.len()>65536{return None;}
    let mut ids=std::collections::BTreeSet::new();
    if p.iter().any(|v|!v.is_object()||v.get("type").and_then(Json::as_str).is_none()||
        !v.get("id").and_then(Json::as_str).is_some_and(|id|valid(id)&&ids.insert(id))){return None;}
    p.iter().map(|v|proto_value(v,0)).collect()
}
#[derive(Clone,Copy,PartialEq,Eq,Default)]
enum Tab{#[default] Areas,Objects}
#[derive(Clone,PartialEq)]
struct Geometry{name:String,x:i32,y:i32,w:u32,h:u32}
#[derive(Clone)]
struct Form{
    id:String,tab:Tab,geo:Geometry,original:Option<Geometry>,
    prefab:Option<(String,String)>,properties:Vec<Json>,original_properties:Vec<Json>,
    properties_complete:bool,texture_ready:bool,
}
impl Form{
    fn new_area(x:i32,y:i32)->Self{
        Self{id:String::new(),tab:Tab::Areas,geo:Geometry{name:String::new(),x,y,w:96,h:96},original:None,prefab:None,properties:vec![],original_properties:vec![],properties_complete:true,texture_ready:true}
    }
    fn new_object(x:i32,y:i32,prefab:(String,String))->Self{
        Self{id:String::new(),tab:Tab::Objects,geo:Geometry{name:String::new(),x,y,w:0,h:0},original:None,prefab:Some(prefab),properties:vec![],original_properties:vec![],properties_complete:true,texture_ready:false}
    }
    fn area(a:&wam::Area)->Self{
        let geo=Geometry{name:a.name.clone(),x:a.x as i32,y:a.y as i32,w:a.width.max(1.) as u32,h:a.height.max(1.) as u32};
        let props=a.properties.clone();
        Self{id:a.id.clone(),tab:Tab::Areas,original:Some(geo.clone()),geo,prefab:None,properties:props.clone(),original_properties:props,properties_complete:a.properties.len()<128,texture_ready:true}
    }
    fn object(o:&wam::Object)->Self{
        let geo=Geometry{name:o.name.clone(),x:o.x as i32,y:o.y as i32,w:o.size.0.max(1.) as u32,h:o.size.1.max(1.) as u32};
        let props=o.properties_json.as_deref().and_then(|s|serde_json::from_str::<Vec<Json>>(s).ok()).unwrap_or_default();
        Self{id:o.id.clone(),tab:Tab::Objects,original:Some(geo.clone()),geo,prefab:Some(o.prefab.clone()),properties:props.clone(),original_properties:props,properties_complete:o.properties_complete,texture_ready:false}
    }
    fn conflicts(&self,scene:&wam::Scene)->bool{
        let Some(old)=&self.original else{return false;};
        let current=match self.tab{
            Tab::Areas=>scene.areas.iter().find(|a|a.id==self.id).map(Self::area),
            Tab::Objects=>scene.objects.iter().find(|o|o.id==self.id).map(Self::object),
        };
        let Some(current)=current else{return true;};
        // An entity texture may have resolved after selection. Its measured
        // width and height are metadata, not concurrent editing.
        let g=current.geo;
        g.x!=old.x||g.y!=old.y||g.name!=old.name||(self.tab==Tab::Areas&&(g.w!=old.w||g.h!=old.h))
            ||(self.properties!=self.original_properties&&(!current.properties_complete||current.properties!=self.original_properties))
    }
    fn action(&self,scene:&wam::Scene,world:&World)->Result<Action,String>{
        let g=&self.geo;
        if self.conflicts(scene){return Err("Cet élément a été modifié par un autre utilisateur. Sélectionne-le à nouveau avant d’enregistrer.".into());}
        if g.name.len()>128||g.w==0||g.h==0||g.w>16384||g.h>16384||g.x<0||g.y<0||
            i64::from(g.x)+i64::from(g.w)>world.width as i64*i64::from(world.tile_width)||
            i64::from(g.y)+i64::from(g.h)>world.height as i64*i64::from(world.tile_height){return Err("Coordonnées ou dimensions hors de la carte.".into());}
        if self.tab==Tab::Areas&&g.name.trim().is_empty(){return Err("La zone doit avoir un nom.".into());}
        let create=self.id.is_empty();let changed=self.properties!=self.original_properties;
        let props=if create||changed{
            if !self.properties_complete{return Err("Les propriétés de cet élément ne sont pas toutes disponibles.".into());}
            encode_properties(&self.properties).ok_or("Propriétés non valides ou trop volumineuses.")?
        }else{Vec::new()};
        let id=if create{uuid::Uuid::new_v4().to_string()}else{self.id.clone()};
        Ok(match self.tab{
            Tab::Areas if create=>Action::AreaCreate(AreaCreate{id,x:g.x,y:g.y,width:g.w,height:g.h,name:g.name.clone(),properties:props,modify_server_data:None}),
            Tab::Areas=>Action::AreaUpdate(AreaUpdate{id,name:Some(g.name.clone()),x:Some(g.x),y:Some(g.y),width:Some(g.w),height:Some(g.h),properties:props,modify_properties:changed.then_some(true),modify_server_data:None}),
            Tab::Objects=>{
                if !self.texture_ready{return Err("Les dimensions du modèle doivent être chargées.".into());}
                if create{
                    let (collection,prefab)=self.prefab.as_ref().filter(|key|scene.prefabs.contains_key(*key)).cloned().ok_or("Modèle indisponible.")?;
                    Action::ObjectCreate(ObjectCreate{id,x:g.x,y:g.y,collection,prefab,properties:props,name:Some(g.name.clone()),width:g.w,height:g.h,modify_server_data:None})
                }else{Action::ObjectUpdate(ObjectUpdate{id,x:g.x,y:g.y,properties:props,modify_properties:changed.then_some(true),name:Some(g.name.clone()),width:g.w,height:g.h})}
            }
        })
    }
}
#[derive(Clone)]
struct History{before:Action,after:Action}
#[derive(Clone,Copy)]
enum HistoryMode{Normal,Undo,Redo}
struct Pending{id:String,at:Instant,mode:HistoryMode,history:Option<History>,upload:Option<UploadTarget>}
fn geometry_inverse(action:&Action,scene:&wam::Scene)->Option<Action>{
    match action{
        Action::AreaUpdate(a) if a.modify_properties!=Some(true)&&a.modify_server_data!=Some(true)=>{
            let old=scene.areas.iter().find(|old|old.id==a.id)?;
            Some(Action::AreaUpdate(AreaUpdate{id:a.id.clone(),name:a.name.as_ref().map(|_|old.name.clone()),x:a.x.map(|_|old.x as i32),y:a.y.map(|_|old.y as i32),width:a.width.map(|_|old.width as u32),height:a.height.map(|_|old.height as u32),..Default::default()}))
        }
        Action::ObjectUpdate(a) if a.modify_properties!=Some(true)=>{
            let old=scene.objects.iter().find(|old|old.id==a.id)?;
            Some(Action::ObjectUpdate(ObjectUpdate{id:a.id.clone(),x:old.x as i32,y:old.y as i32,name:a.name.as_ref().map(|_|old.name.clone()),width:a.width,height:a.height,..Default::default()}))
        }
        _=>None,
    }
}
fn still_matches(action:&Action,scene:&wam::Scene)->bool{
    match action{
        Action::AreaUpdate(a)=>scene.areas.iter().find(|o|o.id==a.id).is_some_and(|o|
            a.name.as_ref().is_none_or(|n|n==&o.name)&&a.x.is_none_or(|x|x==o.x as i32)&&a.y.is_none_or(|y|y==o.y as i32)&&a.width.is_none_or(|w|w==o.width as u32)&&a.height.is_none_or(|h|h==o.height as u32)),
        Action::ObjectUpdate(a)=>scene.objects.iter().find(|o|o.id==a.id).is_some_and(|o|o.x as i32==a.x&&o.y as i32==a.y&&a.name.as_ref().is_none_or(|n|n==&o.name)),
        _=>false,
    }
}
type Catalogue=std::collections::BTreeMap<(String,String),(wam::PreparedPrefab,String)>;
// Only this module creates scoped commands after verifying the source and
// destination rectangles. Map-storage repeats the actual authorization.
pub struct ScopedObjectEdit(Edit);
impl ScopedObjectEdit{pub(crate) fn into_edit(self)->Edit{self.0}}
fn scoped_action_allowed(action:&Action,scene:&wam::Scene,uuid:Option<&str>)->bool{
    let existing=|id:&str|scene.objects.iter().find(|o|o.id==id).is_some_and(|o|scene.can_write_object(o,uuid));
    match action{
        Action::ObjectCreate(a)=>scene.can_write_rect(a.x as f32,a.y as f32,a.width as f32,a.height as f32,uuid),
        Action::ObjectUpdate(a)=>existing(&a.id)&&scene.can_write_rect(a.x as f32,a.y as f32,a.width as f32,a.height as f32,uuid),
        Action::ObjectDelete(a)=>existing(&a.id),
        _=>false,
    }
}
#[derive(Default)]
pub struct Editor{
    pub allowed:bool,pub visible:bool,
    scoped:bool,account_uuid:Option<String>,
    tab:Tab,form:Option<Form>,pending:Option<Pending>,status:String,
    search:String,catalogue_search:String,placing:bool,
    custom_loaded:bool,custom:Option<std::sync::mpsc::Receiver<Result<Catalogue,String>>>,
    undo:VecDeque<History>,redo:VecDeque<History>,
    seen:VecDeque<String>,
    upload_property:String,upload_path:String,upload_picker:crate::dialog::Picker,
}
impl Editor{
    pub fn update_access(&mut self,scene:&wam::Scene,uuid:Option<&str>){
        if self.account_uuid.as_deref()!=uuid{self.account_uuid=uuid.map(str::to_owned);}
        self.scoped=!self.allowed&&scene.has_object_write_access(uuid);
        if !self.allowed&&self.tab==Tab::Areas{self.tab=Tab::Objects;self.form=None;self.placing=false;}
        if !self.allowed&&!self.scoped{self.visible=false;self.form=None;self.placing=false;}
    }
    pub fn available(&self)->bool{self.allowed||self.scoped}
    pub fn incoming(&mut self,edit:Edit,scene:&mut wam::Scene,world:&mut World){
        if self.seen.iter().any(|id|id==&edit.id){return;}
        if !edit.id.is_empty(){self.seen.push_back(edit.id.clone());while self.seen.len()>256{self.seen.pop_front();}}
        let own=self.pending.as_ref().is_some_and(|p|p.id==edit.id);
        let pending=if own{self.pending.take()}else{None};
        if let Some(Action::Error(err))=edit.message.as_ref().and_then(|m|m.action.as_ref()){
            if own{self.status=format!("Modification refusée : {}",err.message.chars().take(200).collect::<String>());}return;
        }
        if let Some(Action::UploadFile(file))=edit.message.as_ref().and_then(|m|m.action.as_ref()){
            if let Some(target)=pending.and_then(|p|p.upload){
                if file.id==target.upload_id&&file.property_id==target.property&&file.name==target.name&&file.kind==target.kind{
                    let property=self.form.as_mut().and_then(|f|f.properties.iter_mut().find(|p|p.get("id").and_then(Json::as_str)==Some(target.property.as_str())));
                    if let Some(property)=property{
                        let (name,link)=if target.kind==0{("name","link")}else{("audioName","audioLink")};
                        property[name]=Json::String(target.name);property[link]=Json::String(target.link);
                        self.upload_path.clear();self.status="Fichier stocké par le serveur. Enregistre l’élément pour publier le lien.".into();
                    }else{self.status="Fichier stocké ; propriété absente du brouillon.".into();}
                }else{self.status="Confirmation de fichier inattendue.".into();}
            }
            return;
        }
        if apply(&edit,scene,world){
            if let Some(p)=pending{
                self.status="Modification confirmée par le serveur.".into();self.form=None;self.placing=false;
                match p.mode{
                    HistoryMode::Normal=>{self.redo.clear();if let Some(h)=p.history{self.undo.push_back(h);}}
                    HistoryMode::Undo=>{if let Some(h)=self.undo.pop_back(){self.redo.push_back(h);}}
                    HistoryMode::Redo=>{if let Some(h)=self.redo.pop_back(){self.undo.push_back(h);}}
                }
                while self.undo.len()>32{self.undo.pop_front();}while self.redo.len()>32{self.redo.pop_front();}
            }
        }else if own{self.status="Commande confirmée mais élément non résolu localement.".into();}
    }
    fn send(&mut self,session:&live::Session,scene:&wam::Scene,action:Action,mode:HistoryMode){
        if !self.available()||self.pending.is_some(){return;}
        if !self.allowed&&!scoped_action_allowed(&action,scene,self.account_uuid.as_deref()){
            self.status="Objet hors de votre zone d’écriture autorisée.".into();return;
        }
        let history=if matches!(mode,HistoryMode::Normal){geometry_inverse(&action,scene).map(|before|History{before,after:action.clone()})}else{None};
        let id=uuid::Uuid::new_v4().to_string();
        let data=Edit{id:id.clone(),message:Some(EditMessage{action:Some(action)})};
        let command=if self.allowed{live::Command::Edit(data)}else{live::Command::ScopedObject(ScopedObjectEdit(data))};
        if session.command(command).is_ok(){self.pending=Some(Pending{id,at:Instant::now(),mode,history,upload:None});self.status="En attente du serveur…".into();}
        else{self.status="Commande non envoyée.".into();}
    }
    fn upload(&mut self,session:&live::Session,scene:&wam::Scene){
        if !self.allowed||self.pending.is_some(){return;}
        let result=(||->Result<(UploadTarget,UploadFile),String>{
            let root=scene.document_root.as_ref().ok_or("Stockage de carte indisponible.")?;
            let form=self.form.as_ref().filter(|f|f.properties_complete).ok_or("Sélectionne un élément modifiable.")?;
            if form.conflicts(scene){return Err("L’élément a changé. Sélectionne-le à nouveau.".into());}
            let property=form.properties.iter().find(|p|p.get("id").and_then(Json::as_str)==Some(self.upload_property.as_str())).ok_or("Sélectionne une propriété.")?;
            let kind=match property.get("type").and_then(Json::as_str){Some("openFile")=>0,Some("playAudio")=>1,_=>return Err("Propriété non compatible.".into())};
            // Replacing an existing stored name could overwrite a live file before
            // the map edit is confirmed. Require an unassigned property or new name.
            let (target,mut file)=prepare_upload(root,&self.upload_property,&self.upload_path,kind)?;
            let existing=property.get(if kind==0{"name"}else{"audioName"}).and_then(Json::as_str);
            if existing==Some(target.name.as_str()){return Err("Choisis un nouveau nom pour remplacer un fichier existant.".into());}
            if !form.id.is_empty(){if form.tab==Tab::Areas{file.area_id=Some(form.id.clone());}else{file.entity_id=Some(form.id.clone());}}
            Ok((target,file))
        })();
        let (target,file)=match result{Ok(v)=>v,Err(e)=>{self.status=e;return;}};
        let id=uuid::Uuid::new_v4().to_string();
        let edit=Edit{id:id.clone(),message:Some(EditMessage{action:Some(Action::UploadFile(file))})};
        if session.command(live::Command::Edit(edit)).is_ok(){
            self.pending=Some(Pending{id,at:Instant::now(),mode:HistoryMode::Normal,history:None,upload:Some(target)});
            self.status="Envoi du fichier au stockage de carte…".into();
        }else{self.status="Fichier non envoyé.".into();}
    }
    pub fn select_object(&mut self,scene:&wam::Scene,id:&str){
        if !self.visible||!self.available()||self.pending.is_some(){return;}
        if let Some(object)=scene.objects.iter().find(|o|o.id==id&&(self.allowed||scene.can_write_object(o,self.account_uuid.as_deref()))){self.tab=Tab::Objects;self.form=Some(Form::object(object));self.placing=false;}
    }
    pub fn select_area(&mut self,scene:&wam::Scene,x:f32,y:f32){
        if !self.allowed||self.tab!=Tab::Areas||self.pending.is_some(){return;}
        if let Some(a)=scene.areas.iter().filter(|a|a.contains(x,y)&&valid(&a.id)).min_by(|a,b|(a.width*a.height).total_cmp(&(b.width*b.height))){self.form=Some(Form::area(a));}
    }
    pub fn place_at(&mut self,x:f32,y:f32)->bool{
        if self.placing&&self.pending.is_none(){if let Some(f)=&mut self.form{f.geo.x=x.floor() as i32;f.geo.y=y.floor() as i32;self.placing=false;return true;}}
        false
    }
    pub fn draft_rect(&self)->Option<(f32,f32,f32,f32)>{
        if !self.visible{return None;}
        self.form.as_ref().map(|f|(f.geo.x as f32,f.geo.y as f32,f.geo.w as f32,f.geo.h as f32))
    }
    pub fn areas_tab(&self)->bool{self.tab==Tab::Areas}
    pub fn ui(&mut self,ctx:&egui::Context,scene:&mut wam::Scene,world:&World,cache:&mut crate::sprites::Cache,session:&live::Session,x:i32,y:i32){
        if !self.available()||!self.visible||!scene.editable{self.upload_picker.reset();return;}
        if self.pending.as_ref().is_some_and(|p|p.at.elapsed()>Duration::from_secs(if p.upload.is_some(){60}else{20})){self.pending=None;self.status="Aucune confirmation du serveur.".into();}
        if self.pending.is_some(){ctx.request_repaint_after(Duration::from_secs(1));}
        if let Some(result)=self.custom.as_ref().map(|r|r.try_recv()){
            match result{
                Ok(Ok(items))=>{scene.merge_catalogue(items);self.custom=None;}
                Ok(Err(_))|Err(std::sync::mpsc::TryRecvError::Disconnected)=>{self.custom=None;}
                _=>{ctx.request_repaint_after(Duration::from_millis(150));}
            }
        }
        if self.tab==Tab::Objects&&!self.custom_loaded{
            self.custom_loaded=true;
            if let Some(root)=scene.document_root.clone(){
                let (tx,rx)=std::sync::mpsc::sync_channel(1);self.custom=Some(rx);let ctx=ctx.clone();
                std::thread::spawn(move||{let _=tx.send(wam::custom_catalogue(&root));ctx.request_repaint();});
            }
        }
        if self.pending.is_none(){
            if let Some(path)=ctx.input(|i|i.raw.dropped_files.iter().find_map(|f|f.path.clone())){
                if !self.upload_property.is_empty(){self.upload_path=path.to_string_lossy().into_owned();}
            }
        }
        egui::SidePanel::left("map_editor").default_width(310.).resizable(true).show(ctx,|ui|{
            ui.heading(if self.allowed{"Éditeur de carte"}else{"Décorer mon espace"});ui.small(&self.status);
            ui.add_enabled_ui(self.pending.is_none(),|ui|{
                ui.horizontal(|ui|{
                    for (tab,label) in [(Tab::Areas,"Zones"),(Tab::Objects,"Objets")]{
                        if tab==Tab::Areas&&!self.allowed{continue;}
                        if ui.selectable_label(self.tab==tab,label).clicked()&&self.tab!=tab{self.tab=tab;self.form=None;self.search.clear();self.placing=false;}
                    }
                });
                let mut hist=None;
                ui.horizontal(|ui|{
                    if ui.add_enabled(!self.undo.is_empty(),egui::Button::new("Annuler déplacement")).clicked(){hist=Some(HistoryMode::Undo);}
                    if ui.add_enabled(!self.redo.is_empty(),egui::Button::new("Rétablir")).clicked(){hist=Some(HistoryMode::Redo);}
                });
                if let Some(mode)=hist{
                    let pair=match mode{HistoryMode::Undo=>self.undo.back().map(|h|(&h.after,&h.before)),HistoryMode::Redo=>self.redo.back().map(|h|(&h.before,&h.after)),_=>None};
                    if let Some((expected,action))=pair{
                        if still_matches(expected,scene){let action=action.clone();self.send(session,scene,action,mode);}
                        else{self.status="Annulation refusée : l’élément a changé depuis cette commande.".into();}
                    }
                }
                if self.tab==Tab::Areas&&ui.button("Nouvelle zone").clicked(){self.form=Some(Form::new_area(x,y));self.placing=true;}
                ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Rechercher dans la carte"));
                let filter=self.search.to_lowercase();
                egui::ScrollArea::vertical().id_salt("placed_items").max_height(150.).show(ui,|ui|{
                    if self.tab==Tab::Areas{
                        for a in scene.areas.iter().filter(|a|valid(&a.id)&&a.name.to_lowercase().contains(&filter)).take(250){
                            if ui.selectable_label(self.form.as_ref().is_some_and(|f|f.id==a.id),a.name.as_str()).clicked(){self.form=Some(Form::area(a));self.placing=false;}
                        }
                    }else{
                        for o in scene.objects.iter().filter(|o|self.allowed||scene.can_write_object(o,self.account_uuid.as_deref())).filter(|o|o.name.to_lowercase().contains(&filter)||o.prefab.1.to_lowercase().contains(&filter)||scene.prefabs.get(&o.prefab).is_some_and(|(p,_)|p.label.to_lowercase().contains(&filter))).take(250){
                            let label=if o.name.is_empty(){scene.prefabs.get(&o.prefab).map(|(p,_)|p.label.as_str()).unwrap_or(o.prefab.1.as_str())}else{o.name.as_str()};
                            if ui.selectable_label(self.form.as_ref().is_some_and(|f|f.id==o.id),label).clicked(){self.form=Some(Form::object(o));self.placing=false;}
                        }
                    }
                });
                if self.tab==Tab::Objects{
                    ui.collapsing("Ajouter un objet du catalogue",|ui|{
                        ui.add(egui::TextEdit::singleline(&mut self.catalogue_search).hint_text("Modèle ou collection"));
                        let filter=self.catalogue_search.to_lowercase();
                        egui::ScrollArea::vertical().id_salt("prefab_list").max_height(160.).show(ui,|ui|{
                            for (key,(prefab,_)) in scene.prefabs.iter().filter(|((c,id),(p,_))|c.to_lowercase().contains(&filter)||id.to_lowercase().contains(&filter)||p.label.to_lowercase().contains(&filter)).take(200){
                                if ui.button(format!("{} · {}",prefab.label,key.0)).clicked(){self.form=Some(Form::new_object(x,y,key.clone()));self.placing=true;}
                            }
                        });
                        if self.custom.is_some(){ui.small("Chargement des modèles personnalisés…");}
                    });
                }
                let mut action=None;let mut error=None;let mut upload=false;
                egui::ScrollArea::vertical().id_salt("editor_form").show(ui,|ui|{
                    if let Some(form)=&mut self.form{
                        ui.separator();ui.label("Nom");ui.text_edit_singleline(&mut form.geo.name);
                        if let Some(key)=&form.prefab{
                            if let Some((_,url))=scene.prefabs.get(key){
                                if let Some(texture)=cache.get(url){
                                    let size=texture.size_vec2();let factor=(120./size.x.max(size.y)).min(1.);
                                    ui.image((texture.id(),size*factor));form.geo.w=size.x as u32;form.geo.h=size.y as u32;form.texture_ready=true;
                                }else{ui.small("Chargement du modèle…");}
                            }
                        }
                        ui.horizontal(|ui|{
                            ui.label("X");ui.add(egui::DragValue::new(&mut form.geo.x).range(0..=262144));
                            ui.label("Y");ui.add(egui::DragValue::new(&mut form.geo.y).range(0..=262144));
                        });
                        if form.tab==Tab::Areas{
                            ui.horizontal(|ui|{ui.label("L");ui.add(egui::DragValue::new(&mut form.geo.w).range(1..=16384));ui.label("H");ui.add(egui::DragValue::new(&mut form.geo.h).range(1..=16384));});
                        }
                        if ui.button(if self.placing{"Clique sur la carte…"}else{"Positionner sur la carte"}).clicked(){self.placing=!self.placing;}
                        if form.properties_complete{crate::property_edit::ui(ui,&mut form.properties,form.tab==Tab::Objects);}
                        else{ui.small("Propriétés non modifiables : l’intégralité de leurs données n’est pas disponible.");}
                        if self.allowed&&form.properties_complete&&scene.document_root.is_some(){
                            let files=form.properties.iter().filter_map(|p|{
                                let kind=p.get("type")?.as_str()?;
                                if !matches!(kind,"openFile"|"playAudio"){return None;}
                                Some((p.get("id")?.as_str()?.to_owned(),if kind=="openFile"{"Document"}else{"Son"}))
                            }).collect::<Vec<_>>();
                            if !files.is_empty(){
                                ui.collapsing("Fichier de carte",|ui|{
                                    if !files.iter().any(|(id,_)|id==&self.upload_property){self.upload_property=files[0].0.clone();self.upload_path.clear();}
                                    egui::ComboBox::from_id_salt("map_upload_property").selected_text(files.iter().position(|(id,_)|id==&self.upload_property).map(|i|format!("{} {}",files[i].1,i+1)).unwrap_or_default()).show_ui(ui,|ui|{
                                        for (i,(id,label)) in files.iter().enumerate(){ui.selectable_value(&mut self.upload_property,id.clone(),format!("{label} {}",i+1));}
                                    });
                                    ui.small("Glisse ou choisis un document/son (1 Mio maximum).");
                                    let scope=format!("{}:{}",form.id,self.upload_property);
                                    if let Some(error)=self.upload_picker.path_field(ui,&mut self.upload_path,crate::dialog::Mode::Open,"Choisir le fichier de carte",&scope){self.status=error;}
                                    if ui.add_enabled(!self.upload_picker.pending()&&!self.upload_path.trim().is_empty(),egui::Button::new("Téléverser")).clicked(){upload=true;}
                                });
                            }
                        }
                        if ui.button("Enregistrer").clicked(){match form.action(scene,world){Ok(a)=>action=Some(a),Err(e)=>error=Some(e),}}
                        if valid(&form.id){
                            ui.menu_button("Supprimer",|ui|{if ui.button("Confirmer la suppression").clicked(){if form.conflicts(scene){error=Some("L’élément a été modifié ; sélectionne-le à nouveau.".into());}else{action=Some(if form.tab==Tab::Areas{Action::AreaDelete(Id{id:form.id.clone()})}else{Action::ObjectDelete(Id{id:form.id.clone()})});}ui.close_menu();}});
                        }
                    }
                });
                if let Some(error)=error{self.status=error;}
                if upload{self.upload(session,scene);}
                else if let Some(action)=action{self.send(session,scene,action,HistoryMode::Normal);}
            });
        });
    }
}
#[cfg(test)]
mod tests{
    #[test]fn restricted_object_changes_stay_in_authorized_rectangle(){
        let mut scene=crate::wam::Scene::default();
        scene.areas.push(serde_json::from_str(r#"{"id":"desk","x":0,"y":0,"width":100,"height":100,"properties":[{"type":"personalAreaPropertyData","ownerId":"owner"}]}"#).unwrap());
        let action=super::Action::ObjectCreate(super::ObjectCreate{x:10,y:10,width:32,height:32,..Default::default()});
        assert!(super::scoped_action_allowed(&action,&scene,Some("owner")));
        assert!(!super::scoped_action_allowed(&action,&scene,Some("other")));
        let outside=super::Action::ObjectCreate(super::ObjectCreate{x:90,y:90,width:32,height:32,..Default::default()});
        assert!(!super::scoped_action_allowed(&outside,&scene,Some("owner")));
        assert!(!super::scoped_action_allowed(&super::Action::AreaDelete(super::Id{id:"desk".into()}),&scene,Some("owner")));
    }
    #[test]fn file_upload_wire_and_path(){
        use prost::Message;
        let root=url::Url::parse("https://storage.example/map-storage/").unwrap();
        let file=super::upload_target(&root,"prop-id","Mon document.pdf",0).unwrap();
        assert_eq!(file.link,"https://storage.example/map-storage/private/files/Mon%20document-prop-id.pdf");
        assert!(super::upload_target(&root,"../bad","a.pdf",0).is_err());
        assert!(super::upload_target(&root,"good","a.exe",0).is_err());
        assert!(super::upload_target(&root,"good","a.pdf",1).is_err());
        let sound=super::upload_target(&root,"id","track.ogg",1).unwrap();
        assert!(sound.link.contains("/assets/sounds/track-id.ogg"));
        let message=super::EditMessage{action:Some(super::Action::UploadFile(super::UploadFile{file:vec![1,2],..Default::default()}))};
        assert_eq!(message.encode_to_vec()[0],0x6a);
    }
    #[test]fn properties_roundtrip_unknown_fields(){
        let props:Vec<serde_json::Value>=serde_json::from_str(r#"[{"id":"a","type":"matrixRoomPropertyData","displayName":"A","serverData":{"matrixRoomId":"!a:b"},"future":{"data":[1.5,true,null]}}]"#).unwrap();
        let data=super::encode_properties(&props).unwrap();
        assert_eq!(super::area_properties(data),props);
        assert!(super::encode_properties(&[serde_json::json!({"type":"silent"})]).is_none());
    }
    #[test]fn history_refuses_concurrent_geometry_change(){
        let mut scene=crate::wam::Scene::default();
        scene.areas.push(serde_json::from_str(r#"{"id":"a","name":"Salle","x":16,"y":32,"width":32,"height":32}"#).unwrap());
        let action=super::Action::AreaUpdate(super::AreaUpdate{id:"a".into(),x:Some(48),..Default::default()});
        let before=super::geometry_inverse(&action,&scene).unwrap();
        assert!(super::still_matches(&before,&scene));
        scene.areas[0].x=48.;
        assert!(super::still_matches(&action,&scene));
        scene.areas[0].x=64.;
        assert!(!super::still_matches(&action,&scene));
    }
    #[test]fn updates_only_declared_fields(){
        let mut world=crate::world::World::demo();
        let mut scene=crate::wam::Scene::default();
        scene.areas.push(serde_json::from_str(r#"{"id":"a","x":0,"y":0,"width":32,"height":32,"properties":[{"type":"silent"}]}"#).unwrap());
        let e=super::Edit{id:"c".into(),message:Some(super::EditMessage{action:Some(super::Action::AreaUpdate(super::AreaUpdate{id:"a".into(),x:Some(64),..Default::default()}))})};
        assert!(super::apply(&e,&mut scene,&mut world));assert_eq!(scene.areas[0].x,64.);assert_eq!(scene.areas[0].properties.len(),1);
    }
}
