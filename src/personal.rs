//! Personal areas use the same server-authorized map-storage command as the web
//! client. Only the name/owner of a declared dynamic desk is changed.
use crate::{live,mapedit,protocol,wam};
use eframe::egui;
use serde_json::Value;
use std::{collections::BTreeMap,time::{Duration,Instant}};
const FREE_NAME:&str="Bureau disponible";

fn property(area:&wam::Area)->Option<&Value>{
    area.properties.iter().find(|p|p.get("type").and_then(Value::as_str)==Some("personalAreaPropertyData"))
}
fn owner(p:&Value)->Option<&str>{p.get("ownerId").and_then(Value::as_str).filter(|s|!s.is_empty())}
fn dynamic(p:&Value)->bool{p.get("accessClaimMode").and_then(Value::as_str)==Some("dynamic")}
fn allowed(p:&Value,tags:&[String])->bool{
    p.get("allowedTags").and_then(Value::as_array).is_some_and(|v|v.is_empty()||v.iter().filter_map(Value::as_str).any(|s|tags.iter().any(|t|t==s)))
}
pub struct Change(mapedit::Edit);
impl Change{pub(crate) fn into_edit(self)->mapedit::Edit{self.0}}
fn change(area:&wam::Area,uuid:&str,name:&str,tags:&[String],claim:bool)->Option<Change>{
    if uuid.is_empty()||uuid.len()>256||area.id.is_empty()||area.id.len()>128{return None;}
    let p=property(area)?;
    if !dynamic(p){return None;}
    if claim{if !p.get("ownerId").is_some_and(Value::is_null)||!allowed(p,tags){return None;}}
    else if owner(p)!=Some(uuid){return None;}
    let mut properties=area.properties.clone();
    let p=properties.iter_mut().find(|p|p.get("type").and_then(Value::as_str)==Some("personalAreaPropertyData"))?;
    p["ownerId"]=if claim{Value::String(uuid.into())}else{Value::Null};
    let name=if claim{format!("Bureau de {}",name.trim().chars().filter(|c|!c.is_control()).take(55).collect::<String>())}else{FREE_NAME.into()};
    let update=mapedit::AreaUpdate{id:area.id.clone(),name:Some(name),properties:mapedit::encode_properties(&properties)?,modify_properties:Some(true),..Default::default()};
    Some(Change(mapedit::Edit{id:uuid::Uuid::new_v4().to_string(),message:Some(mapedit::EditMessage{action:Some(mapedit::Action::AreaUpdate(update))})}))
}
struct Intent{target:String,previous:Option<String>}
struct Pending{id:String,area:String,claim:bool,expected_owner:Option<String>,next:Option<String>,at:Instant}
#[derive(Default)]
pub struct Desks{confirm:Option<Intent>,pending:Option<Pending>,next:Option<String>,status:String}
impl Desks{
    fn send(&mut self,area:&wam::Area,uuid:&str,name:&str,tags:&[String],claim:bool,next:Option<String>,session:&live::Session){
        let Some(change)=change(area,uuid,name,tags,claim)else{self.status="Ce bureau a changé ou n’est plus disponible.".into();return;};
        let id=change.0.id.clone();
        match session.command(live::Command::PersonalDesk(change)){
            Ok(())=>{self.pending=Some(Pending{id,area:area.id.clone(),claim,expected_owner:claim.then(||uuid.to_owned()),next,at:Instant::now()});self.status="Attribution en attente du serveur…".into();}
            Err(e)=>self.status=e,
        }
    }
    pub fn observe(&mut self,edit:&mapedit::Edit){
        if !self.pending.as_ref().is_some_and(|p|p.id==edit.id){return;}
        let Some(p)=self.pending.take()else{return;};
        match edit.message.as_ref().and_then(|m|m.action.as_ref()){
            Some(mapedit::Action::Error(e))=>self.status=format!("Bureau : {}",e.message.chars().take(180).collect::<String>()),
            Some(mapedit::Action::AreaUpdate(a)) if a.id==p.area=>{
                let confirmed=a.properties.iter().take(128).cloned().map(|v|mapedit::json(v,0))
                    .find(|v|v.get("type").and_then(Value::as_str)==Some("personalAreaPropertyData"))
                    .is_some_and(|v|if let Some(expected)=p.expected_owner.as_deref(){owner(&v)==Some(expected)}else{v.get("ownerId").is_some_and(Value::is_null)});
                if !confirmed{self.status="Le serveur n’a pas confirmé le propriétaire demandé.".into();return;}
                self.next=p.next;
                self.status=if p.claim{"Attribution confirmée par le serveur."}else{"Bureau libéré par le serveur."}.into();
            }
            _=>self.status="Confirmation de bureau inattendue.".into(),
        }
    }
    pub fn tick(&mut self,ctx:&egui::Context,scene:&wam::Scene,pos:(f32,f32),uuid:Option<&str>,name:&str,session:&live::Session){
        if self.pending.as_ref().is_some_and(|p|p.at.elapsed()>Duration::from_secs(25)){
            self.pending=None;self.status="Attribution non confirmée. Vérifie l’état du bureau avant de réessayer.".into();
        }
        if self.pending.is_some(){ctx.request_repaint_after(Duration::from_millis(250));}
        let near=|a:&wam::Area|a.contains(pos.0,pos.1)&&scene.can_enter(a);
        if let Some(target)=self.next.take(){
            if let Some((uuid,a))=uuid.zip(scene.areas.iter().find(|a|a.id==target&&near(a))){
                self.send(a,uuid,name,&scene.tags,true,None,session);
            }else{self.status="Ancien bureau libéré ; le nouveau bureau n’est plus accessible.".into();}
        }
        if let Some(confirm)=self.confirm.as_ref(){
            if !scene.areas.iter().any(|a|a.id==confirm.target&&near(a)){self.confirm=None;}
        }
    }
    pub fn ui(&mut self,ui:&mut egui::Ui,scene:&wam::Scene,pos:(f32,f32),uuid:Option<&str>,name:&str,peers:&BTreeMap<i32,protocol::Peer>,directory_allowed:bool,session:&live::Session)->Option<String>{
        let mut member=None;
        let near=|a:&wam::Area|a.contains(pos.0,pos.1)&&scene.can_enter(a);
        let mut count=0;
        for a in scene.areas.iter().filter(|a|near(a)).filter(|a|property(a).is_some()).take(2){
            count+=1;let p=property(a).unwrap();
            ui.horizontal_wrapped(|ui|{
                ui.strong(if a.name.is_empty(){"Bureau personnel"}else{&a.name});
                if let Some(o)=owner(p){
                    if Some(o)==uuid{
                        ui.label("Mon bureau");
                        if dynamic(p)&&ui.add_enabled(self.pending.is_none(),egui::Button::new("Libérer")).clicked(){
                            self.confirm=Some(Intent{target:a.id.clone(),previous:Some(a.id.clone())});
                        }
                    }else if let Some(peer)=peers.values().find(|p|p.user_uuid==o){
                        ui.label(&peer.name);
                        if !peer.visit_card_url.is_empty()&&ui.small_button("Carte de visite").clicked(){
                            if let Ok(url)=crate::network::validated_url(&peer.visit_card_url){if let Err(e)=crate::auth::launch(&url){self.status=e;}}
                        }
                    }else{ui.small("Propriétaire absent de la zone visible");if directory_allowed&&ui.small_button("Consulter sa fiche").clicked(){member=Some(o.to_owned());}}
                }else if dynamic(p)&&p.get("ownerId").is_some_and(Value::is_null){
                    let eligible=uuid.is_some()&&allowed(p,&scene.tags);
                    if ui.add_enabled(eligible&&self.pending.is_none(),egui::Button::new("Attribuer ce bureau")).clicked(){
                        let previous=scene.areas.iter().find(|old|old.id!=a.id&&property(old).and_then(owner)==uuid);
                        if previous.is_some_and(|old|!property(old).is_some_and(dynamic)){self.status="Un bureau fixe vous est déjà attribué.".into();}
                        else{self.confirm=Some(Intent{target:a.id.clone(),previous:previous.map(|a|a.id.clone())});}
                    }
                    if !eligible{ui.small(if uuid.is_none(){"Compte requis"}else{"Accès réservé"});}
                }
            });
        }
        if let Some(intent)=self.confirm.as_ref(){
            let release=intent.previous.as_ref()==Some(&intent.target);
            let mut accept=false;let mut cancel=false;
            egui::Window::new(if release{"Libérer mon bureau"}else{"Attribuer mon bureau"}).id(egui::Id::new("personal-desk-confirm")).collapsible(false).resizable(false).show(ui.ctx(),|ui|{
                ui.label(if release{"Ce bureau redeviendra disponible."}else if intent.previous.is_some(){"L’ancien bureau sera libéré avant l’attribution du nouveau."}else{"Ce bureau sera attribué à votre compte."});
                ui.horizontal(|ui|{accept=ui.button("Confirmer").clicked();cancel=ui.button("Annuler").clicked();});
            });
            if cancel{self.confirm=None;}
            else if accept{if let Some((intent,uuid))=self.confirm.take().zip(uuid){
                if self.pending.is_none(){
                    if let Some(previous)=intent.previous.as_deref(){
                        if let Some(a)=scene.areas.iter().find(|a|a.id==previous){
                            self.send(a,uuid,name,&scene.tags,false,(!release).then_some(intent.target),session);
                        }
                    }else if let Some(a)=scene.areas.iter().find(|a|a.id==intent.target&&near(a)){
                        self.send(a,uuid,name,&scene.tags,true,None,session);
                    }
                }
            }}
        }
        if (count>0||self.pending.is_some())&&!self.status.is_empty(){ui.small(&self.status);}
        member
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn area(owner:Value)->wam::Area{serde_json::from_value(serde_json::json!({"id":"desk","name":"desk","x":0,"y":0,"width":32,"height":32,"properties":[{"type":"personalAreaPropertyData","id":"p","accessClaimMode":"dynamic","ownerId":owner,"allowedTags":["staff"]},{"type":"silent","id":"s"}]})).unwrap()}
    #[test]fn only_dynamic_owner_or_eligible_claim(){
        let a=area(Value::Null);assert!(change(&a,"u","User",&[],true).is_none());
        let c=change(&a,"u","User",&["staff".into()],true).unwrap().into_edit();
        let Some(mapedit::Action::AreaUpdate(update))=c.message.unwrap().action else{panic!()};
        assert_eq!(update.properties.len(),2);assert_eq!(update.name.as_deref(),Some("Bureau de User"));
        assert!(change(&area(Value::String("u".into())),"v","User",&[],false).is_none());
        assert!(change(&area(Value::String("u".into())),"u","User",&[],false).is_some());
    }
}
