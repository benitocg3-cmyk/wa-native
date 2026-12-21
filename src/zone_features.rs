//! Native map discovery and zone controls. No visual effect changes server state.
use crate::{live,protocol,wam,world::World};
use eframe::egui::{self,Color32,Pos2,Rect,Vec2};
use std::time::{Duration,Instant};
#[derive(Clone,Copy)]
pub struct Focus{pub center:(f32,f32),pub size:(f32,f32),pub margin:f32}
#[derive(Clone,Copy)]
pub struct Highlight{pub bounds:(f32,f32,f32,f32),pub rgb:[u8;3],pub opacity:f32,pub feather:f32}
#[derive(Default)]
pub struct Visual{pub focus:Option<Focus>,pub highlight:Option<Highlight>}
fn rgb(s:&str)->[u8;3]{
    let s=s.trim_start_matches('#');
    if s.len()==6{if let Ok(n)=u32::from_str_radix(s,16){return [(n>>16)as u8,(n>>8)as u8,n as u8];}}
    [0,0,0]
}
pub fn visual(scene:&wam::Scene,position:(f32,f32))->Visual{
    let mut result=Visual::default();let mut area_size=f32::INFINITY;let mut highlight_size=f32::INFINITY;
    for area in scene.areas.iter().filter(|a|a.contains(position.0,position.1)&&scene.can_enter(a)).take(128){
        if area.width<=0.||area.height<=0.||!(area.x+area.width).is_finite()||!(area.y+area.height).is_finite(){continue;}
        let size=area.width*area.height;
        for p in area.properties.iter().take(64){
            let number=|key:&str,default:f64,min:f64,max:f64|p.get(key).and_then(|v|v.as_f64()).filter(|n|n.is_finite()).unwrap_or(default).clamp(min,max) as f32;
            match p.get("type").and_then(|v|v.as_str()){
                Some("focusable") if size<area_size=>{
                    result.focus=Some(Focus{center:(area.x+area.width/2.,area.y+area.height/2.),size:(area.width,area.height),margin:number("zoom_margin",16.,0.,4096.)});area_size=size;
                }
                Some("highlight") if size<highlight_size=>{
                    result.highlight=Some(Highlight{bounds:(area.x,area.y,area.width,area.height),rgb:rgb(p.get("color").and_then(|v|v.as_str()).unwrap_or("#000000")),opacity:number("opacity",0.6,0.,1.),feather:number("gradientWidth",10.,0.,4096.)});highlight_size=size;
                }
                _=>{}
            }
        }
    }
    result
}
fn band(painter:&egui::Painter,outer:Rect,inner:Rect,color:Color32){
    let inner=inner.intersect(outer);
    if inner.width()<=0.||inner.height()<=0.{painter.rect_filled(outer,0.,color);return;}
    for r in [
        Rect::from_min_max(outer.min,Pos2::new(outer.right(),inner.top())),
        Rect::from_min_max(Pos2::new(outer.left(),inner.bottom()),outer.max),
        Rect::from_min_max(Pos2::new(outer.left(),inner.top()),Pos2::new(inner.left(),inner.bottom())),
        Rect::from_min_max(Pos2::new(inner.right(),inner.top()),Pos2::new(outer.right(),inner.bottom())),
    ]{if r.width()>0.&&r.height()>0.{painter.rect_filled(r,0.,color);}}
}
impl Highlight{
    pub fn paint(self,painter:&egui::Painter,rect:Rect,origin:Pos2,scale:Vec2){
        let (x,y,w,h)=self.bounds;
        let p=origin+Vec2::new(x*scale.x,y*scale.y);
        let hole=Rect::from_min_size(p,Vec2::new(w*scale.x,h*scale.y));
        let feather=self.feather*scale.x.min(scale.y);
        let color=|f:f32|Color32::from_rgba_unmultiplied(self.rgb[0],self.rgb[1],self.rgb[2],(self.opacity*f*255.).round() as u8);
        band(painter,rect,hole.expand(feather),color(1.));
        if feather>=0.5{
            let mut inside=hole;
            // Small fixed number of non-overlapping bands; no offscreen render target.
            for i in 1..=8{
                let outside=hole.expand(feather*i as f32/8.);
                band(painter,outside,inside,color((i as f32-0.5)/8.));inside=outside;
            }
        }
    }
}
#[derive(Default)]
pub struct Controls{pending:Option<(String,String,bool,Instant)>,status:String,pub search_visible:bool,query:String,search_status:String}
impl Controls{
    pub fn acknowledge(&mut self,v:&protocol::AreaVariable){
        if self.pending.as_ref().is_some_and(|(a,p,_,_)|a==&v.area_id&&p==&v.property_id&&v.key=="lock"){
            let wanted=self.pending.take().map(|(_,_,locked,_)|locked);
            self.status=if serde_json::from_str::<bool>(&v.value).ok()==wanted{String::new()}else{"Le serveur n’a pas confirmé le verrou demandé.".into()};
        }
    }
    pub fn ui(&mut self,ui:&mut egui::Ui,scene:&wam::Scene,position:(f32,f32),session:&live::Session){
        if self.pending.as_ref().is_some_and(|(_,_,_,t)|t.elapsed()>Duration::from_secs(8)){
            self.pending=None;self.status="Aucune confirmation du verrou par le serveur.".into();
        }
        if self.pending.is_some(){ui.ctx().request_repaint_after(Duration::from_millis(250));}
        let mut count=0;
        for area in scene.areas.iter().filter(|a|a.contains(position.0,position.1)&&scene.can_enter(a)).take(64){
            for p in area.properties.iter().filter(|p|p.get("type").and_then(|v|v.as_str())==Some("lockableAreaPropertyData")){
                if count>=16{break;}count+=1;
                let Some(id)=p.get("id").and_then(|v|v.as_str()).filter(|s|!s.is_empty()&&s.len()<=128)else{continue;};
                if area.id.is_empty()||area.id.len()>128{continue;}
                let allowed=p.get("allowedTags").and_then(|v|v.as_array()).is_none_or(|tags|tags.is_empty()||tags.iter().filter_map(|v|v.as_str()).any(|tag|scene.tags.iter().any(|t|t==tag)));
                let locked=scene.area_state.get(&(area.id.clone(),id.into(),"lock".into())).copied().unwrap_or(false);
                let label=format!("{} {}",if locked{"Déverrouiller"}else{"Verrouiller"},if area.name.is_empty(){"la zone"}else{&area.name});
                if ui.add_enabled(allowed&&self.pending.is_none(),egui::Button::new(label)).clicked(){
                    match session.command(live::Command::ZoneLock{area_id:area.id.clone(),property_id:id.into(),locked:!locked}){
                        Ok(())=>{self.pending=Some((area.id.clone(),id.into(),!locked,Instant::now()));self.status="En attente du serveur…".into();}
                        Err(e)=>self.status=e,
                    }
                }
            }
        }
        if self.pending.is_some()||count>0{if !self.status.is_empty(){ui.small(&self.status);}}
        if ui.button("Rechercher sur la carte").clicked(){self.search_visible=!self.search_visible;}
    }
    pub fn search(&mut self,ctx:&egui::Context,scene:&wam::Scene,world:&World,player:(i32,i32))->Option<(f32,f32)>{
        if !self.search_visible{return None;}
        let mut open=true;let mut target=None;
        egui::Window::new("Rechercher sur la carte").id(egui::Id::new("map-search")).open(&mut open).default_width(340.).show(ctx,|ui|{
            if ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Lieu, objet ou description")).changed(){
                self.query=self.query.chars().take(256).collect();self.search_status.clear();
            }
            if !self.search_status.is_empty(){ui.small(&self.search_status);}
            let query=self.query.trim().to_lowercase();
            if query.is_empty(){return;}
            let mut count=0usize;
            egui::ScrollArea::vertical().max_height(380.).show(ui,|ui|{
                for a in &scene.areas{
                    if count>=80{break;}
                    if !scene.can_enter(a){continue;}
                    let Some(desc)=a.properties.iter().find(|p|p.get("type").and_then(|v|v.as_str())==Some("areaDescriptionProperties")&&p.get("searchable").and_then(|v|v.as_bool())==Some(true))else{continue;};
                    let desc=desc.get("description").and_then(|v|v.as_str()).unwrap_or("");
                    if !a.name.to_lowercase().contains(&query)&&!desc.to_lowercase().contains(&query){continue;}
                    count+=1;
                    if ui.button(if a.name.is_empty(){"Zone"}else{&a.name}).clicked(){target=destination(world,player,(a.x,a.y,a.width,a.height),false);if target.is_none(){self.search_status="Aucun point accessible dans cette zone.".into();}}
                    if !desc.is_empty(){ui.small(desc.chars().take(180).collect::<String>());}
                }
                for o in &scene.objects{
                    if count>=80{break;}
                    let Some(info)=o.interaction.as_ref().filter(|i|i.searchable)else{continue;};
                    if !scene.can_read_object(o){continue;}
                    let name=if info.name.is_empty(){scene.prefabs.get(&o.prefab).map(|(p,_)|p.label.as_str()).unwrap_or("Objet")}else{&info.name};
                    if !name.to_lowercase().contains(&query)&&!info.description.to_lowercase().contains(&query){continue;}
                    count+=1;
                    if ui.button(name).clicked(){target=destination(world,player,(o.x,o.y,o.size.0,o.size.1),true);if target.is_none(){self.search_status="Aucun point accessible près de cet objet.".into();}}
                    if !info.description.is_empty(){ui.small(&info.description);}
                }
                if count==0{ui.label("Aucun résultat accessible.");}
            });
        });
        self.search_visible=open&&target.is_none();target
    }
}
fn destination(world:&World,player:(i32,i32),bounds:(f32,f32,f32,f32),object:bool)->Option<(f32,f32)>{
    let (x,y,w,h)=bounds;let tw=world.tile_width as f32;let th=world.tile_height as f32;
    let margin=if object{1}else{0};
    let x0=((x/tw).floor() as i32).saturating_sub(margin).clamp(0,world.width as i32);
    let y0=((y/th).floor() as i32).saturating_sub(margin).clamp(0,world.height as i32);
    let x1=(((x+w)/tw).ceil() as i32).saturating_add(margin).clamp(0,world.width as i32);
    let y1=(((y+h)/th).ceil() as i32).saturating_add(margin).clamp(0,world.height as i32);
    let mut best=None;let mut distance=i64::MAX;
    for y in y0..y1{for x in x0..x1{
        if !world.can_walk(x,y){continue;}
        let d=i64::from((x-player.0).abs())+i64::from((y-player.1).abs());
        if d<distance{distance=d;best=Some(((x as f32+0.5)*tw,(y as f32+0.5)*th));}
    }}
    best
}
#[cfg(test)]
mod tests{
    #[test]fn visual_respects_zone_and_smallest_focus(){
        let a=serde_json::from_str(r#"{"x":0,"y":0,"width":200,"height":200,"properties":[{"type":"focusable","zoom_margin":20}]}"#).unwrap();
        let b=serde_json::from_str(r##"{"x":20,"y":20,"width":60,"height":40,"properties":[{"type":"focusable"},{"type":"highlight","color":"#124578"}]}"##).unwrap();
        let scene=crate::wam::Scene{areas:vec![a,b],..Default::default()};
        let v=super::visual(&scene,(30.,30.));assert_eq!(v.focus.unwrap().size,(60.,40.));assert_eq!(v.highlight.unwrap().rgb,[18,69,120]);
        assert!(super::visual(&scene,(250.,250.)).focus.is_none());
    }
}
