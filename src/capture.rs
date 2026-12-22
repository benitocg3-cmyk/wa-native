//! Native camera and desktop capture, reduced to bounded I420 frames.
//! Capture starts only on an explicit UI command and stops on drop.
use livekit::webrtc::{
    desktop_capturer::{DesktopCapturer,DesktopCapturerOptions,DesktopCaptureSourceType,CaptureError},
    video_frame::{I420Buffer,VideoBuffer,VideoFrame,VideoRotation},
    video_source::{VideoResolution,native::NativeVideoSource},
};
use std::{sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering}},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
use crate::preferences::Resolution as Quality;
use nokhwa::{Camera,pixel_format::RgbFormat,utils::{CameraIndex,CameraFormat,FrameFormat,RequestedFormat,RequestedFormatType,Resolution}};

#[derive(Clone,Debug)]
pub struct SourceInfo {pub id:u64,pub name:String,pub window:bool}
pub fn screen_sources(window:bool)->Vec<SourceInfo>{
    let kind=if window{DesktopCaptureSourceType::Window}else{DesktopCaptureSourceType::Screen};
    let Some(capturer)=DesktopCapturer::new(DesktopCapturerOptions::new(kind)) else{return vec![]};
    capturer.get_source_list().into_iter().take(100).enumerate().map(|(i,s)|SourceInfo{id:s.id(),name:if s.title().is_empty(){format!("Écran {}",i+1)}else{s.title()},window}).collect()
}
#[derive(Clone)]
pub enum Kind{Camera(u32,Quality),Screen(Option<SourceInfo>,Quality)}
impl Kind{pub fn resolution(&self)->Quality{match self{Self::Camera(_,q)|Self::Screen(_,q)=>*q}}}
pub struct Capture{
    pub source:NativeVideoSource,
    stop:Arc<AtomicBool>,
    pub alive:Arc<AtomicBool>,
    dimensions:Arc<AtomicU64>,
}
impl Drop for Capture{fn drop(&mut self){self.stop.store(true,Ordering::Release);}}
impl Capture{
    /// Dimensions of the most recent published frame, including aspect ratio.
    pub fn dimensions(&self)->(u32,u32){let packed=self.dimensions.load(Ordering::Acquire);((packed>>32) as u32,packed as u32)}
    pub async fn start_preview(kind:Kind,preview:Option<(crate::media::Frames,crate::media::Focus,eframe::egui::Context)>)->Result<Self,String>{
        let screen=matches!(kind,Kind::Screen(..));
        let (width,height)=kind.resolution().dimensions();
        let source=NativeVideoSource::new(VideoResolution{width,height},screen);
        Self::start_with_source_preview(kind,source,preview).await
    }
    pub async fn start_with_source(kind:Kind,source:NativeVideoSource)->Result<Self,String>{Self::start_with_source_preview(kind,source,None).await}
    pub async fn start_with_source_preview(kind:Kind,source:NativeVideoSource,preview:Option<(crate::media::Frames,crate::media::Focus,eframe::egui::Context)>)->Result<Self,String>{
        let source_worker=source.clone();
        let stop=Arc::new(AtomicBool::new(false));let cancelled=stop.clone();
        let alive=Arc::new(AtomicBool::new(true));let running=alive.clone();
        let dimensions=Arc::new(AtomicU64::new(0));let frame_size=dimensions.clone();
        let (ready,rx)=tokio::sync::oneshot::channel();
        std::thread::spawn(move||{
            match kind{
                Kind::Camera(index,quality)=>camera(index,quality,source_worker,cancelled.clone(),frame_size,ready,preview),
                Kind::Screen(selection,quality)=>screen_capture(selection,quality,source_worker,cancelled.clone(),frame_size,ready,preview),
            }
            running.store(false,Ordering::Release);
        });
        let capture=Self{source,stop,alive,dimensions};
        match tokio::time::timeout(Duration::from_secs(30),rx).await{
            Ok(Ok(Ok(())))=>Ok(capture),
            Ok(Ok(Err(e)))=>Err(e),
            _=>Err("Capture interrompue ou permission non accordée.".into()),
        }
    }
}
fn camera(index:u32,quality:Quality,source:NativeVideoSource,stop:Arc<AtomicBool>,frame_size:Arc<AtomicU64>,ready:tokio::sync::oneshot::Sender<Result<(),String>>,preview:Option<(crate::media::Frames,crate::media::Focus,eframe::egui::Context)>){
    #[cfg(target_os="macos")]
    {
        let (tx,rx)=std::sync::mpsc::sync_channel(1);
        nokhwa::nokhwa_initialize(move|ok|{let _=tx.try_send(ok);});
        if rx.recv_timeout(Duration::from_secs(25)).ok()!=Some(true){let _=ready.send(Err("Autorisation caméra refusée.".into()));return;}
    }
    let (max_w,max_h)=quality.dimensions();
    let format=RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(CameraFormat::new(Resolution::new(max_w,max_h),FrameFormat::MJPEG,15)));
    let mut camera=match Camera::new(CameraIndex::Index(index),format).or_else(|_|Camera::new(CameraIndex::Index(index),RequestedFormat::new::<RgbFormat>(RequestedFormatType::HighestResolution(Resolution::new(max_w,max_h))))){
        Ok(camera)=>camera,
        Err(_)=>{let _=ready.send(Err("Caméra inaccessible.".into()));return;}
    };
    if stop.load(Ordering::Acquire) || camera.open_stream().is_err(){let _=ready.send(Err("Caméra indisponible.".into()));return;}
    let mut ready=Some(ready);
    let mut last=Instant::now()-Duration::from_secs(1);
    while !stop.load(Ordering::Acquire){
        if let Ok(frame)=camera.frame(){
            if last.elapsed()<Duration::from_millis(66){continue;}
            if let Ok(rgb)=frame.decode_image::<RgbFormat>(){
                let (w,h)=(rgb.width() as usize,rgb.height() as usize);
                if let Some(buffer)=rgb_to_i420(rgb.as_raw(),w,h,w*3,3,false,max_w as usize,max_h as usize){
                    if stop.load(Ordering::Acquire){break;}
                    if let Some((frames,focus,ctx))=preview.as_ref().filter(|(_,focus,_)|crate::media::preview_visible(focus,"local-camera")){
                        if let Some((size,mut rgb))=crate::media::render_frame_at(&buffer,VideoRotation::VideoRotation0,crate::media::preview_resolution(focus,"local-camera",false)){
                            // Mirror only the local preview, never the published camera.
                            for row in rgb.chunks_exact_mut(size[0]*3){for x in 0..size[0]/2{for channel in 0..3{row.swap(x*3+channel,(size[0]-1-x)*3+channel);}}}
                            if let Ok(mut map)=frames.lock(){if !stop.load(Ordering::Acquire){map.insert("local-camera".into(),Some(crate::media::Frame{size,rgb,name:"Moi".into(),owner:None,screen_target:None}));}}
                            ctx.request_repaint();
                        }
                    }
                    if stop.load(Ordering::Acquire){break;}
                    publish(&source,buffer,&frame_size);last=Instant::now();
                    if let Some(ready)=ready.take(){let _=ready.send(Ok(()));}
                }
            }
        }else{break;}
    }
    let _=camera.stop_stream();
    if let Some(ready)=ready.take(){let _=ready.send(Err("Aucune image de la caméra n’a pu être capturée.".into()));}
}
fn screen_capture(selection:Option<SourceInfo>,quality:Quality,source:NativeVideoSource,stop:Arc<AtomicBool>,frame_size:Arc<AtomicU64>,ready:tokio::sync::oneshot::Sender<Result<(),String>>,preview:Option<(crate::media::Frames,crate::media::Focus,eframe::egui::Context)>){
    let kind=if selection.as_ref().is_some_and(|s|s.window){DesktopCaptureSourceType::Window}else{DesktopCaptureSourceType::Screen};
    #[cfg(target_os="linux")]
    let kind=if selection.is_none() && std::env::var_os("WAYLAND_DISPLAY").is_some(){DesktopCaptureSourceType::Generic}else{kind};
    let mut options=DesktopCapturerOptions::new(kind);options.set_include_cursor(true);
    #[cfg(target_os="macos")]
    if selection.is_some(){options.set_sck_system_picker(false);}
    let Some(mut capturer)=DesktopCapturer::new(options) else{let _=ready.send(Err("Capture d’écran inaccessible.".into()));return;};
    let selected=selection.as_ref().and_then(|wanted|capturer.get_source_list().into_iter().find(|s|s.id()==wanted.id));
    if selection.is_some() && selected.is_none(){let _=ready.send(Err("Source d'écran disparue.".into()));return;}
    #[cfg(target_os="windows")]
    if selected.is_none(){let _=ready.send(Err("Sélectionne un écran ou une fenêtre.".into()));return;}
    let (max_w,max_h)=quality.dimensions();
    let callback_stop=stop.clone();
    let mut ready=Some(ready);
    let mut last_preview=Instant::now()-Duration::from_secs(1);
    capturer.start_capture(selected,move|result|{
        if callback_stop.load(Ordering::Acquire){return;}
        match result{
            Ok(frame)=>{
                if frame.width()<=0 || frame.height()<=0{return;}
                let Some(raw)=RgbFrame::new(frame.data(),frame.width() as usize,frame.height() as usize,frame.stride() as usize,4,true)else{return;};
                if let Some(buffer)=raw.to_i420(max_w as usize,max_h as usize){
                    if last_preview.elapsed()>Duration::from_millis(180){
                        if let Some((frames,focus,ctx))=preview.as_ref().filter(|(_,focus,_)|crate::media::preview_visible(focus,"local-screen")){
                            // Preview the native sRGB source directly, not the
                            // transmitted 4:2:0 buffer (which loses chroma detail).
                            let (pw,ph)=crate::media::preview_resolution(focus,"local-screen",true).dimensions();
                            if let Some((size,rgb))=raw.preview(pw.min(max_w) as usize,ph.min(max_h) as usize){
                                if let Ok(mut map)=frames.lock(){if !callback_stop.load(Ordering::Acquire){map.insert("local-screen".into(),Some(crate::media::Frame{size,rgb,name:"Mon écran".into(),owner:None,screen_target:Some(String::new())}));}}
                                ctx.request_repaint();last_preview=Instant::now();
                            }
                        }
                    }
                    if callback_stop.load(Ordering::Acquire){return;}
                    publish(&source,buffer,&frame_size);
                    if let Some(ready)=ready.take(){let _=ready.send(Ok(()));}
                }
            }
            Err(CaptureError::Permanent)=>{
                callback_stop.store(true,Ordering::Release);
                if let Some(ready)=ready.take(){let _=ready.send(Err("Partage d'écran refusé ou interrompu.".into()));}
            }
            _=>{}
        }
    });
    while !stop.load(Ordering::Acquire){
        capturer.capture_frame();
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn publish(source:&NativeVideoSource,buffer:I420Buffer,dimensions:&AtomicU64){
    dimensions.store((u64::from(buffer.width())<<32)|u64::from(buffer.height()),Ordering::Release);
    let mut frame=VideoFrame::new(VideoRotation::VideoRotation0,buffer);
    frame.timestamp_us=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_micros().min(i64::MAX as u128) as i64;
    source.capture_frame(&frame);
}
/// RGB/BGRA views borrow the native frame. The unused desktop alpha byte
/// is deliberately ignored; WebRTC desktop frames need not have opaque alpha.
struct RgbFrame<'a>{data:&'a [u8],w:usize,h:usize,stride:usize,bpp:usize,bgra:bool}
impl<'a> RgbFrame<'a>{
    fn new(data:&'a [u8],w:usize,h:usize,stride:usize,bpp:usize,bgra:bool)->Option<Self>{
        if w<2||h<2||w>8192||h>8192||bpp<3||stride<w.checked_mul(bpp)?||data.len()<stride.checked_mul(h-1)?.checked_add(w.checked_mul(bpp)?)?{return None;}
        Some(Self{data,w,h,stride,bpp,bgra})
    }
    fn dimensions(&self,max_w:usize,max_h:usize,even:bool)->Option<(usize,usize)>{
        if max_w<2||max_h<2{return None;}
        let factor=(max_w as f64/self.w as f64).min(max_h as f64/self.h as f64).min(1.0);
        let (w,h)=((self.w as f64*factor) as usize,(self.h as f64*factor) as usize);
        Some(if even{((w&!1).max(2),(h&!1).max(2))}else{(w.max(1),h.max(1))})
    }
    #[inline]
    fn pixel(&self,x:usize,y:usize,dw:usize,dh:usize)->[i32;3]{
        let i=(y*self.h/dh)*self.stride+(x*self.w/dw)*self.bpp;
        let p=&self.data[i..i+3];
        let rgb=if self.bgra{[p[2],p[1],p[0]]}else{[p[0],p[1],p[2]]};
        rgb.map(i32::from)
    }
    fn preview(&self,max_w:usize,max_h:usize)->Option<([usize;2],Vec<u8>)>{
        let (dw,dh)=self.dimensions(max_w,max_h,false)?;
        let mut pixels=vec![0;dw*dh*3];
        for y in 0..dh{for x in 0..dw{
            let i=(y*dw+x)*3;
            let rgb=self.pixel(x,y,dw,dh);
            pixels[i..i+3].copy_from_slice(&rgb.map(|c|c as u8));
        }}
        Some(([dw,dh],pixels))
    }
    fn to_i420(&self,max_w:usize,max_h:usize)->Option<I420Buffer>{
        let (dw,dh)=self.dimensions(max_w,max_h,true)?;
        let mut output=I420Buffer::new(dw as u32,dh as u32);
        let (ys,us,vs)=output.strides();
        let (yp,up,vp)=output.data_mut();
        // BT.601 limited-range I420 is also the conventional libyuv desktop
        // capture format in WebRTC. Do not mix full-range and limited-range.
        // Process a 2×2 block once rather than reading each source pixel twice.
        for y in 0..dh/2{for x in 0..dw/2{
            let mut r=0;let mut g=0;let mut b=0;
            for dy in 0..2{for dx in 0..2{
                let (px,py)=(x*2+dx,y*2+dy);
                let [rr,gg,bb]=self.pixel(px,py,dw,dh);
                yp[py*ys as usize+px]=(((66*rr+129*gg+25*bb+128)>>8)+16).clamp(16,235) as u8;
                r+=rr;g+=gg;b+=bb;
            }}
            // Average chroma before quantizing; use the full sum to avoid
            // introducing an extra quantization bias in saturated details.
            up[y*us as usize+x]=(((-38*r-74*g+112*b+512)>>10)+128).clamp(16,240) as u8;
            vp[y*vs as usize+x]=(((112*r-94*g-18*b+512)>>10)+128).clamp(16,240) as u8;
        }}
        Some(output)
    }
}
pub fn rgb_to_i420(data:&[u8],w:usize,h:usize,stride:usize,bpp:usize,bgra:bool,max_w:usize,max_h:usize)->Option<I420Buffer>{
    RgbFrame::new(data,w,h,stride,bpp,bgra)?.to_i420(max_w,max_h)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn rejects_short_camera_buffer(){assert!(rgb_to_i420(&[0;2],16,16,48,3,false,640,480).is_none());}
    #[test]fn desktop_preview_preserves_srgb_and_ignores_alpha_and_padding(){
        let raw=[0,0,255,0,0,255,0,33,99,99,255,0,0,128,64,64,64,255];
        let frame=RgbFrame::new(&raw,2,2,10,4,true).unwrap();
        let (size,pixels)=frame.preview(640,360).unwrap();
        assert_eq!(size,[2,2]);assert_eq!(pixels,[255,0,0,0,255,0,0,0,255,64,64,64]);
    }
    #[test]fn desktop_limited_range_and_color_roundtrip(){
        for color in [[0,0,0],[255,255,255],[128,128,128],[255,0,0],[0,255,0],[0,0,255],[20,110,220]]{
            let raw=[color[2],color[1],color[0],0].repeat(4);
            let frame=RgbFrame::new(&raw,2,2,8,4,true).unwrap();
            let buffer=frame.to_i420(640,360).unwrap();
            let (y,u,v)=buffer.data();
            if color==[0,0,0]{assert_eq!((y[0],u[0],v[0]),(16,128,128));}
            if color==[255,255,255]{assert_eq!((y[0],u[0],v[0]),(235,128,128));}
            let (_,output)=crate::media::render_frame_at(&buffer,VideoRotation::VideoRotation0,Quality::P360).unwrap();
            for (actual,expected) in output[..3].iter().zip(color){assert!(actual.abs_diff(expected)<=2,"{color:?} -> {output:?}");}
        }
    }
    #[test]fn standard_screen_preview_and_encoded_gray_match(){
        let raw=[64,64,64,0].repeat(4);let frame=RgbFrame::new(&raw,2,2,8,4,true).unwrap();
        let (_,preview)=frame.preview(640,360).unwrap();
        let sent=frame.to_i420(640,360).unwrap();
        let (_,decoded)=crate::media::render_frame_at(&sent,VideoRotation::VideoRotation0,Quality::P360).unwrap();
        assert_eq!(preview[0],64);assert!(preview[0].abs_diff(decoded[0])<=1);
    }
}
