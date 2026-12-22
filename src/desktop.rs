//! Compact native desktop shell. Uses egui primitives, no browser or external UI resources.
use eframe::egui::{self,Color32};

pub const ACCENT:Color32=Color32::from_rgb(100,205,192);
pub const PANEL:Color32=Color32::from_rgb(25,34,45);
pub const ACTIVE:Color32=Color32::from_rgb(32,83,84);

pub fn theme(ctx:&egui::Context){
    let mut visuals=egui::Visuals::dark();
    visuals.panel_fill=PANEL;
    visuals.window_fill=Color32::from_rgb(30,40,52);
    visuals.faint_bg_color=Color32::from_rgb(35,47,59);
    visuals.selection.bg_fill=ACTIVE;
    visuals.widgets.inactive.bg_fill=Color32::from_rgb(45,58,71);
    visuals.widgets.hovered.bg_fill=Color32::from_rgb(56,76,88);
    visuals.widgets.active.bg_fill=ACTIVE;
    ctx.set_visuals(visuals);
    ctx.style_mut(|s|{s.spacing.button_padding=egui::vec2(9.,6.);s.spacing.item_spacing=egui::vec2(7.,6.);});
}
pub fn button(ui:&mut egui::Ui,label:impl Into<egui::WidgetText>,active:bool,tip:&str)->bool{
    let b=egui::Button::new(label).selected(active).min_size(egui::vec2(36.,32.));
    ui.add(b).on_hover_text(tip).clicked()
}
pub fn status_color(code:i32)->Color32{
    match code{1=>ACCENT,8|9=>Color32::from_rgb(241,114,105),3|10|14=>Color32::from_rgb(244,181,99),_=>Color32::from_rgb(150,166,183)}
}
pub fn dot(ui:&mut egui::Ui,color:Color32){
    let (r,p)=ui.allocate_painter(egui::vec2(10.,10.),egui::Sense::hover());p.circle_filled(r.rect.center(),4.,color);
}
// Never copy authentication query strings, userinfo, or fragments from room URLs.
pub fn invitation(value:&str)->Option<String>{
    let mut u=crate::network::validated_url(value).ok()?;
    u.set_query(None);u.set_fragment(None);Some(u.to_string())
}
#[derive(Clone,Copy,Debug)]
pub struct Features{pub chat:bool,pub matrix:bool,pub people:bool,pub say:bool,pub upload:bool,pub recording:bool}
impl Default for Features{fn default()->Self{Self::from_server(None,None,None,None)}}
impl Features{
    pub fn with_recording(mut self,allowed:bool)->Self{self.recording=allowed;self}
    pub fn with_upload(mut self,upload:Option<bool>)->Self{self.upload=upload.unwrap_or(true);self}
    pub fn from_server(chat:Option<bool>,matrix:Option<bool>,people:Option<bool>,say:Option<bool>)->Self{
        Self{chat:chat.unwrap_or(true),matrix:matrix.unwrap_or(true),people:people.unwrap_or(true),say:say.unwrap_or(true),upload:true,recording:false}
    }
}
#[derive(Default)]
pub struct Shell{
    pub settings:bool,pub people:bool,pub people_query:String,pub peer:Option<i32>,pub fullscreen:bool,
    pub share_notice:Option<std::time::Instant>,pub show_advanced:bool,pub preferences_notice:String,
    pub attention:bool,last_attention:Option<std::time::Instant>,
}
impl Shell{
    pub fn leave(&mut self){self.people=false;self.peer=None;self.people_query.clear();self.share_notice=None;}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn invite_does_not_copy_secrets(){
        assert_eq!(invitation("https://play.example.org/@/org/world/room?token=secret#moveTo=x").as_deref(),Some("https://play.example.org/@/org/world/room"));
        assert!(invitation("https://user:pass@play.example.org/room").is_none());
    }
    #[test]fn feature_defaults_and_explicit_restrictions(){
        let f=Features::from_server(Some(false),None,Some(false),Some(true));
        assert!(!f.chat&&f.matrix&&!f.people&&f.say);
    }
}
