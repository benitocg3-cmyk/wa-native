//! Native camera and desktop capture, reduced to bounded I420 frames.
//! Capture starts only on an explicit UI command and stops on drop.
use livekit::webrtc::{
    desktop_capturer::{DesktopCapturer,DesktopCapturerOptions,DesktopCaptureSourceType,CaptureError},
    video_frame::{I420Buffer,VideoFrame,VideoRotation},
    video_source::{VideoResolution,native::NativeVideoSource},
};
use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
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
}
impl Drop for Capture{fn drop(&mut self){self.stop.store(true,Ordering::Release);}}
impl Capture{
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
        let (ready,rx)=tokio::sync::oneshot::channel();
        std::thread::spawn(move||{
            match kind{
                Kind::Camera(index,quality)=>camera(index,quality,source_worker,cancelled.clone(),ready,preview),
                Kind::Screen(selection,quality)=>screen_capture(selection,quality,source_worker,cancelled.clone(),ready,preview),
            }
            running.store(false,Ordering::Release);
        });
        let capture=Self{source,stop,alive};
        match tokio::time::timeout(Duration::from_secs(30),rx).await{
            Ok(Ok(Ok(())))=>Ok(capture),
            Ok(Ok(Err(e)))=>Err(e),
            _=>Err("Capture interrompue ou permission non accordée.".into()),
        }
    }
}
fn camera(index:u32,quality:Quality,source:NativeVideoSource,stop:Arc<AtomicBool>,ready:tokio::sync::oneshot::Sender<Result<(),String>>,preview:Option<(crate::media::Frames,crate::media::Focus,eframe::egui::Context)>){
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
    let _=ready.send(Ok(()));
    let mut last=Instant::now()-Duration::from_secs(1);
    while !stop.load(Ordering::Acquire){
        if let Ok(frame)=camera.frame(){
            if last.elapsed()<Duration::from_millis(66){continue;}
            if let Ok(rgb)=frame.decode_image::<RgbFormat>(){
                let (w,h)=(rgb.width() as usize,rgb.height() as usize);
                if let Some(buffer)=rgb_to_i420(rgb.as_raw(),w,h,w*3,3,false,max_w as usize,max_h as usize){
                    if stop.load(Ordering::Acquire){break;}
                    if let Some((frames,focus,ctx))=&preview{
                        if let Some((size,mut rgb))=crate::media::render_frame_at(&buffer,VideoRotation::VideoRotation0,crate::media::preview_resolution(focus,"local-camera",false)){
                            // Mirror only the local preview, never the published camera.
                            for row in rgb.chunks_exact_mut(size[0]*3){for x in 0..size[0]/2{for channel in 0..3{row.swap(x*3+channel,(size[0]-1-x)*3+channel);}}}
                            if let Ok(mut map)=frames.lock(){if !stop.load(Ordering::Acquire){map.insert("local-camera".into(),Some(crate::media::Frame{size,rgb,name:"Moi".into(),owner:None,screen_target:None}));}}
                            ctx.request_repaint();
                        }
                    }
                    publish(&source,buffer);last=Instant::now();
                }
            }
        }else{break;}
    }
    let _=camera.stop_stream();
}
fn screen_capture(selection:Option<SourceInfo>,quality:Quality,source:NativeVideoSource,stop:Arc<AtomicBool>,ready:tokio::sync::oneshot::Sender<Result<(),String>>,preview:Option<(crate::media::Frames,crate::media::Focus,eframe::egui::Context)>){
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
                if let Some(buffer)=rgb_to_i420(frame.data(),frame.width() as usize,frame.height() as usize,frame.stride() as usize,4,true,max_w as usize,max_h as usize){
                    if last_preview.elapsed()>Duration::from_millis(180){
                        if let Some((frames,focus,ctx))=&preview{
                            if let Some((size,rgb))=crate::media::render_frame_at(&buffer,VideoRotation::VideoRotation0,crate::media::preview_resolution(focus,"local-screen",true)){
                                if let Ok(mut map)=frames.lock(){if !callback_stop.load(Ordering::Acquire){map.insert("local-screen".into(),Some(crate::media::Frame{size,rgb,name:"Mon écran".into(),owner:None,screen_target:Some(String::new())}));}}
                                ctx.request_repaint();last_preview=Instant::now();
                            }
                        }
                    }
                    publish(&source,buffer);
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
fn publish(source:&NativeVideoSource,buffer:I420Buffer){
    let mut frame=VideoFrame::new(VideoRotation::VideoRotation0,buffer);
    frame.timestamp_us=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_micros().min(i64::MAX as u128) as i64;
    source.capture_frame(&frame);
}
pub fn rgb_to_i420(data:&[u8],w:usize,h:usize,stride:usize,bpp:usize,bgra:bool,max_w:usize,max_h:usize)->Option<I420Buffer>{
    if w<2 || h<2 || w>8192 || h>8192 || bpp<3 || stride<w.checked_mul(bpp)? || data.len()<stride.checked_mul(h)?{return None;}
    let factor=(max_w as f64/w as f64).min(max_h as f64/h as f64).min(1.0);
    let dw=((w as f64*factor) as usize & !1).max(2);let dh=((h as f64*factor) as usize & !1).max(2);
    let mut output=I420Buffer::new(dw as u32,dh as u32);
    let (ys,us,vs)=output.strides();
    let (yp,up,vp)=output.data_mut();
    let rgb=|x:usize,y:usize|{let i=(y*h/dh)*stride+(x*w/dw)*bpp;let p=&data[i..i+3];if bgra{(p[2] as i32,p[1] as i32,p[0] as i32)}else{(p[0] as i32,p[1] as i32,p[2] as i32)}};
    for y in 0..dh{for x in 0..dw{
        let (r,g,b)=rgb(x,y);
        yp[y*ys as usize+x]=(((66*r+129*g+25*b+128)>>8)+16).clamp(0,255) as u8;
    }}
    for y in 0..dh/2{for x in 0..dw/2{
        let mut r=0;let mut g=0;let mut b=0;
        for dy in 0..2{for dx in 0..2{let (rr,gg,bb)=rgb(x*2+dx,y*2+dy);r+=rr;g+=gg;b+=bb;}}
        r/=4;g/=4;b/=4;
        up[y*us as usize+x]=(((-38*r-74*g+112*b+128)>>8)+128).clamp(0,255) as u8;
        vp[y*vs as usize+x]=(((112*r-94*g-18*b+128)>>8)+128).clamp(0,255) as u8;
    }}
    Some(output)
}
#[cfg(test)]
mod tests{
    #[test]fn rejects_short_camera_buffer(){assert!(super::rgb_to_i420(&[0;2],16,16,48,3,false,640,480).is_none());}
}
