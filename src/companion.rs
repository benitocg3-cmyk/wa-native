//! Native companion catalogue and local follower interpolation. Companion
//! textures share the existing lazy, bounded texture cache with avatars.
use crate::{auth,live,network,protocol::Position,sprites};
use eframe::egui::{self,Color32,Pos2,Rect,Vec2};
use std::{collections::HashMap,sync::mpsc::{self,Receiver},time::Instant};

const PAGE:usize=9;
const MAX_CHOICES:usize=1024;
#[derive(Default)]
pub struct Picker{
    pub visible:bool,
    pending:Option<Receiver<Result<Vec<live::Texture>,String>>>,
    choices:Option<Vec<live::Texture>>,
    notice:String,
    page:usize,
    query:String,
}
impl Picker{
    pub fn reset(&mut self){*self=Self::default();}
    pub fn open(&mut self,identity:&auth::Identity,ctx:&egui::Context){
        self.visible=true;
        if self.pending.is_some()||self.choices.is_some(){return;}
        let identity=identity.clone();
        let (tx,rx)=mpsc::channel();self.pending=Some(rx);
        self.notice.clear();let ctx=ctx.clone();
        std::thread::spawn(move||{let _=tx.send(catalogue(&identity));ctx.request_repaint();});
    }
    pub fn poll(&mut self){
        match self.pending.as_ref().map(Receiver::try_recv){
            Some(Ok(Ok(choices)))=>{self.choices=Some(choices);self.pending=None;}
            Some(Ok(Err(e)))=>{self.notice=e;self.pending=None;}
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.notice="Catalogue des compagnons interrompu.".into();self.pending=None;}
            _=>{}
        }
    }
    pub fn ui(&mut self,ui:&mut egui::Ui,identity:&auth::Identity,selected:&mut Option<String>,cache:&mut sprites::Cache)->bool{
        if !self.visible{return false;}
        self.poll();
        let mut changed=false;
        ui.horizontal(|ui|{
            ui.strong("Compagnon");
            if ui.button("Fermer").clicked(){self.visible=false;}
        });
        if ui.selectable_label(selected.is_none(),"Aucun compagnon").clicked()&&selected.is_some(){*selected=None;changed=true;}
        if self.pending.is_some(){ui.spinner();ui.weak("Chargement…");}
        if self.choices.is_none()&&self.pending.is_none(){
            if !self.notice.is_empty(){ui.small(&self.notice);}
            if ui.button("Réessayer").clicked(){self.open(identity,ui.ctx());}
        }
        let Some(choices)=&self.choices else{return changed;};
        if ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Rechercher un compagnon").char_limit(64)).changed(){self.page=0;}
        let needle=self.query.trim().to_lowercase();
        let matches:Vec<_>=choices.iter().filter(|t|t.name.to_lowercase().contains(&needle)||t.id.to_lowercase().contains(&needle)).collect();
        let pages=matches.len().div_ceil(PAGE).max(1);self.page=self.page.min(pages-1);
        let room=url::Url::parse(&identity.room).ok();
        let size=((ui.available_width()-2.*ui.spacing().item_spacing.x)/3.).clamp(42.,82.);
        ui.horizontal_wrapped(|ui|{
            for item in matches.iter().skip(self.page*PAGE).take(PAGE){
                ui.push_id(&item.id,|ui|{
                    let (r,p)=ui.allocate_painter(Vec2::splat(size),egui::Sense::click());
                    let active=selected.as_ref()==Some(&item.id);
                    p.rect_filled(r.rect,6.,if active{crate::desktop::ACTIVE}else{Color32::from_rgb(37,49,61)});
                    let icon=if let Some(url)=room.as_ref().and_then(|base|resource(base,&item.url)){cache.get(url.as_str())}else{None};
                    if let Some(texture)=icon{
                        if let Some(uv)=frame_uv(texture.size(),2,false,0){
                            p.image(texture.id(),Rect::from_center_size(r.rect.center(),Vec2::splat(size.min(64.)-8.)),uv,Color32::WHITE);
                        }
                    }else{p.text(r.rect.center(),egui::Align2::CENTER_CENTER,item.name.chars().take(7).collect::<String>(),egui::FontId::proportional(11.),Color32::LIGHT_GRAY);}
                    if r.on_hover_text(if item.name.is_empty(){&item.id}else{&item.name}).clicked()&&!active{*selected=Some(item.id.clone());changed=true;}
                });
            }
        });
        if matches.is_empty(){ui.weak("Aucun compagnon disponible.");}
        ui.horizontal(|ui|{
            if ui.add_enabled(self.page>0,egui::Button::new("Précédent")).clicked(){self.page-=1;}
            ui.label(format!("{}/{}",self.page+1,pages));
            if ui.add_enabled(self.page+1<pages,egui::Button::new("Suivant")).clicked(){self.page+=1;}
        });
        changed
    }
}
fn catalogue(identity:&auth::Identity)->Result<Vec<live::Texture>,String>{
    let client=network::http_client()?;
    let mut target=network::endpoint(&identity.pusher,"companion/list")?;
    target.query_pairs_mut().append_pair("roomUrl",&identity.room);
    let response=client.get(target).header("Authorization",identity.token.as_str()).send().map_err(|_|"Catalogue des compagnons inaccessible.")?;
    let collections:Vec<live::Collection>=serde_json::from_slice(&network::bytes(response)?).map_err(|_|"Catalogue des compagnons incompatible.")?;
    let mut seen=std::collections::HashSet::new();
    Ok(collections.into_iter().flat_map(|c|c.textures).filter(|t|auth::valid_texture_id(&t.id)&&!t.url.is_empty()&&t.url.len()<=4096&&seen.insert(t.id.clone())).take(MAX_CHOICES).collect())
}
pub fn resource(base:&url::Url,reference:&str)->Option<url::Url>{
    if reference.is_empty()||reference.len()>4096{return None;}
    let url=base.join("/").ok()?.join(reference).ok()?;
    if base.scheme()=="https"&&url.scheme()!="https"{return None;}
    network::validated_url(url.as_str()).ok()
}
pub fn frame_uv([w,h]:[usize;2],direction:i32,moving:bool,tick:usize)->Option<Rect>{
    if w<96||h<128{return None;}
    let row=match direction{0=>3.,1=>2.,3=>1.,_=>0.};
    let col=if moving{[0.,1.,2.,1.][tick%4]}else{1.};
    Some(Rect::from_min_max(Pos2::new(col*32./w as f32,row*32./h as f32),Pos2::new((col+1.)*32./w as f32,(row+1.)*32./h as f32)))
}
struct Follower{point:Vec2,at:Instant,direction:i32}
#[derive(Default)]
pub struct Followers{entries:HashMap<i32,Follower>}
impl Followers{
    pub fn clear(&mut self){self.entries.clear();}
    pub fn remove(&mut self,owner:i32){self.entries.remove(&owner);}
    pub fn update(&mut self,owner:i32,position:Position,now:Instant)->(Vec2,i32,bool){
        let target=Vec2::new(position.x as f32,position.y as f32);
        if self.entries.len()>=4097&&!self.entries.contains_key(&owner){return (target+Vec2::new(14.,4.),position.direction,false);}
        let state=self.entries.entry(owner).or_insert(Follower{point:target+Vec2::new(14.,4.),at:now,direction:position.direction});
        let dt=now.saturating_duration_since(state.at).as_secs_f32().min(0.1);state.at=now;
        let delta=target-state.point;let distance=delta.length();
        if distance>320.{state.point=target+Vec2::new(14.,4.);state.direction=position.direction;return (state.point,state.direction,false);}
        if distance>25.{
            state.direction=if delta.x.abs()>delta.y.abs(){if delta.x>0.{1}else{3}}else if delta.y>0.{2}else{0};
            state.point+=delta/distance*(distance-22.).min(135.*dt);
            (state.point,state.direction,true)
        }else{state.direction=position.direction;(state.point,state.direction,false)}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn follows_but_does_not_overshoot_or_run_across_teleport(){
        let mut followers=Followers::default();let now=Instant::now();
        let p=Position{x:10,y:10,direction:2,moving:false};
        let (a,_,_)=followers.update(1,p,now);
        let (b,d,walking)=followers.update(1,Position{x:85,..p},now+std::time::Duration::from_millis(100));
        assert!(walking&&d==1&&b.x>a.x&&b.x<85.);
        let (c,_,walking)=followers.update(1,Position{x:1000,..p},now+std::time::Duration::from_millis(200));
        assert!(!walking&&c.x>=1000.);
        followers.remove(1);assert!(followers.entries.is_empty());
    }
    #[test]fn relative_companion_sprites_use_the_front_document_base(){
        let base=url::Url::parse("https://play.example/@/team/world/room").unwrap();
        assert_eq!(resource(&base,"resources/characters/cat.png").unwrap().as_str(),"https://play.example/resources/characters/cat.png");
        assert!(resource(&base,"http://assets.example/cat.png").is_none());
    }
    #[test]fn sprite_frames_are_bounded_and_match_wire_direction(){
        assert!(frame_uv([32,32],2,false,0).is_none());
        let uv=frame_uv([96,128],0,false,0).unwrap();
        assert_eq!(uv.min,Pos2::new(1./3.,0.75));assert_eq!(uv.max,Pos2::new(2./3.,1.));
    }
}
