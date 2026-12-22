//! Original tiny line icons rasterized once into the existing egui texture atlas.
//! No font download, SVG renderer, or external UI assets.
use eframe::egui;
#[derive(Clone,Copy,Debug,Hash)]
pub enum Icon{Chat,People,Search,Edit,Settings,Invite,Mic,MicOff,Camera,CameraOff,Listen,Hangup,Expand,Screen,ScreenOff,Map,More,Profile,Smile}
const SIZE:usize=32;
type Point=(f32,f32);
fn line(p:&mut [u8],a:Point,b:Point){
    let d=(b.0-a.0,b.1-a.1);let length=d.0*d.0+d.1*d.1;
    for y in 0..SIZE{for x in 0..SIZE{
        let q=(x as f32+0.5-a.0,y as f32+0.5-a.1);
        let t=if length>0.{((q.0*d.0+q.1*d.1)/length).clamp(0.,1.)}else{0.};
        let dist=((q.0-d.0*t).powi(2)+(q.1-d.1*t).powi(2)).sqrt();
        let coverage=((1.9-dist).clamp(0.,1.)*255.) as u8;
        let i=(y*SIZE+x)*4;p[i+3]=p[i+3].max(coverage);
    }}
}
fn path(p:&mut [u8],points:&[Point]){for pair in points.windows(2){line(p,pair[0],pair[1]);}}
fn circle(p:&mut [u8],c:Point,r:f32){
    let mut prev=(c.0+r,c.1);
    for i in 1..=24{let a=i as f32*std::f32::consts::TAU/24.;let next=(c.0+r*a.cos(),c.1+r*a.sin());line(p,prev,next);prev=next;}
}
fn raster(icon:Icon)->Vec<u8>{
    let mut rgba=vec![255;SIZE*SIZE*4];for i in (3..rgba.len()).step_by(4){rgba[i]=0;}
    let p=&mut rgba[..];
    match icon{
        Icon::Chat=>{path(p,&[(4.,5.),(28.,5.),(28.,22.),(13.,22.),(5.,28.),(7.,22.),(4.,22.),(4.,5.)]);line(p,(10.,11.),(22.,11.));line(p,(10.,16.),(19.,16.));}
        Icon::People=>{circle(p,(12.,10.),5.);circle(p,(24.,12.),3.8);path(p,&[(3.,27.),(3.,22.),(7.,18.),(17.,18.),(21.,22.),(21.,27.)]);path(p,&[(22.,19.),(27.,20.),(30.,24.),(30.,27.)]);}
        Icon::Map=>{path(p,&[(3.,7.),(12.,3.),(21.,7.),(29.,3.),(29.,25.),(21.,29.),(12.,25.),(3.,29.),(3.,7.)]);line(p,(12.,3.),(12.,25.));line(p,(21.,7.),(21.,29.));}
        Icon::More=>{for x in [6.,16.,26.]{circle(p,(x,16.),1.8);}}
        Icon::Profile=>{circle(p,(16.,10.),6.);path(p,&[(4.,29.),(4.,24.),(9.,19.),(23.,19.),(28.,24.),(28.,29.)]);}
        Icon::Smile=>{circle(p,(16.,16.),13.);circle(p,(11.,12.),1.);circle(p,(21.,12.),1.);path(p,&[(10.,19.),(13.,22.),(19.,22.),(22.,19.)]);}
        Icon::Search=>{circle(p,(13.5,13.5),8.5);line(p,(20.,20.),(28.,28.));}
        Icon::Edit=>{path(p,&[(5.,20.),(22.,3.),(29.,10.),(12.,27.),(3.,29.),(5.,20.)]);line(p,(18.,7.),(25.,14.));}
        Icon::Settings=>{for y in [7.,16.,25.]{line(p,(4.,y),(28.,y));}for (x,y) in [(12.,7.),(23.,16.),(9.,25.)]{line(p,(x,y-3.),(x,y+3.));}}
        Icon::Invite=>{circle(p,(11.,9.),5.);path(p,&[(2.,27.),(2.,22.),(6.,17.),(16.,17.),(20.,22.),(20.,27.)]);line(p,(25.,7.),(25.,17.));line(p,(20.,12.),(30.,12.));}
        Icon::Mic|Icon::MicOff=>{
            path(p,&[(12.,4.),(20.,4.),(20.,17.),(16.,20.),(12.,17.),(12.,4.)]);
            path(p,&[(7.,15.),(7.,19.),(11.,24.),(21.,24.),(25.,19.),(25.,15.)]);
            line(p,(16.,24.),(16.,29.));line(p,(11.,29.),(21.,29.));
            if matches!(icon,Icon::MicOff){line(p,(3.,3.),(29.,29.));}
        }
        Icon::Camera|Icon::CameraOff=>{
            path(p,&[(3.,8.),(21.,8.),(21.,24.),(3.,24.),(3.,8.)]);
            path(p,&[(21.,13.),(29.,8.),(29.,24.),(21.,19.)]);
            if matches!(icon,Icon::CameraOff){line(p,(3.,3.),(29.,29.));}
        }
        Icon::Listen=>{path(p,&[(4.,20.),(4.,12.),(7.,6.),(13.,3.),(19.,3.),(25.,6.),(28.,12.),(28.,20.)]);path(p,&[(4.,17.),(9.,17.),(9.,27.),(4.,27.),(4.,17.)]);path(p,&[(28.,17.),(23.,17.),(23.,27.),(28.,27.),(28.,17.)]);}
        Icon::Expand=>{path(p,&[(4.,12.),(4.,4.),(12.,4.)]);path(p,&[(20.,4.),(28.,4.),(28.,12.)]);path(p,&[(28.,20.),(28.,28.),(20.,28.)]);path(p,&[(12.,28.),(4.,28.),(4.,20.)]);}
        Icon::Screen|Icon::ScreenOff=>{path(p,&[(3.,5.),(29.,5.),(29.,23.),(3.,23.),(3.,5.)]);line(p,(16.,23.),(16.,28.));line(p,(10.,28.),(22.,28.));if matches!(icon,Icon::ScreenOff){line(p,(3.,3.),(29.,29.));}}
        Icon::Hangup=>{path(p,&[(3.,20.),(3.,15.),(8.,11.),(24.,11.),(29.,15.),(29.,20.),(22.,20.),(22.,16.),(10.,16.),(10.,20.),(3.,20.)]);}
    }
    rgba
}
fn texture(ui:&egui::Ui,icon:Icon)->egui::TextureHandle{
    let id=egui::Id::new(("wa-native-ui-icon",icon));
    let existing=ui.ctx().data_mut(|data|data.get_temp::<egui::TextureHandle>(id));
    existing.unwrap_or_else(||{
        let texture=ui.ctx().load_texture(format!("ui-icon-{icon:?}"),egui::ColorImage::from_rgba_unmultiplied([SIZE,SIZE],&raster(icon)),egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|data|data.insert_temp(id,texture.clone()));
        texture
    })
}
pub fn button(ui:&mut egui::Ui,icon:Icon,label:impl Into<egui::WidgetText>,active:bool,enabled:bool,tip:&str)->bool{
    let texture=texture(ui,icon);
    let image=egui::Image::new(&texture).fit_to_exact_size(egui::vec2(16.,16.));
    let button=egui::Button::image_and_text(image,label).image_tint_follows_text_color(true).selected(active).corner_radius(6).min_size(egui::vec2(36.,32.));
    ui.add_enabled(enabled,button).on_disabled_hover_text(tip).on_hover_text(tip).clicked()
}
pub fn compact(ui:&mut egui::Ui,icon:Icon,active:bool,enabled:bool,tip:&str)->bool{
    let texture=texture(ui,icon);
    let muted=matches!(icon,Icon::MicOff|Icon::CameraOff|Icon::Hangup|Icon::ScreenOff);
    let fill=if muted{egui::Color32::from_rgb(112,49,56)}else if active{crate::desktop::ACTIVE}else{ui.visuals().widgets.inactive.bg_fill};
    let image=egui::Image::new(&texture).fit_to_exact_size(egui::vec2(19.,19.));
    let button=egui::Button::image(image).fill(fill).corner_radius(10).min_size(egui::vec2(38.,36.));
    ui.add_enabled(enabled,button).on_disabled_hover_text(tip).on_hover_text(tip).clicked()
}
pub fn menu<R>(ui:&mut egui::Ui,icon:Icon,active:bool,tip:&str,add_contents:impl FnOnce(&mut egui::Ui)->R)->bool{
    let texture=texture(ui,icon);
    let fill=if matches!(icon,Icon::ScreenOff|Icon::MicOff|Icon::CameraOff){egui::Color32::from_rgb(112,49,56)}else if active{crate::desktop::ACTIVE}else{ui.visuals().widgets.inactive.bg_fill};
    let image=egui::Image::new(&texture).fit_to_exact_size(egui::vec2(19.,19.));
    let button=egui::Button::image(image).fill(fill).corner_radius(10).min_size(egui::vec2(38.,36.));
    let response=egui::menu::menu_custom_button(ui,button,add_contents);
    let shown=response.inner.is_some();response.response.on_hover_text(tip);shown
}
pub fn indicator(ui:&mut egui::Ui,icon:Icon,active:bool,tip:&str){
    let texture=texture(ui,icon);let tint=if active{crate::desktop::ACCENT}else{egui::Color32::from_rgb(255,136,135)};
    ui.add(egui::Image::new(&texture).fit_to_exact_size(egui::vec2(15.,15.)).tint(tint)).on_hover_text(tip);
}
#[cfg(test)]
mod tests{
    #[test]fn icon_has_transparent_background_and_visible_lines(){let data=super::raster(super::Icon::Chat);assert_eq!(data.len(),32*32*4);assert_eq!(data[3],0);assert!(data.iter().skip(3).step_by(4).any(|&a|a==255));}
}
