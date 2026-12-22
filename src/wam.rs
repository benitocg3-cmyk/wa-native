//! WorkAdventure map document and runtime entity collection adapter.
use crate::{network, world::World};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::BTreeMap;
use url::Url;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub map_url: String,
    #[serde(default)] entities: BTreeMap<String, Entity>,
    #[serde(default)] areas: Vec<Area>,
    #[serde(default)] entity_collections: Vec<CollectionSource>,
    #[serde(default)] settings:Option<crate::broadcast::Settings>,
}
#[derive(Deserialize)]
struct Entity {
    x: f32, y: f32,
    #[serde(default)] name:Option<String>,
    #[serde(default)] properties:Option<Vec<serde_json::Value>>,
    #[serde(rename = "prefabRef")] prefab_ref: Option<PrefabRef>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrefabRef { collection_name: String, id: String }
#[derive(Deserialize)]
struct CollectionSource { url: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Collection { collection_name: String, version:Option<String>, collection: Vec<serde_json::Value> }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Prefab {
    id: Option<String>, image_path: String,
    name:Option<String>,color:Option<String>,direction:Option<String>,
    collision_grid: Option<Vec<Vec<u8>>>,
    depth_offset: Option<f32>,
}
#[derive(Clone,Deserialize)]
pub struct Area {
    #[serde(default)] pub id:String,
    pub x: f32, pub y: f32, pub width: f32, pub height: f32,
    #[serde(default)] pub name: String,
    #[serde(default)] pub properties: Vec<serde_json::Value>,
}
impl Area {
    pub fn restricted(&self) -> bool {
        self.properties.iter().any(|p| matches!(p.get("type").and_then(|v|v.as_str()),
            Some("restrictedRightsPropertyData" | "personalAreaPropertyData" | "lockableAreaPropertyData" | "maxUsersInAreaPropertyData")))
    }
    pub fn permitted(&self,tags:&[String])->bool{
        self.properties.iter().all(|p|{
            if p.get("type").and_then(|v|v.as_str())!=Some("restrictedRightsPropertyData"){return true;}
            let read=p.get("readTags").and_then(|v|v.as_array());
            let write=p.get("writeTags").and_then(|v|v.as_array());
            read.into_iter().flatten().chain(write.into_iter().flatten()).filter_map(|v|v.as_str())
                .any(|right|tags.iter().any(|tag|tag==right))
        })
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}
#[derive(Clone)]
pub(crate) struct PreparedPrefab{depth_offset:f32,blocked:Vec<(u8,u8)>,pub(crate) label:String}
pub struct Object { pub id:String,pub x: f32, pub y: f32, pub depth_offset: f32, pub url: String, pub(crate) prefab:(String,String), pub size:(f32,f32), pub interaction:Option<Box<crate::objects::Info>>,
    pub(crate) name:String,pub(crate) properties_json:Option<Box<str>>,pub(crate) properties_complete:bool,
}
impl Object{
    fn properties(&mut self,values:Vec<serde_json::Value>,budget:usize,complete:bool)->usize{
        let raw=if complete&&!values.is_empty(){serde_json::to_string(&values).ok().filter(|s|s.len()<=budget.min(65536)).map(String::into_boxed_str)}else{None};
        self.properties_complete=complete&&(values.is_empty()||raw.is_some());
        let used=raw.as_ref().map(|s|s.len()).unwrap_or(0);
        self.properties_json=raw;
        self.interaction=crate::objects::Info::parse(Some(self.name.clone()),values);
        used
    }
}
const OBJECT_PROPERTY_BUDGET:usize=4*1024*1024;
#[derive(Default)]
pub struct Scene {
    pub objects:Vec<Object>, pub areas:Vec<Area>, pub unresolved:usize,
    pub(crate) prefabs:BTreeMap<(String,String),(PreparedPrefab,String)>,
    pub(crate) base_obstacles:Vec<bool>,
    pub(crate) prefab_ids:BTreeMap<String,(String,String)>,
    pub collection_failures:usize,
    pub(crate) document_root:Option<Url>,
    pub(crate) object_property_bytes:usize,
    pub editable:bool,
    pub(crate) tags:Vec<String>,
    pub(crate) settings:crate::broadcast::Settings,
    pub(crate) access_editor:bool,
    pub(crate) area_state:BTreeMap<(String,String,String),bool>,
    pub(crate) area_exit_allowed:std::collections::BTreeSet<String>,
}

fn resource(base: &Url, reference: &str) -> Result<Url, String> {
    let candidate = base.join(reference).map_err(|_| "URL de ressource WAM invalide.")?;
    if base.scheme() == "https" && candidate.scheme() != "https" {
        return Err("Ressource WAM sans HTTPS refusée.".into());
    }
    network::validated_url(candidate.as_str())
}
fn fetch<T: serde::de::DeserializeOwned>(client: &Client, url: &Url) -> Result<T, String> {
    let data = network::bytes(client.get(url.clone()).send().map_err(|_| "Ressource WAM inaccessible.")?)?;
    serde_json::from_slice(&data).map_err(|_| "Document WAM/collection incompatible.".into())
}
impl Document {
    pub fn load(client: &Client, url: &Url) -> Result<Self, String> { fetch(client, url) }
    pub fn tiled_url(&self, base: &Url) -> Result<Url, String> { resource(base, &self.map_url) }
    pub fn has_entities(&self)->bool{!self.entities.is_empty()}
    pub fn instantiate(self, client: &Client, base: &Url, room:&Url, additional_collections: &[String], custom_collections:&[String], world: &mut World) -> Scene {
        let mut scene = Scene { areas: self.areas.into_iter().take(10000).collect(), base_obstacles:world.obstacles.clone(),editable:true,settings:self.settings.unwrap_or_default(),..Scene::default() };
        let mut prefabs = BTreeMap::new();
        let mut collision_budget=0usize;
        let mut ids=BTreeMap::new();
        let mut seen=std::collections::BTreeSet::new();
        let declared = self.entity_collections.into_iter().map(|s| s.url);
        for (reference,custom) in declared.chain(additional_collections.iter().cloned()).map(|r|(r,false))
            .chain(custom_collections.iter().cloned().map(|r|(r,true))).take(40) {
            // Custom collection is implicit. Only request it when a placed
            // object actually requires a prefab not present in the declared catalogues.
            if custom && self.entities.values().all(|e|e.prefab_ref.as_ref().is_some_and(|r|ids.contains_key(&r.id))){break;}
            let mut candidates=Vec::new();
            for origin in [room,base]{
                if let Ok(url)=resource(origin,&reference){if !candidates.contains(&url){candidates.push(url);}}
            }
            let mut loaded=None;
            let mut tried=false;
            for url in candidates{
                if !seen.insert(url.clone()){continue;}
                tried=true;
                let Ok(response)=client.get(url).send() else{continue};
                let final_url=response.url().clone();
                let Ok(data)=network::bytes(response) else{continue};
                let Ok(collection)=serde_json::from_slice::<Collection>(&data) else{continue};
                loaded=Some((final_url,collection));break;
            }
            let Some((url,collection))=loaded else{if tried && !custom{scene.collection_failures+=1;}continue;};
            let legacy=collection.version.as_deref().unwrap_or("0.0")=="0.0";
            for raw in collection.collection.into_iter().take(5000) {
                if prefabs.len() >= 10_000 { break; }
                let Ok(prefab)=serde_json::from_value::<Prefab>(raw) else{continue;};
                let mut keys=Vec::new();
                if let Some(id)=prefab.id.as_ref(){if !id.is_empty(){keys.push(id.clone());}}
                if legacy{
                    if let (Some(name),Some(color),Some(direction))=(&prefab.name,&prefab.color,&prefab.direction){
                        let id=format!("{}:{name}:{color}:{direction}",collection.collection_name);
                        if !keys.contains(&id){keys.push(id);}
                    }
                }
                if keys.is_empty(){continue;}
                let Ok(image) = resource(&url, &prefab.image_path) else { continue };
                let mut blocked=Vec::new();
                for (y,row) in prefab.collision_grid.as_deref().unwrap_or(&[]).iter().take(128).enumerate(){
                    for (x,value) in row.iter().take(128).enumerate(){if *value==1{blocked.push((x as u8,y as u8));}}
                }
                let cost=blocked.len().saturating_mul(keys.len());
                if collision_budget.saturating_add(cost)>1_000_000{continue;}
                collision_budget+=cost;
                let label=[prefab.name.as_deref(),prefab.color.as_deref(),prefab.direction.as_deref()].into_iter().flatten().filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" · ");
                let label=if label.is_empty(){keys[0].chars().take(128).collect()}else{label.chars().take(160).collect()};
                let prepared=PreparedPrefab{depth_offset:prefab.depth_offset.unwrap_or(0.),blocked,label};
                for id in keys{
                    let key=(collection.collection_name.clone(),id.clone());
                    ids.insert(id,key.clone());
                    prefabs.insert(key,(prepared.clone(),image.to_string()));
                }
            }
        }
        let entity_count = self.entities.len();
        scene.unresolved += entity_count.saturating_sub(10_000);
        for (id, entity) in self.entities.into_iter().take(10_000) {
            let Some(reference) = entity.prefab_ref else { scene.unresolved += 1; continue };
            let key=(reference.collection_name,reference.id);
            let key=if prefabs.contains_key(&key){key}else{ids.get(&key.1).cloned().unwrap_or(key)};
            let Some((prefab, image)) = prefabs.get(&key) else {
                scene.unresolved += 1; continue;
            };
            if !entity.x.is_finite() || !entity.y.is_finite() { scene.unresolved += 1; continue; }
            let mut object=Object { id,x: entity.x, y: entity.y,
                depth_offset: prefab.depth_offset, url: image.clone(),prefab:key,size:(32.,32.),interaction:None,name:entity.name.unwrap_or_default().chars().take(128).collect(),properties_json:None,properties_complete:true };
            let values=entity.properties.unwrap_or_default();let complete=values.len()<=128;
            scene.object_property_bytes+=object.properties(values,OBJECT_PROPERTY_BUDGET.saturating_sub(scene.object_property_bytes),complete);
            scene.objects.push(object);
        }
        scene.prefabs=prefabs;scene.prefab_ids=ids;scene.refresh_collisions(world);
        // Prefer a default WAM start area with a walkable tile.
        if let Some(area) = scene.areas.iter().find(|a| a.properties.iter().any(|p|
            p.get("type").and_then(|v| v.as_str()) == Some("start") &&
            p.get("isDefault").and_then(|v| v.as_bool()) == Some(true))) {
            let tw = world.tile_width as f32; let th = world.tile_height as f32;
            'search: for y in 0..world.height as i32 {
                for x in 0..world.width as i32 {
                    if area.contains((x as f32 + 0.5)*tw,(y as f32 + 0.5)*th) && world.can_walk(x,y) {
                        world.spawn = (x,y); break 'search;
                    }
                }
            }
        }
        world.ensure_spawn();
        scene
    }
}
impl Scene{
    fn dynamically_blocked(&self,area:&Area)->bool{
        area.properties.iter().any(|p|{
            let kind=p.get("type").and_then(|v|v.as_str());
            let key=match kind{
                Some("lockableAreaPropertyData")=>"lock",
                Some("maxUsersInAreaPropertyData")=>{
                    if p.get("maxUsers").and_then(|v|v.as_u64())==Some(0){return true;} "maxUsersReached"
                },
                _=>return false,
            };
            let Some(id)=p.get("id").and_then(|v|v.as_str()) else{return false;};
            self.area_state.get(&(area.id.clone(),id.into(),key.into())).copied().unwrap_or(false)
        })
    }
    pub fn can_enter(&self,area:&Area)->bool{
        (self.access_editor||area.permitted(&self.tags))&&
            (!self.dynamically_blocked(area)||self.area_exit_allowed.contains(&area.id))
    }
    pub fn set_tags(&mut self,tags:Vec<String>,world:&mut World){self.tags=tags.into_iter().take(512).collect();self.refresh_collisions(world);}
    pub fn set_editor_access(&mut self,allowed:bool,world:&mut World){self.access_editor=allowed;self.refresh_collisions(world);}
    pub fn clear_access(&mut self,world:&mut World){
        self.tags.clear();self.access_editor=false;self.area_state.clear();self.area_exit_allowed.clear();self.refresh_collisions(world);
    }
    pub fn apply_area_variables(&mut self,vars:Vec<crate::protocol::AreaVariable>,world:&mut World,pos:(f32,f32)){
        let mut changed=false;
        for v in vars.into_iter().take(20000){
            if !matches!(v.key.as_str(),"lock"|"maxUsersReached")||v.area_id.len()>128||v.property_id.len()>128{continue;}
            let Ok(value)=serde_json::from_str::<bool>(&v.value) else{continue;};
            let Some(area)=self.areas.iter().find(|a|a.id==v.area_id) else{continue;};
            if !area.properties.iter().any(|p|p.get("id").and_then(|x|x.as_str())==Some(v.property_id.as_str())
                &&matches!((p.get("type").and_then(|x|x.as_str()),v.key.as_str()),(Some("lockableAreaPropertyData"),"lock")|(Some("maxUsersInAreaPropertyData"),"maxUsersReached"))){continue;}
            let key=(v.area_id,v.property_id,v.key);
            if self.area_state.len()>=20000&&!self.area_state.contains_key(&key){continue;}
            if self.area_state.insert(key,value)!=Some(value){
                changed=true;
                if value&&area.contains(pos.0,pos.1){self.area_exit_allowed.insert(area.id.clone());}
            }
        }
        if changed{self.refresh_collisions(world);}
    }
    pub fn update_access_position(&mut self,world:&mut World,pos:(f32,f32)){
        if self.area_exit_allowed.is_empty(){return;}
        let old=self.area_exit_allowed.len();
        self.area_exit_allowed.retain(|id|self.areas.iter().any(|a|&a.id==id&&a.contains(pos.0,pos.1)));
        if self.area_exit_allowed.len()!=old{self.refresh_collisions(world);}
    }
    pub fn refresh_collisions(&self,world:&mut World){
        if self.base_obstacles.len()!=world.obstacles.len(){return;}
        world.obstacles.clone_from(&self.base_obstacles);
        for area in &self.areas{if !self.can_enter(area){block_rect(world,area.x,area.y,area.width,area.height);}}
        for entity in &self.objects{
            if let Some((prefab,_))=self.prefabs.get(&entity.prefab){
                for &(col,row) in &prefab.blocked{block_rect(world,entity.x+col as f32*32.,entity.y+row as f32*32.,32.,32.);}
            }
        }
    }
    fn writable_area(&self,area:&Area,uuid:Option<&str>)->bool{
        area.properties.iter().any(|p|match p.get("type").and_then(serde_json::Value::as_str){
            Some("personalAreaPropertyData")=>uuid.is_some_and(|id|!id.is_empty()&&p.get("ownerId").and_then(serde_json::Value::as_str)==Some(id)),
            Some("restrictedRightsPropertyData")=>p.get("writeTags").and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str).any(|tag|self.tags.iter().any(|t|t==tag)),
            _=>false,
        })
    }
    pub fn has_object_write_access(&self,uuid:Option<&str>)->bool{
        self.access_editor||self.areas.iter().any(|a|self.writable_area(a,uuid))
    }
    pub fn can_write_rect(&self,x:f32,y:f32,w:f32,h:f32,uuid:Option<&str>)->bool{
        if ![x,y,w,h].iter().all(|n|n.is_finite())||w<=0.||h<=0.{return false;}
        self.access_editor||self.areas.iter().any(|a|self.writable_area(a,uuid)&&x>=a.x&&y>=a.y&&x+w<=a.x+a.width&&y+h<=a.y+a.height)
    }
    pub fn can_write_object(&self,o:&Object,uuid:Option<&str>)->bool{self.can_write_rect(o.x,o.y,o.size.0,o.size.1,uuid)}
    /// Entity access is evaluated separately from collision and occupancy state.
    pub fn can_read_object(&self,object:&Object)->bool{
        self.access_editor||self.areas.iter().filter(|a|a.contains(object.x+object.size.0/2.,object.y+object.size.1/2.)).all(|a|a.permitted(&self.tags))
    }
    pub fn upsert_object(&mut self,id:String,x:i32,y:i32,collection:String,prefab_id:String)->bool{
        if self.objects.len()>=10000&&!self.objects.iter().any(|o|o.id==id){return false;}
        let key=(collection,prefab_id);
        let key=if self.prefabs.contains_key(&key){key}else{self.prefab_ids.get(&key.1).cloned().unwrap_or(key)};
        let Some((prefab,url))=self.prefabs.get(&key) else{return false};
        let object=Object{id:id.clone(),x:x as f32,y:y as f32,depth_offset:prefab.depth_offset,url:url.clone(),prefab:key,size:(32.,32.),interaction:None,name:String::new(),properties_json:None,properties_complete:true};
        if let Some(old)=self.objects.iter_mut().find(|o|o.id==id){self.object_property_bytes=self.object_property_bytes.saturating_sub(old.properties_json.as_ref().map(|s|s.len()).unwrap_or(0));*old=object;}else{self.objects.push(object);}
        true
    }
    pub fn object_metadata(&mut self,id:&str,name:Option<String>,properties:Option<Vec<serde_json::Value>>,complete:bool){
        let Some(object)=self.objects.iter_mut().find(|o|o.id==id)else{return;};
        if let Some(name)=name{object.name=name.chars().take(128).collect();if let Some(info)=object.interaction.as_mut(){info.name=object.name.clone();}}
        if let Some(values)=properties{
            self.object_property_bytes=self.object_property_bytes.saturating_sub(object.properties_json.as_ref().map(|s|s.len()).unwrap_or(0));
            self.object_property_bytes+=object.properties(values,OBJECT_PROPERTY_BUDGET.saturating_sub(self.object_property_bytes),complete);
        }
    }
    pub fn remove_object(&mut self,id:&str){
        if let Some(i)=self.objects.iter().position(|o|o.id==id){
            let object=self.objects.remove(i);self.object_property_bytes=self.object_property_bytes.saturating_sub(object.properties_json.as_ref().map(|s|s.len()).unwrap_or(0));
        }
    }
    pub fn merge_catalogue(&mut self,items:BTreeMap<(String,String),(PreparedPrefab,String)>){
        for (key,value) in items{
            if self.prefabs.len()>=10000{break;}
            if !self.prefabs.contains_key(&key){self.prefab_ids.entry(key.1.clone()).or_insert_with(||key.clone());self.prefabs.insert(key,value);}
        }
    }

}
pub(crate) fn custom_catalogue(root:&Url)->Result<BTreeMap<(String,String),(PreparedPrefab,String)>,String>{
    let url=resource(root,"assets/entities/entities.json")?;
    let client=network::asset_client()?;
    let response=client.get(url).send().map_err(|_|"Catalogue personnalisé inaccessible.")?;
    let final_url=response.url().clone();
    if final_url.origin()!=root.origin(){return Err("Redirection du catalogue personnalisé refusée.".into());}
    let collection:Collection=serde_json::from_slice(&network::bytes(response)?).map_err(|_|"Catalogue personnalisé incompatible.")?;
    let mut result=BTreeMap::new();let mut budget=0usize;
    for value in collection.collection.into_iter().take(5000){
        let Ok(p)=serde_json::from_value::<Prefab>(value)else{continue;};
        let Some(id)=p.id.filter(|s|!s.is_empty()&&s.len()<=512)else{continue;};
        let Ok(image)=resource(&final_url,&p.image_path)else{continue;};
        let mut blocked=Vec::new();
        for (y,row) in p.collision_grid.as_deref().unwrap_or(&[]).iter().take(128).enumerate(){
            for (x,n) in row.iter().take(128).enumerate(){if *n==1{blocked.push((x as u8,y as u8));}}
        }
        if budget.saturating_add(blocked.len())>250000{continue;}budget+=blocked.len();
        let label=p.name.as_deref().unwrap_or(&id).chars().take(160).collect();
        result.insert((collection.collection_name.clone(),id),(PreparedPrefab{depth_offset:p.depth_offset.unwrap_or(0.),blocked,label},image.to_string()));
    }
    Ok(result)
}

fn block_rect(world: &mut World, x: f32, y: f32, w: f32, h: f32) {
    let tw=world.tile_width as f32; let th=world.tile_height as f32;
    let x0=(x/tw).floor().clamp(0., world.width as f32) as usize;
    let y0=(y/th).floor().clamp(0., world.height as f32) as usize;
    let x1=((x+w)/tw).ceil().clamp(0., world.width as f32) as usize;
    let y1=((y+h)/th).ceil().clamp(0., world.height as f32) as usize;
    for row in y0..y1 { for col in x0..x1 { world.obstacles[row*world.width+col]=true; } }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn access_control_area_is_recognized() {
        let area: Area = serde_json::from_str(r#"{"x":0,"y":0,"width":32,"height":32,"properties":[{"type":"restrictedRightsPropertyData","readTags":["member"]}]}"#).unwrap();
        assert!(area.restricted());
    }
    #[test] fn lockable_area_follows_server_state_and_allows_exit(){
        let mut world=World::demo();
        let area:Area=serde_json::from_str(r#"{"id":"a","x":32,"y":32,"width":32,"height":32,"properties":[{"type":"lockableAreaPropertyData","id":"p"}]}"#).unwrap();
        let mut scene=Scene{areas:vec![area],base_obstacles:world.obstacles.clone(),..Default::default()};
        assert!(scene.can_enter(&scene.areas[0]));
        scene.apply_area_variables(vec![crate::protocol::AreaVariable{area_id:"a".into(),property_id:"p".into(),key:"lock".into(),value:"true".into()}],&mut world,(48.,48.));
        assert!(scene.can_enter(&scene.areas[0]));
        scene.update_access_position(&mut world,(80.,80.));
        assert!(!scene.can_enter(&scene.areas[0]));
        assert!(!world.can_walk(1,1));
        scene.apply_area_variables(vec![crate::protocol::AreaVariable{area_id:"a".into(),property_id:"p".into(),key:"lock".into(),value:"false".into()}],&mut world,(80.,80.));
        assert!(scene.can_enter(&scene.areas[0]));
    }
    #[test] fn broadcast_requires_declared_sound(){
        let properties=serde_json::from_str(r#"[{"type":"playAudio","audioLink":"s.ogg","playForAllUsers":true,"audibleRadius":100}]"#).unwrap();
        let info=crate::objects::Info::parse(None,properties);
        let object=Object{id:"radio".into(),x:32.,y:32.,depth_offset:0.,url:String::new(),prefab:(String::new(),String::new()),size:(32.,32.),interaction:info,name:String::new(),properties_json:None,properties_complete:true};
        let scene=Scene{objects:vec![object],..Default::default()};
        let msg=|url:&str|crate::protocol::EntityMessage{id:"radio".into(),event:Some(crate::protocol::EntityEvent{sound:Some(crate::protocol::EntitySound{url:url.into()})})};
        let map="https://example.org/a.wam";
        assert!(crate::objects::broadcast(&scene,map,msg("s.ogg"),(40.,40.)).is_some());
        assert!(crate::objects::broadcast(&scene,map,msg("https://other.example/a.ogg"),(40.,40.)).is_none());
        assert!(crate::objects::broadcast(&scene,map,msg("s.ogg"),(500.,500.)).is_none());
    }
    #[test] fn rectangle_collision_uses_map_tile_dimensions() {
        let mut world = World::demo();
        block_rect(&mut world, 32., 32., 32., 32.);
        assert!(!world.can_walk(1,1));
    }
}
