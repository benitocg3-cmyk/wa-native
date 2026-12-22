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
    match code{1=>ACCENT,2|8|9|13=>Color32::from_rgb(241,114,105),3|10|14=>Color32::from_rgb(244,181,99),4|5|11|12=>Color32::from_rgb(111,177,242),7=>Color32::from_rgb(182,140,242),_=>Color32::from_rgb(150,166,183)}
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
pub struct Features{pub chat:bool,pub matrix:bool,pub people:bool,pub say:bool,pub upload:bool,pub recording:bool,pub force_name:bool,pub report:bool}
impl Default for Features{fn default()->Self{Self::from_server(None,None,None,None)}}
impl Features{
    pub fn with_recording(mut self,allowed:bool)->Self{self.recording=allowed;self}
    pub fn with_reporting(mut self,allowed:Option<bool>)->Self{self.report=allowed==Some(true);self}
    pub fn with_name_policy(mut self,policy:Option<&str>)->Self{self.force_name=policy==Some("force_opid");self}
    pub fn with_upload(mut self,upload:Option<bool>)->Self{self.upload=upload.unwrap_or(true);self}
    pub fn from_server(chat:Option<bool>,matrix:Option<bool>,people:Option<bool>,say:Option<bool>)->Self{
        Self{chat:chat.unwrap_or(true),matrix:matrix.unwrap_or(true),people:people.unwrap_or(true),say:say.unwrap_or(true),upload:true,recording:false,force_name:false,report:false}
    }
}
/// Reserve only one toolbar row: a full-height child with vertical centring
/// would otherwise pull the controls and the top panel down into the map.
pub fn action_group<R>(ui:&mut egui::Ui,layout:egui::Layout,contents:impl FnOnce(&mut egui::Ui)->R)->egui::InnerResponse<R>{
    let width=ui.available_width();
    ui.allocate_ui_with_layout(egui::vec2(width,40.),layout,contents)
}
#[derive(Default)]
pub struct Shell{
    pub duplicate:bool,pub duplicate_dont_remind:bool,pub duplicate_checkbox:bool,pub settings:bool,pub actions:bool,pub action_prompted:bool,pub people:bool,pub people_query:String,pub peer:Option<i32>,pub fullscreen:bool,
    pub share_notice:Option<std::time::Instant>,pub show_advanced:bool,pub preferences_notice:String,
    pub attention:bool,last_attention:Option<std::time::Instant>,
    pub invite_sound:bool,last_ring:Option<std::time::Instant>,
    ring_busy:std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Shell{
    pub fn new()->Self{Self{attention:true,invite_sound:true,..Default::default()}}
    pub fn leave(&mut self){self.duplicate=false;self.duplicate_checkbox=false;self.people=false;self.actions=false;self.action_prompted=false;self.peer=None;self.people_query.clear();self.share_notice=None;}
    /// Request standard taskbar/dock attention only for a background window.
    /// No message bodies or personal data are submitted to the OS.
    pub fn alert(&mut self,ctx:&egui::Context){
        let now=std::time::Instant::now();
        if self.attention&&!ctx.input(|i|i.raw.focused)&&self.last_attention.is_none_or(|at|now.saturating_duration_since(at)>=std::time::Duration::from_secs(5)){
            self.last_attention=Some(now);ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
    }
    /// A short original two-tone alert. The native output exists only during
    /// playback, with at most one worker; no microphone or network fetch.
    pub fn ring(&mut self){
        use std::{sync::atomic::Ordering,time::{Duration,Instant}};
        use rodio::{OutputStreamBuilder,Sink,Source,source::SineWave};
        let now=Instant::now();
        if !self.invite_sound||self.last_ring.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_secs(5)){return;}
        if self.ring_busy.swap(true,Ordering::AcqRel){return;}
        self.last_ring=Some(now);
        let busy=self.ring_busy.clone();
        std::thread::spawn(move||{
            struct Done(std::sync::Arc<std::sync::atomic::AtomicBool>);
            impl Drop for Done{fn drop(&mut self){self.0.store(false,Ordering::Release);}}
            let _done=Done(busy);
            if let Ok(stream)=OutputStreamBuilder::open_default_stream(){
                let sink=Sink::connect_new(stream.mixer());
                sink.append(SineWave::new(660.).take_duration(Duration::from_millis(115)).amplify(0.08));
                sink.append(SineWave::new(880.).take_duration(Duration::from_millis(145)).amplify(0.07));
                std::thread::sleep(Duration::from_millis(380));
            }
        });
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn toolbar_stays_compact_in_tall_windows(){
        let ctx=egui::Context::default();
        let _=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1440.,1000.))),..Default::default()},|ctx|{
            let bar=egui::TopBottomPanel::top("test-action-bar").show(ctx,|ui|{
                ui.columns(3,|columns|{
                    action_group(&mut columns[0],egui::Layout::left_to_right(egui::Align::Center),|ui|{let _=ui.button("Chat");});
                    action_group(&mut columns[1],egui::Layout::left_to_right(egui::Align::Center),|ui|{let _=ui.button("Micro");});
                    action_group(&mut columns[2],egui::Layout::right_to_left(egui::Align::Center),|ui|{let _=ui.button("Profil");});
                });
            });
            assert!(bar.response.rect.height()<80.,"the map should not be displaced by the toolbar");
        });
    }
    #[test]fn invite_does_not_copy_secrets(){
        assert_eq!(invitation("https://play.example.org/@/org/world/room?token=secret#moveTo=x").as_deref(),Some("https://play.example.org/@/org/world/room"));
        assert!(invitation("https://user:pass@play.example.org/room").is_none());
    }
    #[test]fn feature_defaults_and_explicit_restrictions(){
        let f=Features::from_server(Some(false),None,Some(false),Some(true));
        assert!(!f.chat&&f.matrix&&!f.people&&f.say);
        assert!(f.with_name_policy(Some("force_opid")).force_name);
        assert!(!f.with_name_policy(Some("user_input")).force_name);
    }
}
