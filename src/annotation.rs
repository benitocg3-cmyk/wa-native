//! Native screen-share overlays: normalized positions refer to the displayed
//! video, not to the app window. Only confirmed server state is durable.
use eframe::egui;
use prost::Message;
use serde::{Deserialize,Serialize};
use std::{collections::BTreeMap,time::{Duration,Instant}};
use crate::meeting::Action;

#[derive(Clone,PartialEq,Message,Serialize,Deserialize)]
pub struct Point{#[prost(float,tag="1")]pub x:f32,#[prost(float,tag="2")]pub y:f32}
#[derive(Clone,PartialEq,Message,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Element{
    #[prost(string,tag="1")]pub id:String,#[prost(string,tag="2")]pub author_user_id:String,
    #[prost(string,tag="3")]pub tool:String,#[prost(string,tag="4")]pub color:String,
    #[prost(float,tag="5")]pub width:f32,#[prost(message,repeated,tag="6")]pub points:Vec<Point>,
}
#[derive(Clone,PartialEq,Message)]
pub struct Permission{#[prost(bool,tag="1")]pub allowed:bool}
#[derive(Clone,PartialEq,Message)]
pub struct Upsert{#[prost(string,tag="1")]pub target_user_id:String,#[prost(message,optional,tag="2")]pub element:Option<Element>}
#[derive(Clone,PartialEq,Message)]
pub struct Remove{#[prost(string,tag="1")]pub target_user_id:String,#[prost(string,tag="2")]pub element_id:String}
#[derive(Clone,PartialEq,Message)]
pub struct Event{
    #[prost(string,tag="1")]pub target_user_id:String,
    #[prost(oneof="Operation",tags="2,3")]pub operation:Option<Operation>,
}
#[derive(Clone,PartialEq,prost::Oneof)]
pub enum Operation{#[prost(message,tag="2")]Draft(Element),#[prost(string,tag="3")]Drop(String)}
#[derive(Deserialize)]
struct Finished{#[serde(flatten)]element:Element,at:u64}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Screen{pub others_allowed:bool,elements:BTreeMap<String,Finished>}
fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=512}
fn color(s:&str)->Option<egui::Color32>{
    let s=s.strip_prefix('#')?;
    if s.len()!=6||!s.bytes().all(|b|b.is_ascii_hexdigit()){return None;}
    let v=u32::from_str_radix(s,16).ok()?;
    Some(egui::Color32::from_rgb((v>>16) as u8,(v>>8) as u8,v as u8))
}
fn valid(e:&Element,draft:bool)->bool{
    valid_id(&e.id)&&e.id.len()<=200&&valid_id(&e.author_user_id)&&
        (matches!(e.tool.as_str(),"pen"|"line"|"arrow"|"rect")||draft&&matches!(e.tool.as_str(),"pointer"|"highlight"))&&
        e.color.len()<=32&&e.width.is_finite()&&e.width>0.&&e.width<=0.05&&
        !e.points.is_empty()&&e.points.len()<=5000&&e.points.iter().all(|p|p.x.is_finite()&&p.y.is_finite())
}
pub fn valid_action(action:&Action)->bool{match action{
    Action::UpsertAnnotation(a)=>valid_id(&a.target_user_id)&&a.element.as_ref().is_some_and(|e|valid(e,false)),
    Action::RemoveAnnotation(a)=>valid_id(&a.target_user_id)&&valid_id(&a.element_id),
    _=>true,
}}
pub fn valid_event(event:&Event)->bool{
    valid_id(&event.target_user_id)&&match &event.operation{
        Some(Operation::Draft(e))=>valid(e,true),Some(Operation::Drop(id))=>valid_id(id),None=>false,
    }
}
pub fn screen(data:&serde_json::Value,user:&str)->Option<Screen>{
    serde_json::from_value(data.get("annotations")?.get(user)?.clone()).ok()
}
pub fn validate(data:&serde_json::Value)->bool{
    let Some(screens)=data.get("annotations").and_then(serde_json::Value::as_object)else{return false;};
    screens.len()<=24&&screens.iter().all(|(id,screen)|{
        if !valid_id(id){return false;}
        let Ok(s)=serde_json::from_value::<Screen>(screen.clone())else{return false;};
        s.elements.len()<=500&&s.elements.iter().all(|(id,e)|id==&e.element.id&&valid(&e.element,false))
    })
}
#[derive(Default)]
pub struct Drafts(BTreeMap<(String,String), (Element,Instant)>);
impl Drafts{
    pub fn event(&mut self,sender:&str,event:&Event,own:&str,data:&serde_json::Value){
        if sender==own||!valid_id(sender)||!valid_event(event){return;}
        let permitted=sender==event.target_user_id||screen(data,&event.target_user_id).is_some_and(|s|s.others_allowed);
        let key=(event.target_user_id.clone(),sender.to_owned());
        match &event.operation{
            Some(Operation::Draft(element)) if permitted=>{
                if self.0.len()<64||self.0.contains_key(&key){
                    let mut e=element.clone();e.author_user_id=sender.to_owned();
                    if e.points.len()>1000{let last=e.points.last().cloned();let step=e.points.len().div_ceil(1000);e.points=e.points.into_iter().step_by(step).collect();if let Some(last)=last{e.points.push(last);}}
                    self.0.insert(key,(e,Instant::now()));
                }
            }
            Some(Operation::Drop(id))=>{if self.0.get(&key).is_some_and(|(e,_)|&e.id==id){self.0.remove(&key);}}
            _=>{}
        }
    }
    pub fn remove(&mut self,user:&str){self.0.retain(|(target,sender),_|target!=user&&sender!=user);}
    pub fn tick(&mut self,ctx:&egui::Context){
        self.0.retain(|_,(e,at)|at.elapsed()<Duration::from_millis(match e.tool.as_str(){"pointer"=>1500,"highlight"=>3500,_=>5000}));
        if !self.0.is_empty(){ctx.request_repaint_after(Duration::from_millis(100));}
    }
}
fn pos(rect:egui::Rect,p:&Point)->egui::Pos2{egui::pos2(rect.left()+rect.width()*p.x.clamp(0.,1.),rect.top()+rect.height()*p.y.clamp(0.,1.))}
fn point(rect:egui::Rect,p:egui::Pos2)->Point{Point{x:((p.x-rect.left())/rect.width()).clamp(0.,1.),y:((p.y-rect.top())/rect.height()).clamp(0.,1.)}}
fn draw(painter:&egui::Painter,rect:egui::Rect,e:&Element){
    let Some(first)=e.points.first().map(|p|pos(rect,p))else{return;};
    let last=pos(rect,e.points.last().unwrap());
    let stroke=egui::Stroke::new((rect.width().min(rect.height())*e.width).max(1.),color(&e.color).unwrap_or(egui::Color32::LIGHT_RED));
    let painter=painter.with_clip_rect(rect);
    match e.tool.as_str(){
        "rect"=>{painter.rect_stroke(egui::Rect::from_two_pos(first,last),0.,stroke,egui::StrokeKind::Inside);}
        "line"=>{painter.line_segment([first,last],stroke);}
        "arrow"=>{painter.arrow(first,last-first,stroke);}
        "pointer"=>{painter.circle_filled(last,stroke.width.max(4.),stroke.color);}
        _=>{let points=e.points.iter().map(|p|pos(rect,p)).collect::<Vec<_>>();if points.len()==1{painter.circle_filled(first,stroke.width/2.,stroke.color);}else{painter.add(egui::Shape::line(points,stroke));}}
    }
}
pub fn paint(ui:&egui::Ui,rect:egui::Rect,target:&str,data:Option<&serde_json::Value>,drafts:&Drafts){
    let Some(data)=data else{return;};
    let confirmed=screen(data,target);
    if let Some(s)=&confirmed{
        let mut elements=s.elements.values().collect::<Vec<_>>();elements.sort_by_key(|e|e.at);
        for e in elements{draw(ui.painter(),rect,&e.element);}
    }
    for ((id,sender),(element,_)) in &drafts.0{
        if id==target && (sender==target||confirmed.as_ref().is_some_and(|s|s.others_allowed))&&
            confirmed.as_ref().is_none_or(|s|!s.elements.contains_key(&element.id)){draw(ui.painter(),rect,element);}
    }
}
#[derive(Default)]
pub struct Canvas{target:Option<(String,String)>,tool:usize,color:usize,drawing:bool,draft:Option<Element>,last_sent:Option<Instant>}
impl Canvas{
    pub fn reset(&mut self){*self=Self::default();}
    pub fn ui(&mut self,ui:&mut egui::Ui,texture:&egui::TextureHandle,room:&str,target:&str,own:&str,data:&serde_json::Value,drafts:&Drafts,pending:bool,session:&crate::live::Session)->Option<Action>{
        if self.target.as_ref().is_none_or(|(r,t)|r!=room||t!=target){self.reset();self.target=Some((room.into(),target.into()));}
        let state=screen(data,target);
        let allowed=target==own||state.as_ref().is_some_and(|s|s.others_allowed);
        let mut action=None;
        if !allowed{self.drawing=false;self.draft=None;}
        ui.horizontal_wrapped(|ui|{
            if allowed{
                ui.checkbox(&mut self.drawing,"Annoter");
                for (i,label) in ["Stylo","Ligne","Flèche","Rectangle"].iter().enumerate(){if ui.selectable_label(self.tool==i,*label).clicked(){self.tool=i;}}
                egui::ComboBox::from_id_salt("annotation-color").selected_text(["Rouge","Jaune","Vert","Bleu","Blanc"][self.color]).show_ui(ui,|ui|{
                    for (i,label) in ["Rouge","Jaune","Vert","Bleu","Blanc"].iter().enumerate(){ui.selectable_value(&mut self.color,i,*label);}
                });
                if let Some(e)=state.as_ref().and_then(|s|s.elements.values().filter(|e|e.element.author_user_id==own||target==own).max_by_key(|e|e.at)){
                    if ui.add_enabled(!pending,egui::Button::new("Effacer le dernier trait")).clicked(){action=Some(Action::RemoveAnnotation(Remove{target_user_id:target.into(),element_id:e.element.id.clone()}));}
                }
            }else{ui.small("Le présentateur n’autorise pas les annotations.");}
        });
        if pending{ui.spinner();}
        let size=texture.size_vec2();let factor=(ui.available_width()/size.x).min(ui.available_height().max(100.)/size.y).max(0.1);
        let response=ui.add(egui::Image::new(texture).fit_to_exact_size(size*factor).sense(if self.drawing&&!pending{egui::Sense::click_and_drag()}else{egui::Sense::hover()}));
        let rect=response.rect;
        let send=|operation|{let _=session.command(crate::live::Command::AnnotationDraft{room:room.into(),event:Event{target_user_id:target.into(),operation:Some(operation)}});};
        if self.drawing&&!pending&&allowed{
            if response.drag_started()||response.clicked(){
                if let Some(p)=response.interact_pointer_pos(){
                    self.draft=Some(Element{id:uuid::Uuid::new_v4().to_string(),author_user_id:own.into(),
                        tool:["pen","line","arrow","rect"][self.tool].into(),color:["#ef4444","#facc15","#22c55e","#38bdf8","#ffffff"][self.color].into(),width:0.007,points:vec![point(rect,p)]});
                    self.last_sent=None;
                }
            }
            if let Some(draft)=&mut self.draft{
                if let Some(p)=response.interact_pointer_pos(){
                    let p=point(rect,p);
                    if draft.tool=="pen"{if draft.points.len()<500&&draft.points.last().is_none_or(|last|(last.x-p.x).abs()+(last.y-p.y).abs()>0.002){draft.points.push(p);}}
                    else if draft.points.len()==1{draft.points.push(p);}else{draft.points[1]=p;}
                }
                if self.last_sent.is_none_or(|t|t.elapsed()>Duration::from_millis(100)){
                    send(Operation::Draft(draft.clone()));self.last_sent=Some(Instant::now());
                }
            }
            if response.drag_stopped()||response.clicked(){if let Some(element)=self.draft.take(){action=Some(Action::UpsertAnnotation(Upsert{target_user_id:target.into(),element:Some(element)}));}}
        }else if let Some(draft)=self.draft.take(){send(Operation::Drop(draft.id));}
        paint(ui,rect,target,Some(data),drafts);
        if let Some(draft)=&self.draft{draw(ui.painter(),rect,draft);}
        action
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn state_and_wire(){
        let data=serde_json::json!({"annotations":{"presenter":{"othersAllowed":true,"elements":{"e":{"id":"e","authorUserId":"me","tool":"pen","color":"#000000","width":0.01,"points":[{"x":0.2,"y":0.5}],"at":1}}}}});
        assert!(validate(&data));assert!(screen(&data,"presenter").unwrap().others_allowed);
        let q=crate::meeting::StateQuery{action:Some(Action::AnnotationPermission(Permission{allowed:true}))};
        assert_eq!(q.encode_to_vec(),vec![130,1,2,8,1]);
    }
}
