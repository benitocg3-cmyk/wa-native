//! Native map-declared audio. The mixer is opened only while a zone sound is active.
use crate::{network,wam,world::World};
use eframe::egui;
use rodio::{Decoder,OutputStreamBuilder,Sink};
use std::{io::{Read,Cursor},sync::{Arc,atomic::{AtomicBool,AtomicU32,Ordering},mpsc},time::Duration};
use url::Url;
const LIMIT:u64=16*1024*1024;
#[derive(Clone,PartialEq)]
pub struct Spec{url:Url,gain:f32,looping:bool}
fn resolve(base:&str,link:&str,gain:f64,looping:bool)->Option<Spec>{
    if link.is_empty()||link.len()>2048{return None;}
    let base=network::validated_url(base).ok()?;
    let url=network::validated_url(base.join(link).ok()?.as_str()).ok()?;
    if base.scheme()=="https"&&url.scheme()!="https"{return None;}
    Some(Spec{url,gain:if gain.is_finite(){gain.clamp(0.,1.) as f32}else{1.},looping})
}
pub fn current(world:&World,scene:&wam::Scene,map:&str,x:f32,y:f32)->Option<Spec>{
    for area in scene.areas.iter().filter(|a|a.contains(x,y)&&scene.can_enter(a)).take(128){
        for p in area.properties.iter().take(64){
            if p.get("type").and_then(|v|v.as_str())==Some("playAudio"){
                if let Some(link)=p.get("audioLink").and_then(|v|v.as_str()){
                    if let Some(spec)=resolve(map,link,p.get("volume").and_then(|v|v.as_f64()).unwrap_or(1.),false){return Some(spec);}
                }
            }
        }
    }
    let p=world.legacy_properties(x,y);
    let looped=p.get("playAudioLoop").and_then(|v|v.as_str());
    let link=p.get("playAudio").and_then(|v|v.as_str()).or(looped)?;
    let looping=p.get("audioLoop").and_then(|v|v.as_bool()).unwrap_or(looped.is_some());
    resolve(map,link,p.get("audioVolume").and_then(|v|v.as_f64()).unwrap_or(1.),looping)
}
struct Worker{
    cancelled:Arc<AtomicBool>,finished:Arc<AtomicBool>,volume:Arc<AtomicU32>,
    status:mpsc::Receiver<String>,
}
impl Drop for Worker{fn drop(&mut self){self.cancelled.store(true,Ordering::Relaxed);}}
fn play(spec:Spec,volume:Arc<AtomicU32>,cancel:Arc<AtomicBool>,tx:mpsc::SyncSender<String>,ui:egui::Context)->Result<(),String>{
    let client=network::http_client()?;
    let response=client.get(spec.url).send().map_err(|_|"Audio de carte inaccessible.")?
        .error_for_status().map_err(|_|"Audio de carte inaccessible.")?;
    if response.content_length().is_some_and(|n|n>LIMIT){return Err("Audio de carte trop volumineux (16 Mio).".into());}
    let mut bytes=Vec::new();
    let mut input=response.take(LIMIT+1);
    let mut buffer=[0u8;32*1024];
    loop{
        if cancel.load(Ordering::Relaxed){return Ok(());}
        let n=input.read(&mut buffer).map_err(|_|"Lecture audio interrompue.")?;
        if n==0{break;}
        bytes.extend_from_slice(&buffer[..n]);
        if bytes.len() as u64>LIMIT{return Err("Audio de carte trop volumineux (16 Mio).".into());}
    }
    if cancel.load(Ordering::Relaxed){return Ok(());}
    let stream=OutputStreamBuilder::open_default_stream().map_err(|_|"Sortie audio indisponible.")?;
    let sink=Sink::connect_new(stream.mixer());
    sink.set_volume(spec.gain*f32::from_bits(volume.load(Ordering::Relaxed)));
    if spec.looping{
        sink.append(Decoder::new_looped(Cursor::new(bytes)).map_err(|_|"Format audio non reconnu.")?);
    }else{
        sink.append(Decoder::try_from(Cursor::new(bytes)).map_err(|_|"Format audio non reconnu.")?);
    }
    let _=tx.try_send("Audio de carte en cours".into());ui.request_repaint();
    while !cancel.load(Ordering::Relaxed)&&!sink.empty(){
        sink.set_volume(spec.gain*f32::from_bits(volume.load(Ordering::Relaxed)));
        std::thread::sleep(Duration::from_millis(75));
    }
    sink.stop();
    Ok(())
}
pub struct AudioUi{
    desired:Option<Spec>,active:Option<Spec>,worker:Option<Worker>,played:Option<Spec>,
    pub enabled:bool,pub volume:f32,status:String,
}
impl Default for AudioUi{
    fn default()->Self{Self{desired:None,active:None,worker:None,played:None,enabled:true,volume:1.,status:String::new()}}
}
impl AudioUi{
    pub fn clear(&mut self){
        self.desired=None;self.played=None;self.status.clear();
        if let Some(w)=&self.worker{w.cancelled.store(true,Ordering::Relaxed);}
    }
    pub fn update(&mut self,ctx:&egui::Context,spec:Option<Spec>){
        let wanted=if self.enabled{spec}else{None};
        if self.desired!=wanted{self.desired=wanted;self.played=None;self.status.clear();}
        if let Some(w)=&self.worker{
            w.volume.store(self.volume.clamp(0.,1.).to_bits(),Ordering::Relaxed);
            if self.desired!=self.active{w.cancelled.store(true,Ordering::Relaxed);}
            for message in w.status.try_iter(){if self.desired==self.active{self.status=message;}}
            if !w.finished.load(Ordering::Acquire){
                if self.desired!=self.active{ctx.request_repaint_after(Duration::from_millis(100));}
                return;
            }
        }
        if self.worker.take().is_some(){self.active=None;}
        let Some(spec)=self.desired.clone() else{return};
        if self.played.as_ref()==Some(&spec){return;}
        self.played=Some(spec.clone());self.active=Some(spec.clone());self.status="Chargement audio de la carte…".into();
        let cancelled=Arc::new(AtomicBool::new(false));let c=cancelled.clone();
        let finished=Arc::new(AtomicBool::new(false));let done=finished.clone();
        let volume=Arc::new(AtomicU32::new(self.volume.clamp(0.,1.).to_bits()));let v=volume.clone();
        let (tx,rx)=mpsc::sync_channel(4);let ui=ctx.clone();
        self.worker=Some(Worker{cancelled,finished,volume,status:rx});
        std::thread::spawn(move||{
            let result=play(spec,v,c,tx.clone(),ui.clone());
            let _=tx.try_send(result.err().unwrap_or_else(||"Audio de carte terminé".into()));
            done.store(true,Ordering::Release);ui.request_repaint();
        });
    }
    pub fn ui(&mut self,ui:&mut egui::Ui){
        ui.horizontal(|ui|{
            ui.checkbox(&mut self.enabled,"Sons de carte");
            if self.enabled{ui.add(egui::Slider::new(&mut self.volume,0.0..=1.0).text("Volume"));}
        });
        if !self.status.is_empty(){ui.small(&self.status);}
    }
}
#[cfg(test)]
mod tests{
    #[test]fn safe_audio_urls(){
        assert!(super::resolve("https://maps.example/map.json","sound.mp3",0.5,true).is_some());
        assert!(super::resolve("https://maps.example/map.json","file:///etc/passwd",1.,false).is_none());
        assert!(super::resolve("https://maps.example/map.json","http://localhost/sound.mp3",1.,false).is_none());
    }
}
