//! Paginated server avatar catalogue. Only visible thumbnails and selected layers
//! are requested; no full-catalogue image preload or extra texture cache.
use crate::{live,sprites};
use eframe::egui::{self,Color32,Pos2,Rect,Vec2};
use std::collections::BTreeMap;

const PAGE:usize=9;
#[derive(Default)]
pub struct Picker{part:usize,page:usize,query:String}
impl Picker{
    pub fn reset(&mut self){*self=Self::default();}
    pub fn ui(&mut self,ui:&mut egui::Ui,catalogue:&live::Catalogue,custom:&mut bool,selection:&mut BTreeMap<String,String>,cache:&mut sprites::Cache){
        let has_full=catalogue.choices("woka").next().is_some();
        let has_layers=catalogue.choices("body").next().is_some();
        if has_full&&!has_layers{*custom=false;}
        if has_full&&has_layers&&ui.checkbox(custom,"Personnaliser l’avatar").changed(){selection.clear();self.reset();}
        let parts:Vec<&str>=if *custom||!has_full{live::PARTS.iter().copied().filter(|part|catalogue.choices(part).next().is_some()).collect()}else{vec!["woka"]};
        if parts.is_empty(){ui.weak("Catalogue d’avatars vide.");return;}
        self.part=self.part.min(parts.len()-1);
        // Keep required layers initialized even when another category is visible.
        for part in &parts{
            let required=required(catalogue,part);
            if let Some(first)=catalogue.choices(part).next(){
                let current=selection.entry((*part).into()).or_default();
                if (current.is_empty()&&required)||(!current.is_empty()&&!catalogue.choices(part).any(|t|t.id==*current)){
                    *current=if required{first.id.clone()}else{String::new()};
                }
            }
        }
        let previous=self.part;
        if parts.len()>1{
            egui::ComboBox::from_id_salt("avatar-category").selected_text(part_label(parts[self.part])).show_ui(ui,|ui|{
                for (i,p) in parts.iter().enumerate(){ui.selectable_value(&mut self.part,i,part_label(p));}
            });
        }
        if previous!=self.part{self.page=0;self.query.clear();}
        if ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Rechercher un modèle").desired_width(f32::INFINITY).char_limit(64)).changed(){self.page=0;}
        let part=parts[self.part];let req=required(catalogue,part);
        let query=self.query.trim().to_lowercase();
        let items:Vec<_>=catalogue.choices(part).filter(|t|query.is_empty()||t.name.to_lowercase().contains(&query)||t.id.to_lowercase().contains(&query)).take(5000).collect();
        let total=items.len()+(if !req&&query.is_empty(){1}else{0});
        let pages=total.div_ceil(PAGE).max(1);self.page=self.page.min(pages-1);
        let offset=self.page*PAGE;
        let base=url::Url::parse(&catalogue.identity.room).ok();
        let current=selection.entry(part.into()).or_default();
        let size=((ui.available_width()-2.*ui.spacing().item_spacing.x)/3.).clamp(42.,82.);
        ui.horizontal_wrapped(|ui|{
            for n in offset..(offset+PAGE).min(total){
                let optional=!req&&query.is_empty();
                let item=if optional&&n==0{None}else{items.get(n-(if optional{1}else{0})).copied()};
                let label=item.map(|t|if t.name.is_empty(){t.id.as_str()}else{t.name.as_str()}).unwrap_or("Aucun");
                let id=item.map(|t|t.id.as_str()).unwrap_or("");
                ui.push_id((part,n),|ui|{
                    let (r,p)=ui.allocate_painter(Vec2::splat(size),egui::Sense::click());
                    let selected=current.as_str()==id;
                    let tint=if selected{crate::desktop::ACTIVE}else if r.hovered(){Color32::from_rgb(55,71,85)}else{Color32::from_rgb(37,49,61)};
                    p.rect_filled(r.rect,6.,tint);
                    if selected{p.rect_stroke(r.rect,6.,egui::Stroke::new(1.5,crate::desktop::ACCENT),egui::StrokeKind::Inside);}
                    let url=item.and_then(|t|base.as_ref().and_then(|b|safe_reference(b,&t.url)));
                    let loaded=if let Some(url)=url{cache.get(url.as_str())}else{None};
                    if let Some(texture)=loaded{
                        let [w,h]=texture.size();if w>=96&&h>=128{
                            p.image(texture.id(),Rect::from_center_size(r.rect.center(),Vec2::splat(size.min(64.)-8.)),front_uv(w,h),Color32::WHITE);
                        }
                    }else{p.text(r.rect.center(),egui::Align2::CENTER_CENTER,if id.is_empty(){"Aucun".into()}else{label.chars().take(7).collect::<String>()},egui::FontId::proportional(11.),Color32::LIGHT_GRAY);}
                    if r.on_hover_text(label).clicked(){*current=id.to_owned();}
                });
            }
        });
        if total==0{ui.weak("Aucun modèle correspondant.");}
        ui.horizontal(|ui|{
            if ui.add_enabled(self.page>0,egui::Button::new("Précédent")).clicked(){self.page-=1;}
            ui.label(format!("{}/{}",self.page+1,pages));
            if ui.add_enabled(self.page+1<pages,egui::Button::new("Suivant")).clicked(){self.page+=1;}
        });
        ui.separator();
        let (r,p)=ui.allocate_painter(Vec2::new(ui.available_width(),92.),egui::Sense::hover());
        p.rect_filled(r.rect,8.,Color32::from_rgb(35,47,59));
        let target=Rect::from_center_size(r.rect.center(),Vec2::splat(80.));
        for part in &parts{
            let Some(id)=selection.get(*part)else{continue;};
            let Some(reference)=catalogue.choices(part).find(|t|t.id==*id).map(|t|&t.url)else{continue;};
            let Some(url)=base.as_ref().and_then(|b|safe_reference(b,reference))else{continue;};
            if let Some(texture)=cache.get(url.as_str()){
                let [w,h]=texture.size();if w>=96&&h>=128{p.image(texture.id(),target,front_uv(w,h),Color32::WHITE);}
            }
        }
        selection.retain(|part,id|!id.is_empty()&&parts.contains(&part.as_str()));
    }
}
fn required(c:&live::Catalogue,part:&str)->bool{part=="woka"||c.parts.get(part).and_then(|p|p.required).unwrap_or(part=="body")}
fn part_label(p:&str)->&'static str{match p{"body"=>"Corps","eyes"=>"Yeux","hair"=>"Cheveux","clothes"=>"Tenue","hat"=>"Chapeau","accessory"=>"Accessoire",_=>"Avatar"}}
fn safe_reference(base:&url::Url,r:&str)->Option<url::Url>{
    if r.is_empty(){return None;}
    let u=base.join("/").ok()?.join(r).ok()?;
    if base.scheme()=="https"&&u.scheme()!="https"{return None;}
    crate::network::validated_url(u.as_str()).ok()
}
fn front_uv(w:usize,h:usize)->Rect{Rect::from_min_max(Pos2::new(32./w as f32,0.),Pos2::new(64./w as f32,32./h as f32))}
#[cfg(test)]
mod tests{
    #[test]fn thumbnail_page_is_bounded(){assert_eq!(super::PAGE,9);}
    #[test]fn relative_avatar_resource_uses_front_root(){let b=url::Url::parse("https://play.example/@/team/world/room").unwrap();assert_eq!(super::safe_reference(&b,"resources/avatar.png").unwrap().as_str(),"https://play.example/resources/avatar.png");}
    #[test]fn refuses_insecure_avatar_resource(){let b=url::Url::parse("https://example.org/").unwrap();assert!(super::safe_reference(&b,"http://example.org/avatar.png").is_none());}
}
