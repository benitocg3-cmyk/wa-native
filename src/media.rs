//! Native LiveKit media engine. No WebView and no device capture by default.
//! Remote frames are downsampled and overwritten, never queued unboundedly.
use crate::{capture,live,p2p,space,preferences::{Resolution,VideoSettings}};
use eframe::egui;
use futures_util::StreamExt;
use livekit::{prelude::*,track::VideoQuality,webrtc::{
    video_frame::{I420Buffer,VideoRotation,native::VideoFrameBufferExt},
    video_source::RtcVideoSource,video_stream::native::NativeVideoStream,
}};
use std::{collections::{BTreeMap,BTreeSet},sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};
use tokio::task::JoinHandle;

#[derive(Clone,Copy,Default,PartialEq,Eq)]
pub struct State{pub mic:bool,pub camera:bool,pub screen:bool}
pub(crate) struct Frame{pub(crate) size:[usize;2],pub(crate) rgb:Vec<u8>,pub(crate) name:String,pub(crate) owner:Option<String>,pub(crate) screen_target:Option<String>}
// A tombstone shares the same bounded mailbox as frames, so removal cannot be
// lost even if the notification channel is full or a new share arrives quickly.
pub(crate) type Frames=Arc<Mutex<BTreeMap<String,Option<Frame>>>>;
pub(crate) fn clear_frame(frames:&Frames,id:&str,ctx:&egui::Context){
    if let Ok(mut map)=frames.lock(){map.insert(id.to_owned(),None);}
    ctx.request_repaint();
}
#[derive(Clone)]
pub(crate) struct VideoMeta{pub(crate) name:String,pub(crate) owner:Option<String>,pub(crate) screen_target:Option<String>}
pub(crate) struct VideoTask{task:JoinHandle<()>,valid:Arc<AtomicBool>,muted:Arc<AtomicBool>}
impl VideoTask{
    pub(crate) fn start(track:livekit::webrtc::video_track::RtcVideoTrack,id:String,meta:VideoMeta,frames:Frames,focus:Focus,ctx:egui::Context,initially_muted:bool)->Self{
        let valid=Arc::new(AtomicBool::new(true));let alive=valid.clone();
        let muted=Arc::new(AtomicBool::new(initially_muted));let paused=muted.clone();
        let task=tokio::spawn(async move{
            let mut stream=NativeVideoStream::new(track);
            let mut last=Instant::now()-Duration::from_secs(1);
            while let Some(frame)=stream.next().await{
                if !alive.load(Ordering::Acquire){break;}
                if paused.load(Ordering::Acquire)||last.elapsed()<Duration::from_millis(83){continue;}
                let Some(resolution)=receive_request(&focus,&id,meta.owner.as_deref(),meta.screen_target.is_some())else{continue;};
                let owned;
                let buffer=if let Some(b)=frame.buffer.as_i420(){b}else{owned=frame.buffer.to_i420();&owned};
                if let Some((size,rgb))=render_frame_at(buffer,frame.rotation,resolution){
                    if let Ok(mut map)=frames.lock(){
                        // Check under the same lock as the writer of the tombstone.
                        if alive.load(Ordering::Acquire)&&!paused.load(Ordering::Acquire){
                            map.insert(id.clone(),Some(Frame{size,rgb,name:meta.name.clone(),owner:meta.owner.clone(),screen_target:meta.screen_target.clone()}));
                        }
                    }
                    ctx.request_repaint();last=Instant::now();
                }
            }
            if let Ok(mut map)=frames.lock(){if alive.load(Ordering::Acquire){map.insert(id,None);}}
            ctx.request_repaint();
        });
        Self{task,valid,muted}
    }
    pub(crate) fn is_finished(&self)->bool{self.task.is_finished()}
    pub(crate) fn mute(&self,on:bool){self.muted.store(on,Ordering::Release);}
}
impl Drop for VideoTask{fn drop(&mut self){self.valid.store(false,Ordering::Release);self.task.abort();}}
// A slot exists before its first frame. Match both the Space id and account
// UUID, so an off-screen publication is not permanently skipped just because
// a texture does not exist yet. Unknown identities fail open until discovered.
#[derive(Clone,Default,PartialEq,Eq)]
struct Visibility{known:BTreeSet<(String,bool)>,shown:BTreeSet<(String,bool)>,ids:BTreeSet<String>}
impl Visibility{
    fn wants(&self,id:&str,owner:Option<&str>,screen:bool)->bool{
        if self.ids.contains(id){return true;}
        if id.starts_with("local-"){return false;}
        owner.is_none_or(|owner|{let key=(owner.to_owned(),screen);!self.known.contains(&key)||self.shown.contains(&key)})
    }
}
#[derive(Clone,Default,PartialEq,Eq)]
pub(crate) struct VideoPolicy{selected:Option<String>,exclusive:bool,minimized:bool,visible:Option<Visibility>,thumbnail:Option<Resolution>,pub(crate) quality:VideoSettings}
impl VideoPolicy{
    fn displayed(&self,id:&str,owner:Option<&str>,screen:bool)->bool{
        !self.minimized&&(self.selected.as_deref()==Some(id)||!self.exclusive&&self.visible.as_ref().is_none_or(|v|v.wants(id,owner,screen)))
    }
    fn receive(&self,id:&str,screen:bool)->Resolution{
        let cap=if screen{self.quality.receive_screen}else{self.quality.receive_camera};
        if self.selected.as_deref()==Some(id){return cap;}
        let thumb=self.thumbnail.unwrap_or(Resolution::P360);
        if thumb.dimensions().1>cap.dimensions().1{cap}else{thumb}
    }
    fn layer(&self,id:&str,screen:bool)->VideoQuality{
        match self.receive(id,screen){Resolution::P360=>VideoQuality::Low,Resolution::P480|Resolution::P720=>VideoQuality::Medium,_=>VideoQuality::High}
    }
}
pub(crate) type Focus=Arc<Mutex<VideoPolicy>>;
pub(crate) fn receive_request(focus:&Focus,id:&str,owner:Option<&str>,screen:bool)->Option<Resolution>{focus.lock().map(|p|p.displayed(id,owner,screen).then(||p.receive(id,screen))).unwrap_or(Some(Resolution::P360))}
pub(crate) fn preview_visible(focus:&Focus,id:&str)->bool{focus.lock().map(|p|p.displayed(id,None,id=="local-screen")).unwrap_or(true)}
pub(crate) fn preview_resolution(focus:&Focus,id:&str,screen:bool)->Resolution{
    focus.lock().map(|p|if p.selected.as_deref()==Some(id){if screen{p.quality.send_screen}else{p.quality.send_camera}}else{p.thumbnail.unwrap_or(Resolution::P360)}).unwrap_or(Resolution::P360)
}
pub(crate) fn quality(focus:&Focus)->VideoSettings{focus.lock().map(|p|p.quality).unwrap_or_default()}

pub(crate) enum Command{Peer(p2p::Instruction),Mic(bool),Camera(Option<u32>),Screen(Option<Option<capture::SourceInfo>>),Scan(bool),Input(usize),Output(usize)}
pub(crate) enum Update{Ended,Restart{user:String,connection:Option<String>},Signal{receiver:String,signal:space::WebRtcSignal,screen:bool},Ready(Vec<String>,Vec<String>),State(State),MicPublished(String),Error(String),Sources(Vec<capture::SourceInfo>)}
struct Worker{
    send:tokio::sync::mpsc::Sender<Command>,
    recv:tokio::sync::mpsc::Receiver<Update>,
    stop:tokio::sync::watch::Sender<bool>,
    frames:Frames,
    focus:Focus,
    done:Arc<AtomicBool>,
}
impl Drop for Worker{fn drop(&mut self){self.stop.send_replace(true);}}
impl Worker{
    fn start(invitation:space::LiveKitInvitation,ctx:egui::Context,quality:VideoSettings)->Self{
        let (send,commands)=tokio::sync::mpsc::channel(24);
        let (tx,recv)=tokio::sync::mpsc::channel(64);
        let (stop,cancel)=tokio::sync::watch::channel(false);
        let frames=Frames::default();let output=frames.clone();let focus=Arc::new(Mutex::new(VideoPolicy{quality,..Default::default()}));let selected=focus.clone();let done=Arc::new(AtomicBool::new(false));let finished=done.clone();
        std::thread::spawn(move||{
            let result=tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()
                .map_err(|_|"Runtime média indisponible.".to_owned())
                .and_then(|rt|rt.block_on(run(invitation,commands,cancel,output,selected,tx.clone(),ctx.clone())));
            if let Err(error)=result{emit(&tx,&ctx,Update::Error(error));}
            emit(&tx,&ctx,Update::State(State::default()));
            emit(&tx,&ctx,Update::Ended);finished.store(true,Ordering::Release);ctx.request_repaint();
        });
        Self{send,recv,stop,frames,focus,done}
    }
    fn start_p2p(ice:space::IceServers,ctx:egui::Context,quality:VideoSettings)->Self{
        let (send,commands)=tokio::sync::mpsc::channel(160);
        let (tx,recv)=tokio::sync::mpsc::channel(256);
        let (stop,cancel)=tokio::sync::watch::channel(false);
        let frames=Frames::default();let output=frames.clone();let focus=Arc::new(Mutex::new(VideoPolicy{quality,..Default::default()}));let selected=focus.clone();let done=Arc::new(AtomicBool::new(false));let finished=done.clone();
        std::thread::spawn(move||{
            let result=tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()
                .map_err(|_|"Runtime média indisponible.".to_owned())
                .and_then(|rt|rt.block_on(p2p::run(ice,commands,cancel,output,selected,tx.clone(),ctx.clone())));
            if let Err(error)=result{emit(&tx,&ctx,Update::Error(error));}
            emit(&tx,&ctx,Update::State(State::default()));
            emit(&tx,&ctx,Update::Ended);finished.store(true,Ordering::Release);ctx.request_repaint();
        });
        Self{send,recv,stop,frames,focus,done}
    }
}
pub(crate) fn emit(tx:&tokio::sync::mpsc::Sender<Update>,ctx:&egui::Context,msg:Update){
    if tx.try_send(msg).is_ok(){ctx.request_repaint();}
}
fn validated_server(value:&str)->Result<String,String>{
    let url=url::Url::parse(value).map_err(|_|"Serveur média invalide.")?;
    if !url.username().is_empty()||url.password().is_some()||url.fragment().is_some()||url.query().is_some(){return Err("Serveur média invalide.".into());}
    let mut check=url.clone();
    match url.scheme(){"wss"=>{let _=check.set_scheme("https");},"ws"=>{let _=check.set_scheme("http");},"https"|"http"=>{},_=>return Err("Protocole média invalide.".into())}
    crate::network::validated_url(check.as_str())?;
    Ok(url.to_string())
}
struct VideoPublication{track:LocalVideoTrack,capture:capture::Capture}
async fn publish_video(room:&Room,kind:capture::Kind,screen:bool,preview:Option<(Frames,Focus,egui::Context)>)->Result<VideoPublication,String>{
    let resolution=kind.resolution();
    let capture=capture::Capture::start_preview(kind,preview).await?;
    let track=LocalVideoTrack::create_video_track(if screen{"screen"}else{"camera"},RtcVideoSource::Native(capture.source.clone()));
    let mut options=TrackPublishOptions::default();
    options.source=if screen{TrackSource::Screenshare}else{TrackSource::Camera};
    options.simulcast=false;
    options.video_encoding=Some(::livekit::options::VideoEncoding{max_bitrate:resolution.bitrate(),max_framerate:if screen{10.}else{15.}});
    room.local_participant().publish_track(LocalTrack::Video(track.clone()),options).await
        .map_err(|_|"Publication vidéo refusée.")?;
    Ok(VideoPublication{track,capture})
}
async fn stop_video(room:&Room,publication:&mut Option<VideoPublication>,frames:&Frames,ctx:&egui::Context,id:&str){
    // Immediately release the capture and remove the preview. The server
    // unpublish can take longer and must not keep the device or last image alive.
    let sid=publication.take().map(|video|{
        video.track.mute();let sid=video.track.sid();drop(video.capture);sid
    });
    clear_frame(frames,id,ctx);
    if let Some(sid)=sid{let _=tokio::time::timeout(Duration::from_secs(3),room.local_participant().unpublish_track(&sid)).await;}
}
// Keep every server announcement, including those outside the visible grid.
// A publication not yet subscribed is eligible whenever the user scrolls to it.
// The generous metadata bound matches the 512-user Space roster; it does not
// impose a four-video decoder limit on normal calls.
const MAX_LIVE_PUBLICATIONS:usize=2048;
struct LiveSubscription{
    publication:RemoteTrackPublication,meta:VideoMeta,requested:Option<Instant>,enabled:Option<bool>,layer:Option<VideoQuality>,hidden_since:Option<Instant>,
}
fn register_live(entries:&mut BTreeMap<String,LiveSubscription>,publication:RemoteTrackPublication,owner:String,name:String,tx:&tokio::sync::mpsc::Sender<Update>,ctx:&egui::Context){
    let key=publication.sid().to_string();
    if let Some(entry)=entries.get_mut(&key){entry.publication=publication;return;}
    if entries.len()>=MAX_LIVE_PUBLICATIONS{emit(tx,ctx,Update::Error("Trop de pistes média annoncées par le serveur.".into()));return;}
    let screen=publication.source()==TrackSource::Screenshare;
    let meta=VideoMeta{name,owner:Some(owner.clone()),screen_target:screen.then_some(owner)};
    entries.insert(key,LiveSubscription{publication,meta,requested:None,enabled:None,layer:None,hidden_since:None});
}
fn reconcile_live(entries:&mut BTreeMap<String,LiveSubscription>,remote:&mut BTreeMap<String,VideoTask>,policy:&VideoPolicy,frames:&Frames,focus:&Focus,ctx:&egui::Context){
    for (id,entry) in entries{
        let p=&entry.publication;let video=p.kind()==TrackKind::Video;let screen=entry.meta.screen_target.is_some();
        let wanted=!video||policy.displayed(id,entry.meta.owner.as_deref(),screen);
        if wanted{entry.hidden_since=None;}else{entry.hidden_since.get_or_insert_with(Instant::now);}
        if !p.is_subscribed(){
            // Retry failed subscriptions without losing their server metadata.
            if wanted&&entry.requested.is_none_or(|t|t.elapsed()>=Duration::from_secs(5)){
                if video{p.set_video_quality(policy.layer(id,screen));}
                p.set_subscribed(true);entry.requested=Some(Instant::now());entry.enabled=None;entry.layer=None;
            }
            continue;
        }
        if !video{continue;}
        let layer=policy.layer(id,screen);
        if entry.layer!=Some(layer){p.set_video_quality(layer);entry.layer=Some(layer);}
        if entry.enabled!=Some(wanted){p.set_enabled(wanted);entry.enabled=Some(wanted);}
        if !wanted{
            remote.remove(id);
            // Short scrolls retain the subscription; long-hidden tracks release
            // their native decoder/network resources completely.
            if entry.hidden_since.is_some_and(|t|t.elapsed()>=Duration::from_secs(8)){
                p.set_subscribed(false);entry.requested=None;entry.enabled=None;entry.layer=None;
            }
            continue;
        }
        if p.is_muted(){if remote.remove(id).is_some(){clear_frame(frames,id,ctx);}continue;}
        if remote.get(id).is_none_or(VideoTask::is_finished){
            if let Some(RemoteTrack::Video(track))=p.track(){remote.insert(id.clone(),VideoTask::start(track.rtc_track(),id.clone(),entry.meta.clone(),frames.clone(),focus.clone(),ctx.clone(),false));}
        }
    }
}
async fn run(invitation:space::LiveKitInvitation,mut commands:tokio::sync::mpsc::Receiver<Command>,
    mut cancel:tokio::sync::watch::Receiver<bool>,frames:Frames,focus:Focus,tx:tokio::sync::mpsc::Sender<Update>,ctx:egui::Context)->Result<(),String>{
    let url=validated_server(&invitation.server_url)?;
    if invitation.token.is_empty() || invitation.token.len()>16384{return Err("Invitation média invalide.".into());}
    let audio=PlatformAudio::new().map_err(|_|"Périphériques audio indisponibles.")?;
    let _=audio.stop_recording();
    let _=audio.configure_audio_processing(AudioProcessingOptions{echo_cancellation:true,noise_suppression:true,auto_gain_control:true,prefer_hardware_processing:false});
    let inputs=audio.recording_devices().map(|d|d.name).collect();
    let outputs=audio.playout_devices().map(|d|d.name).collect();
    let mut options=RoomOptions::default();
    options.auto_subscribe=false;options.dynacast=true;options.join_retries=1;
    let connected=tokio::select!{
        _=cancel.changed()=>return Ok(()),
        result=tokio::time::timeout(Duration::from_secs(25),Room::connect(&url,&invitation.token,options))=>result,
    };
    let (room,mut events)=connected.map_err(|_|"Connexion média expirée.")?.map_err(|_|"Connexion média refusée.")?;
    emit(&tx,&ctx,Update::Ready(inputs,outputs));
    let mut state=State::default();
    let mut mic:Option<LocalAudioTrack>=None;
    let mut camera:Option<VideoPublication>=None;
    let mut screen:Option<VideoPublication>=None;
    let mut remote=BTreeMap::<String,VideoTask>::new();
    let mut subscriptions=BTreeMap::<String,LiveSubscription>::new();
    let mut selected=VideoPolicy::default();
    let mut tick=tokio::time::interval(Duration::from_millis(500));
    loop{
        tokio::select!{
            _=cancel.changed()=>break,
            _=tick.tick()=>{
                let wanted=focus.lock().map(|p|p.clone()).unwrap_or_default();
                reconcile_live(&mut subscriptions,&mut remote,&wanted,&frames,&focus,&ctx);
                selected=wanted;
                if camera.as_ref().is_some_and(|p|!p.capture.alive.load(std::sync::atomic::Ordering::Acquire)){
                    state.camera=false;emit(&tx,&ctx,Update::State(state));stop_video(&room,&mut camera,&frames,&ctx,"local-camera").await;
                }
                if screen.as_ref().is_some_and(|p|!p.capture.alive.load(std::sync::atomic::Ordering::Acquire)){
                    state.screen=false;emit(&tx,&ctx,Update::State(state));stop_video(&room,&mut screen,&frames,&ctx,"local-screen").await;
                }
            }
            command=commands.recv()=>{
                let Some(command)=command else{break;};
                match command{
                    Command::Mic(true) if mic.is_none()=>{
                        let track=LocalAudioTrack::create_audio_track("microphone",audio.rtc_source());
                        let mut options=TrackPublishOptions::default();options.source=TrackSource::Microphone;
                        let participant=room.local_participant();
                        let result=tokio::select!{
                            _=cancel.changed()=>{track.mute();let _=audio.stop_recording();break;}
                            result=participant.publish_track(LocalTrack::Audio(track.clone()),options)=>result,
                        };
                        match result{
                            Ok(publication)=>{state.mic=true;mic=Some(track);emit(&tx,&ctx,Update::MicPublished(publication.sid().to_string()));}
                            Err(_)=>{track.mute();let _=audio.stop_recording();emit(&tx,&ctx,Update::Error("Microphone refusé.".into()));}
                        }
                    }
                    Command::Mic(false)=>{
                        if let Some(track)=mic.take(){track.mute();let _=audio.stop_recording();let _=tokio::time::timeout(Duration::from_secs(3),room.local_participant().unpublish_track(&track.sid())).await;}
                        state.mic=false;
                    }
                    Command::Camera(Some(index)) if camera.is_none()=>{
                        let result=tokio::select!{_=cancel.changed()=>break,result=publish_video(&room,capture::Kind::Camera(index,quality(&focus).send_camera),false,Some((frames.clone(),focus.clone(),ctx.clone())))=>result};
                        match result{
                            Ok(p)=>{camera=Some(p);state.camera=true;}
                            Err(e)=>emit(&tx,&ctx,Update::Error(e)),
                        }
                    }
                    Command::Camera(None)=>{state.camera=false;emit(&tx,&ctx,Update::State(state));stop_video(&room,&mut camera,&frames,&ctx,"local-camera").await;}
                    Command::Screen(Some(selection)) if screen.is_none()=>{
                        let result=tokio::select!{_=cancel.changed()=>break,result=publish_video(&room,capture::Kind::Screen(selection,quality(&focus).send_screen),true,Some((frames.clone(),focus.clone(),ctx.clone())))=>result};
                        match result{
                            Ok(p)=>{screen=Some(p);state.screen=true;}
                            Err(e)=>emit(&tx,&ctx,Update::Error(e)),
                        }
                    }
                    Command::Screen(None)=>{state.screen=false;emit(&tx,&ctx,Update::State(state));stop_video(&room,&mut screen,&frames,&ctx,"local-screen").await;}
                    Command::Scan(window)=>{let list=tokio::task::spawn_blocking(move||capture::screen_sources(window)).await.unwrap_or_default();emit(&tx,&ctx,Update::Sources(list));}
                    Command::Input(index)=>if audio.switch_recording_device_by_index(index).is_err(){emit(&tx,&ctx,Update::Error("Microphone indisponible.".into()));},
                    Command::Output(index)=>if audio.switch_playout_device_by_index(index).is_err(){emit(&tx,&ctx,Update::Error("Sortie audio indisponible.".into()));},
                    _=>{}
                }
                emit(&tx,&ctx,Update::State(state));
            }
            event=events.recv()=>{
                let Some(event)=event else{break;};
                match event{
                    RoomEvent::Connected{participants_with_tracks}=>{
                        for (participant,tracks) in participants_with_tracks{for publication in tracks{register_live(&mut subscriptions,publication,participant.identity().to_string(),participant.name(),&tx,&ctx);}}
                    }
                    RoomEvent::TrackPublished{publication,participant}=>register_live(&mut subscriptions,publication,participant.identity().to_string(),participant.name(),&tx,&ctx),
                    RoomEvent::TrackSubscribed{publication,participant,..}=>{
                        let key=publication.sid().to_string();
                        register_live(&mut subscriptions,publication,participant.identity().to_string(),participant.name(),&tx,&ctx);
                        if let Some(entry)=subscriptions.get_mut(&key){entry.enabled=None;entry.layer=None;}
                        if remote.remove(&key).is_some(){clear_frame(&frames,&key,&ctx);}
                        reconcile_live(&mut subscriptions,&mut remote,&selected,&frames,&focus,&ctx);
                    }
                    RoomEvent::TrackMuted{publication,..}=>{
                        let key=publication.sid().to_string();
                        if publication.kind()==TrackKind::Video{remote.remove(&key);clear_frame(&frames,&key,&ctx);}
                    }
                    RoomEvent::TrackUnmuted{..}=>{}, // the periodic reconciliation resumes the current track
                    RoomEvent::TrackUnsubscribed{publication,..}=>{
                        let key=publication.sid().to_string();
                        let hidden=subscriptions.get_mut(&key).is_some_and(|entry|{entry.requested=None;entry.enabled=None;entry.layer=None;entry.hidden_since.is_some()});
                        remote.remove(&key);if !hidden{clear_frame(&frames,&key,&ctx);}
                    }
                    RoomEvent::TrackUnpublished{publication,..}=>{
                        let key=publication.sid().to_string();
                        subscriptions.remove(&key);remote.remove(&key);clear_frame(&frames,&key,&ctx);
                    }
                    RoomEvent::ParticipantDisconnected(participant)=>{
                        let owner=participant.identity().to_string();
                        let gone=subscriptions.iter().filter(|(_,entry)|entry.meta.owner.as_deref()==Some(owner.as_str())).map(|(id,_)|id.clone()).collect::<Vec<_>>();
                        for key in gone{subscriptions.remove(&key);remote.remove(&key);clear_frame(&frames,&key,&ctx);}
                    }
                    RoomEvent::LocalTrackRepublished{track:LocalTrack::Audio(_),publication,..}=>emit(&tx,&ctx,Update::MicPublished(publication.sid().to_string())),
                    RoomEvent::Disconnected{..}=>break,
                    _=>{}
                }
            }
        }
        if *cancel.borrow(){break;}
    }
    if let Some(track)=mic.take(){track.mute();let _=audio.stop_recording();let _=tokio::time::timeout(Duration::from_secs(3),room.local_participant().unpublish_track(&track.sid())).await;}
    stop_video(&room,&mut camera,&frames,&ctx,"local-camera").await;stop_video(&room,&mut screen,&frames,&ctx,"local-screen").await;
    drop(remote);
    let _=tokio::time::timeout(Duration::from_secs(4),room.close()).await;
    Ok(())
}
pub(crate) fn render_frame_at(buffer:&I420Buffer,rotation:VideoRotation,resolution:Resolution)->Option<([usize;2],Vec<u8>)>{
    use livekit::webrtc::video_frame::VideoBuffer;
    let (w,h)=(buffer.width() as usize,buffer.height() as usize);
    if w==0 || h==0 || w>8192 || h>8192{return None;}
    let (max_w,max_h)=resolution.dimensions();
    let portrait=matches!(rotation,VideoRotation::VideoRotation90|VideoRotation::VideoRotation270);
    let (max_w,max_h)=if portrait{(max_h,max_w)}else{(max_w,max_h)};
    let factor=(max_w as f64/w as f64).min(max_h as f64/h as f64).min(1.);
    let (dw,dh)=(((w as f64*factor) as usize).max(1),((h as f64*factor) as usize).max(1));
    let rotated=matches!(rotation,VideoRotation::VideoRotation90|VideoRotation::VideoRotation270);
    let (ow,oh)=if rotated{(dh,dw)}else{(dw,dh)};
    let (y,u,v)=buffer.data();let (sy,su,sv)=buffer.strides();
    let mut rgb=vec![0;ow*oh*3];
    for dy in 0..dh{for dx in 0..dw{
        let px=dx*w/dw;let py=dy*h/dh;
        let c=*y.get(py*sy as usize+px)? as i32-16;
        let d=*u.get((py/2)*su as usize+px/2)? as i32-128;
        let e=*v.get((py/2)*sv as usize+px/2)? as i32-128;
        let (x2,y2)=match rotation{VideoRotation::VideoRotation90=>(dh-1-dy,dx),VideoRotation::VideoRotation180=>(dw-1-dx,dh-1-dy),VideoRotation::VideoRotation270=>(dy,dw-1-dx),_=>(dx,dy)};
        let index=(y2*ow+x2)*3;
        rgb[index]=((298*c+409*e+128)>>8).clamp(0,255) as u8;
        rgb[index+1]=((298*c-100*d-208*e+128)>>8).clamp(0,255) as u8;
        rgb[index+2]=((298*c+516*d+128)>>8).clamp(0,255) as u8;
    }}
    Some(([ow,oh],rgb))
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Transport{None,Direct,LiveKit}
impl Transport{fn parse(value:&str)->Option<Self>{match value{"NONE"=>Some(Self::None),"WEBRTC"=>Some(Self::Direct),"LIVEKIT"=>Some(Self::LiveKit),_=>None}}}
#[derive(Default)]
pub struct MediaUi{
    invitations:BTreeMap<String,space::LiveKitInvitation>,
    peers:BTreeMap<String,Vec<p2p::Instruction>>,
    ice:Option<space::IceServers>,
    direct:bool,
    desired:BTreeMap<String,Transport>,
    consent:Option<String>,
    auto_listen:bool,
    auto_bubbles:bool,
    ice_failed:bool,
    retry_at:Option<Instant>,retry_count:u8,
    declined:BTreeSet<String>,
    closing:bool,
    restore:Option<State>,
    blocked:BTreeMap<String,BTreeSet<String>>,
    known:BTreeMap<String,BTreeMap<String,String>>,
    active:Option<String>,
    worker:Option<Worker>,
    state:State,
    reported:State,
    ready:bool,
    status:String,
    inputs:Vec<String>,outputs:Vec<String>,input:usize,output:usize,camera_index:u32,
    preferred_input:Option<String>,preferred_output:Option<String>,
    quality:VideoSettings,
    sources:Vec<capture::SourceInfo>,
    textures:BTreeMap<String,(String,egui::TextureHandle,Option<String>,Option<String>)>,
    focused_screen:Option<String>,
    remote_screens:BTreeSet<String>,
    stopped_screens:BTreeSet<String>,
    enlarged:bool,
    panel_size:[u32;2],
    publish_permissions:Option<(bool,bool,bool)>,
    last_permission_enforce:Option<Instant>,
}
impl MediaUi{
    pub fn private(&mut self,event:space::PrivateIn,ctx:&egui::Context){
        let room=event.name;
        let sender=event.sender;
        match event.event.and_then(|e|e.kind){
            Some(space::PrivateKind::LiveKit(invite))=>{
                if self.invitations.len()<8 || self.invitations.contains_key(&room){self.invitations.insert(room.clone(),invite);self.desired.entry(room).or_insert(Transport::LiveKit);}
            }
            Some(space::PrivateKind::LiveKitDisconnect(_))=>{
                self.invitations.remove(&room);
                if !self.direct&&self.active.as_ref()==Some(&room){
                    if self.desired.get(&room)==Some(&Transport::Direct){self.begin_close(true);}
                    else{self.consent=None;self.begin_close(false);}
                }
            },
            Some(space::PrivateKind::Strategy(strategy)|space::PrivateKind::Switch(strategy))=>{
                if let Some(target)=Transport::parse(&strategy.strategy){self.switch(&room,target);}
            }
            // Finalize names the old transport. It must not be interpreted as a new request.
            Some(space::PrivateKind::Finalize(_))=>{}
            Some(space::PrivateKind::Kick(_))=>self.leave(&room),
            Some(space::PrivateKind::Block(_))=>{
                if let Some(user)=sender{
                    let ids=self.blocked.entry(room.clone()).or_default();
                    if ids.len()<256{ids.insert(user.id.clone());}
                    // For a direct peer, refuse both sending and receiving. For LiveKit stop
                    // the session rather than continue publication to an unknown subscriber.
                    if self.active.as_ref()==Some(&room)&&!self.direct{self.consent=None;self.begin_close(false);}
                    else{self.peer_event(room,p2p::Instruction::Disconnect(user.id));}
                }
            }
            Some(space::PrivateKind::Unblock(_))=>{
                if let Some(user)=sender{if let Some(ids)=self.blocked.get_mut(&room){ids.remove(&user.id);}}
            }
            Some(space::PrivateKind::WebRtcStart(start))=>{
                let name=sender.as_ref().map(|u|u.name.clone()).unwrap_or_default();
                let user=sender.map(|u|u.id).filter(|id|!id.is_empty()).unwrap_or(start.user_id);
                if self.blocked.get(&room).is_some_and(|ids|ids.contains(&user)){return;}
                self.desired.entry(room.clone()).or_insert(Transport::Direct);
                if self.known.len()<8||self.known.contains_key(&room){
                    let peers=self.known.entry(room.clone()).or_default();
                    if peers.len()<crate::p2p::MAX_PEERS||peers.contains_key(&user){peers.insert(user.clone(),start.connection_id.clone());}
                }
                self.peer_event(room,p2p::Instruction::Start{user,name,connection:start.connection_id,initiator:start.initiator});
            }
            Some(space::PrivateKind::WebRtcSignal(signal))=>{if let Some(user)=sender{self.peer_event(room,p2p::Instruction::Signal{user:user.id,signal,screen:false});}}
            Some(space::PrivateKind::ScreenSignal(signal))=>{if let Some(user)=sender{self.peer_event(room,p2p::Instruction::Signal{user:user.id,signal,screen:true});}}
            Some(space::PrivateKind::WebRtcDisconnect(disconnect))=>{
                let user=sender.map(|u|u.id).filter(|id|!id.is_empty()).unwrap_or(disconnect.user_id);
                if let Some(peers)=self.known.get_mut(&room){peers.remove(&user);}
                self.peer_event(room,p2p::Instruction::Disconnect(user));
            }
            Some(space::PrivateKind::MuteAudio(_))=>self.mute(&room,true),
            Some(space::PrivateKind::MuteVideo(_))=>self.mute(&room,false),
            _=>{}
        }
        ctx.request_repaint();
    }
    fn mute(&mut self,room:&str,audio:bool){
        if self.active.as_deref()!=Some(room)&&self.consent.as_deref()!=Some(room){return;}
        if let Some(state)=&mut self.restore{if audio{state.mic=false;}else{state.camera=false;}}
        if audio{self.command(Command::Mic(false));}else{self.command(Command::Camera(None));}
    }
    pub fn public(&mut self,event:&space::PublicIn){
        match event.event.as_ref().and_then(|e|e.kind.as_ref()){
            Some(space::PublicKind::MuteEveryoneAudio(_))=>self.mute(&event.name,true),
            Some(space::PublicKind::MuteEveryoneVideo(_))=>self.mute(&event.name,false),
            _=>{}
        }
    }
    fn switch(&mut self,room:&str,target:Transport){
        if self.desired.len()>=24&&!self.desired.contains_key(room){return;}
        self.desired.insert(room.to_owned(),target);
        if self.active.as_deref()==Some(room){
            let actual=if self.direct{Transport::Direct}else{Transport::LiveKit};
            if actual!=target{
                if actual==Transport::Direct{self.peers.remove(room);self.known.remove(room);}
                if actual==Transport::LiveKit{self.invitations.remove(room);}
                if target==Transport::None{self.consent=None;self.begin_close(false);}
                else{self.begin_close(true);}
            }
        }
        if target==Transport::None{self.invitations.remove(room);self.peers.remove(room);self.known.remove(room);if self.consent.as_deref()==Some(room){self.consent=None;self.restore=None;}}
    }
    fn begin_close(&mut self,restore:bool){
        if !restore{self.restore=None;}else if self.restore.is_none(){self.restore=Some(self.state);}
        if let Some(worker)=&self.worker{worker.stop.send_replace(true);self.closing=true;self.ready=false;self.textures.clear();self.status=if restore{"Changement de transport…"}else{"Fin de la conversation…"}.into();}
    }
    fn available(&self,room:&str)->Option<Transport>{
        match self.desired.get(room).copied(){
            Some(Transport::None)=>None,
            Some(Transport::LiveKit)=>(self.invitations.contains_key(room)&&self.blocked.get(room).is_none_or(|ids|ids.is_empty())).then_some(Transport::LiveKit),
            Some(Transport::Direct)=> (self.ice.is_some()&&self.known.get(room).is_some_and(|x|!x.is_empty())).then_some(Transport::Direct),
            None=>None,
        }
    }
    fn activate(&mut self,room:String,ctx:&egui::Context,session:&live::Session){
        if self.worker.is_some()||self.consent.as_ref()!=Some(&room){return;}
        match self.available(&room){
            Some(Transport::LiveKit)=>{
                let Some(invitation)=self.invitations.get(&room).cloned()else{return};
                self.active=Some(room);self.direct=false;self.worker=Some(Worker::start(invitation,ctx.clone(),self.quality));self.status="Connexion média…".into();
            }
            Some(Transport::Direct)=>{
                let Some(ice)=self.ice.clone()else{return};
                self.active=Some(room.clone());self.direct=true;self.worker=Some(Worker::start_p2p(ice,ctx.clone(),self.quality));
                let pending=self.peers.remove(&room).unwrap_or_default();
                let initial=pending.iter().filter_map(|e|if let p2p::Instruction::Start{user,..}=e{Some(user.clone())}else{None}).collect::<Vec<_>>();
                for event in pending{self.command(Command::Peer(event));}
                if let Some(known)=self.known.get(&room){
                    for (user,connection) in known{if !initial.contains(user)&&!self.blocked.get(&room).is_some_and(|ids|ids.contains(user)){let _=session.command(live::Command::MediaRestart{room:room.clone(),user:Some(user.clone()),connection:Some(connection.clone())});}}
                }
                self.status="Connexion WebRTC directe…".into();
            }
            _=>{}
        }
    }
    pub fn ice(&mut self,ice:space::IceServers){self.ice=Some(ice);self.ice_failed=false;}
    pub fn ice_failed(&mut self){self.ice_failed=true;self.status="Configuration WebRTC indisponible. Réessaie depuis le bouton d’écoute.".into();}
    pub fn request_bubble(&mut self,rooms:&BTreeMap<String,space::Conversation>){
        if self.worker.is_some(){return;}
        let mut bubbles=rooms.iter().filter(|(_,r)|r.bubble&&!r.users.is_empty());
        if let Some((room,_))=bubbles.next(){if bubbles.next().is_none(){
            self.declined.remove(room);self.retry_at=None;self.retry_count=0;self.consent=Some(room.clone());self.restore=None;
        }}
    }
    pub fn preferred_output(&self)->Option<&str>{self.preferred_output.as_deref()}
    fn auto_target(&self,rooms:&BTreeMap<String,space::Conversation>,status:i32)->Option<String>{
        // Respect the server's availability state, particularly Busy (manual consent),
        // DND and silent zones. Other spaces retain their existing opt-in setting.
        let mut options=self.desired.keys().filter(|r|!self.declined.contains(*r)&&self.available(r).is_some()&&rooms.contains_key(*r))
            .filter(|r|rooms.get(*r).is_some_and(|room|if room.bubble{self.auto_bubbles&&matches!(status,1|14)}else{self.auto_listen}));
        let only=options.next()?.clone();
        if options.next().is_none(){Some(only)}else{None}
    }
    fn peer_event(&mut self,room:String,event:p2p::Instruction){
        if !matches!(&event,p2p::Instruction::Disconnect(_))&&self.blocked.get(&room).is_some_and(|ids|ids.contains(event.user())){return;}
        if self.direct && self.active.as_ref()==Some(&room)&&!self.closing{self.command(Command::Peer(event));return;}
        if self.peers.len()>=8 && !self.peers.contains_key(&room){return;}
        let queue=self.peers.entry(room).or_default();
        if let p2p::Instruction::Disconnect(user)=&event{queue.retain(|e|e.user()!=user);}
        else if queue.len()<512{queue.push(event);}
    }
    pub fn leave(&mut self,room:&str){
        self.declined.remove(room);
        if self.consent.as_deref()==Some(room)||self.active.as_deref()==Some(room){self.retry_at=None;self.retry_count=0;}
        self.peers.remove(room);self.known.remove(room);
        self.invitations.remove(room);self.desired.remove(room);self.blocked.remove(room);
        if self.consent.as_deref()==Some(room){self.consent=None;self.restore=None;}
        if self.active.as_deref()==Some(room){self.begin_close(false);}
    }
    pub fn clear(&mut self){
        let input=self.preferred_input.clone();let output=self.preferred_output.clone();let camera=self.camera_index;let auto=self.auto_listen;let bubbles=self.auto_bubbles;let quality=self.quality;let panel_size=self.panel_size;
        *self=Self::default();self.quality=quality;self.preferred_input=input;self.preferred_output=output;self.camera_index=camera;self.auto_listen=auto;self.auto_bubbles=bubbles;self.panel_size=panel_size;
    }
    pub fn restore_preferences(&mut self,p:&crate::preferences::Settings){
        self.preferred_input=p.mic.clone();self.preferred_output=p.speaker.clone();self.camera_index=p.camera;self.auto_listen=p.auto_listen;self.auto_bubbles=p.auto_bubbles;self.quality=p.video;self.panel_size=p.camera_panel_size;
    }
    pub fn preferences(&self,p:&mut crate::preferences::Settings){
        p.mic=self.preferred_input.clone();p.speaker=self.preferred_output.clone();p.camera=self.camera_index;p.auto_listen=self.auto_listen;p.auto_bubbles=self.auto_bubbles;p.video=self.quality;p.camera_panel_size=self.panel_size;
    }
    pub fn benchmark_mode(&self)->String{if self.worker.is_none(){"no-media".into()}else{format!("{}-mic{}-cam{}-screen{}",if self.direct{"p2p"}else{"livekit"},self.state.mic as u8,self.state.camera as u8,self.state.screen as u8)}}
    fn finish_stop(&mut self){
        self.worker=None;self.closing=false;self.direct=false;self.ready=false;self.state=State::default();self.textures.clear();self.remote_screens.clear();self.stopped_screens.clear();self.focused_screen=None;self.enlarged=false;self.active=None;self.sources.clear();
    }
    fn stop_report(&mut self,session:&live::Session){
        self.retry_at=None;self.retry_count=0;
        if let Some(room)=self.active.clone().or_else(||self.consent.clone()){self.declined.insert(room);}
        if let Some(room)=self.active.clone(){let _=session.command(live::Command::MediaState{room,mic:false,camera:false,screen:false});}
        self.reported=State::default();self.consent=None;self.begin_close(false);
    }
    fn command(&mut self,c:Command){
        if let Some(w)=&self.worker{if self.closing{return;}if let Ok(mut focus)=w.focus.lock(){focus.quality=self.quality;}if w.send.try_send(c).is_err(){self.status="Commande média indisponible.".into();}}
    }
    pub fn poll(&mut self,ctx:&egui::Context,session:&live::Session,rooms:&BTreeMap<String,space::Conversation>,status:i32){
        let mut updates=Vec::new();
        if let Some(worker)=&mut self.worker{
            if let Ok(mut focus)=worker.focus.lock(){if focus.selected!=self.focused_screen{focus.selected=self.focused_screen.clone();}focus.quality=self.quality;focus.exclusive=self.enlarged&&self.focused_screen.is_some();focus.minimized=ctx.input(|i|i.viewport().minimized==Some(true));}
            for _ in 0..64{match worker.recv.try_recv(){Ok(u)=>updates.push(u),Err(_)=>break,}}
            let frames=worker.frames.lock().ok().map(|mut frames|std::mem::take(&mut *frames)).unwrap_or_default();
            for (id,frame) in frames{
                if self.closing{continue;}
                let Some(frame)=frame else{
                    self.textures.remove(&id);
                    if self.focused_screen.as_ref()==Some(&id){self.focused_screen=None;self.enlarged=false;}
                    continue;
                };
                if (id=="local-screen"&&!self.state.screen)||(id=="local-camera"&&!self.state.camera){continue;}
                if worker.focus.lock().is_ok_and(|p|!p.displayed(&id,frame.owner.as_deref(),frame.screen_target.is_some())){continue;}
                let image=egui::ColorImage::from_rgb(frame.size,&frame.rgb);
                if let Some((name,texture,target,owner))=self.textures.get_mut(&id){*name=frame.name;*target=frame.screen_target;*owner=frame.owner;texture.set(image,egui::TextureOptions::LINEAR);}
                else{
                    self.textures.insert(id.clone(),(frame.name,ctx.load_texture(format!("video-{id}"),image,egui::TextureOptions::LINEAR),frame.screen_target,frame.owner));
                }
            }
        }
        for update in updates{
            match update{
                Update::Ended=>{},
                Update::Restart{user,connection}=>{if self.closing{continue;}if let Some(room)=self.active.clone(){let _=session.command(live::Command::MediaRestart{room,user:Some(user),connection});}},
                Update::Signal{receiver,signal,screen}=>{if self.closing{continue;}if let Some(room)=self.active.clone(){let _=session.command(live::Command::MediaSignal{room,receiver,signal,screen});}},
                Update::Ready(inputs,outputs)=>{
                    if self.closing{continue;}
                    self.inputs=inputs;self.outputs=outputs;self.ready=true;self.status="Média connecté · micro et caméra coupés".into();
                    self.input=self.preferred_input.as_ref().and_then(|name|self.inputs.iter().position(|v|v==name)).unwrap_or(0);
                    self.output=self.preferred_output.as_ref().and_then(|name|self.outputs.iter().position(|v|v==name)).unwrap_or(0);
                    if self.preferred_input.as_ref().is_some_and(|name|self.inputs.get(self.input)==Some(name)){self.command(Command::Input(self.input));}
                    if self.preferred_output.as_ref().is_some_and(|name|self.outputs.get(self.output)==Some(name)){self.command(Command::Output(self.output));}
                    if let Some(restore)=self.restore.take(){
                        let (mic,cam,_)=self.publish_permissions.unwrap_or((true,true,true));
                        if restore.mic&&mic{self.command(Command::Mic(true));}if restore.camera&&cam{self.command(Command::Camera(Some(self.camera_index)));}
                        if restore.screen{self.status="Transport changé · relancer le partage d’écran".into();}
                    }
                }
                Update::State(state)=>{if !self.closing{self.state=state;}},
                Update::Error(error)=>self.status=error,
                Update::Sources(sources)=>self.sources=sources,
                Update::MicPublished(sid)=>{if self.closing{continue;}if let Some(room)=self.active.clone(){let _=session.command(live::Command::MicrophonePublished{room,sid});}}
            }
        }
        let done=self.worker.as_ref().is_some_and(|w|w.done.load(Ordering::Acquire));
        if done{
            if let Some(room)=self.active.clone(){let _=session.command(live::Command::MediaState{room,mic:false,camera:false,screen:false});}
            if !self.closing{
                // Retry a failed initial transport automatically, with no reactivation
                // of previously used camera/mic. A user hang-up never retries.
                let can_retry=self.retry_count<2&&self.active.as_ref().is_some_and(|room|self.consent.as_ref()==Some(room)&&rooms.contains_key(room)&&self.available(room).is_some());
                self.restore=None;
                if can_retry{
                    self.retry_count+=1;let delay=Duration::from_secs(u64::from(self.retry_count));self.retry_at=Some(Instant::now()+delay);
                    self.status=format!("Connexion média interrompue · nouvelle tentative {}/2",self.retry_count);
                    ctx.request_repaint_after(delay);
                }else{if let Some(room)=self.active.clone(){self.declined.insert(room);}self.consent=None;self.retry_at=None;}
            }
            self.reported=State::default();self.finish_stop();
        }
        if self.worker.is_none(){
            if self.consent.is_none(){
                if let Some(room)=self.auto_target(rooms,status){self.consent=Some(room);self.restore=None;self.retry_count=0;}
            }
            if let Some(at)=self.retry_at{
                if Instant::now()>=at{self.retry_at=None;}else{ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));}
            }
            if self.retry_at.is_none(){if let Some(room)=self.consent.clone(){self.activate(room,ctx,session);}}
        }
        if !self.state.screen{self.textures.remove("local-screen");}
        if !self.state.camera{self.textures.remove("local-camera");}
        // The Space roster independently tells us when screen sharing stopped.
        // This is a fallback if a peer is gone before its data-channel message arrives.
        if let Some(roster)=self.active.as_deref().and_then(|room|rooms.get(room)){
            let current=roster.users.values().filter(|u|u.id!=roster.self_id&&u.screen).map(|u|u.id.clone()).collect::<BTreeSet<_>>();
            self.stopped_screens.extend(self.remote_screens.difference(&current).cloned());
            self.stopped_screens.retain(|id|!current.contains(id)&&roster.users.contains_key(id));
            self.remote_screens=current;
            // Do not tear down the new peer from an asynchronously delivered roster patch.
            // Only its own data channel or SDP generation can change the transport.
            self.textures.retain(|id,(_,_,target,owner)|{
                if id.starts_with("local-"){return true;}
                let user=owner.as_deref().and_then(|id|roster.users.get(id).or_else(||roster.users.values().find(|u|!u.uuid.is_empty()&&u.uuid==id)));
                // The roster is an independent camera-off signal; discard the
                // frozen texture even if no more decoded frames arrive. Do not
                // stop the transport here (the patch may precede the new SDP).
                if target.is_none(){user.is_none_or(|u|u.camera)}else{user.is_none_or(|u|!self.stopped_screens.contains(&u.id))}
            });
        }
        if self.focused_screen.as_ref().is_some_and(|id|!self.textures.contains_key(id)){self.focused_screen=None;self.enlarged=false;}

        if self.reported!=self.state&&!self.closing{
            if let Some(room)=self.active.clone(){
                if session.command(live::Command::MediaState{room,mic:self.state.mic,camera:self.state.camera,screen:self.state.screen}).is_ok(){self.reported=self.state;}
            }
        }
    }
    pub fn target_room(&self)->Option<&str>{self.active.as_deref().or(self.consent.as_deref())}
    pub fn set_publish_permissions(&mut self,permission:Option<(bool,bool,bool)>){
        let (mic,cam,screen)=permission.unwrap_or((true,true,true));
        let changed=self.publish_permissions!=permission;
        self.publish_permissions=permission;
        if !changed&&self.last_permission_enforce.is_some_and(|t|t.elapsed()<Duration::from_millis(500)){return;}
        if let Some(worker)=&self.worker{
            self.last_permission_enforce=Some(Instant::now());
            let mut failed=false;
            if !mic&&(changed||self.state.mic){failed|=worker.send.try_send(Command::Mic(false)).is_err();}
            if !cam&&(changed||self.state.camera){failed|=worker.send.try_send(Command::Camera(None)).is_err();}
            if !screen&&(changed||self.state.screen){failed|=worker.send.try_send(Command::Screen(None)).is_err();}
            if failed{self.consent=None;self.begin_close(false);}
        }
    }
    pub fn controls(&mut self,ui:&mut egui::Ui,session:&live::Session){
            if self.worker.is_none(){
                let options:Vec<_>=self.desired.keys().filter(|room|self.available(room).is_some()).cloned().collect();
                if self.consent.is_some(){
                    ui.spinner();if crate::icons::compact(ui,crate::icons::Icon::Hangup,false,true,"Annuler la connexion média"){if let Some(room)=self.consent.take(){self.declined.insert(room);}self.restore=None;self.retry_at=None;self.retry_count=0;}
                }else if self.ice_failed&&self.desired.values().any(|t|*t==Transport::Direct)&&self.ice.is_none(){
                    if crate::icons::compact(ui,crate::icons::Icon::Listen,false,true,"Réessayer la connexion WebRTC"){
                        if session.command(live::Command::RequestIce).is_ok(){self.ice_failed=false;self.status="Nouvelle tentative WebRTC…".into();}
                    }
                }else if options.len()==1{
                    if crate::icons::compact(ui,crate::icons::Icon::Listen,false,true,"Rejoindre la conversation, micro et caméra coupés"){
                        let room=options[0].clone();self.declined.remove(&room);self.retry_at=None;self.retry_count=0;self.consent=Some(room.clone());self.activate(room,ui.ctx(),session);
                    }
                }else if !options.is_empty(){
                    crate::icons::menu(ui,crate::icons::Icon::Listen,false,"Rejoindre une conversation",|ui|{
                        for room in options{
                            if ui.button(room.chars().take(80).collect::<String>()).clicked(){
                                self.declined.remove(&room);self.retry_at=None;self.retry_count=0;self.consent=Some(room.clone());self.activate(room,ui.ctx(),session);ui.close_menu();
                            }
                        }
                    });
                }
            }else if self.ready&&!self.closing{
                if crate::icons::compact(ui,crate::icons::Icon::Hangup,false,true,"Arrêter le média et couper tous les périphériques"){self.stop_report(session);}
            }else{
                ui.spinner();if crate::icons::compact(ui,crate::icons::Icon::Hangup,false,true,"Annuler l’appel"){self.stop_report(session);}
            }
            let ready=self.ready&&!self.closing;
            let (mic_allowed,cam_allowed,screen_allowed)=self.publish_permissions.unwrap_or((true,true,true));
            let availability=if ready{if self.state.mic{"Couper le microphone"}else{"Activer le microphone"}}else{"Rejoins une conversation pour utiliser le microphone"};
            if crate::icons::compact(ui,if self.state.mic{crate::icons::Icon::Mic}else{crate::icons::Icon::MicOff},self.state.mic,ready&&(mic_allowed||self.state.mic),if mic_allowed{availability}else{"Le présentateur doit donner la parole"}){
                self.command(Command::Mic(!self.state.mic));
            }
            if crate::icons::compact(ui,if self.state.camera{crate::icons::Icon::Camera}else{crate::icons::Icon::CameraOff},self.state.camera,ready&&(cam_allowed||self.state.camera),if ready&&cam_allowed{if self.state.camera{"Couper la caméra"}else{"Activer la caméra"}}else{"Rejoins une conversation pour utiliser la caméra"}){
                self.command(Command::Camera(if self.state.camera{None}else{Some(self.camera_index)}));
            }
            if self.state.screen{
                if crate::icons::compact(ui,crate::icons::Icon::Screen,true,true,"Arrêter le partage d’écran"){self.command(Command::Screen(None));}
            }else{
                ui.add_enabled_ui(ready&&screen_allowed,|ui|{
                    crate::icons::menu(ui,crate::icons::Icon::ScreenOff,false,"Partager l’écran",|ui|{
                        quality_picker(ui,"share-quality","Qualité de mon partage",&mut self.quality.send_screen);
                        ui.separator();
                        if ui.button("Lister les écrans").clicked(){self.command(Command::Scan(false));}
                        if ui.button("Lister les fenêtres").clicked(){self.command(Command::Scan(true));}
                        let sources=self.sources.clone();
                        for source in sources{
                            if ui.button(&source.name).clicked(){self.command(Command::Screen(Some(Some(source))));ui.close_menu();}
                        }
                        #[cfg(target_os="macos")]
                        if ui.button("Sélecteur système").clicked(){self.command(Command::Screen(Some(None)));ui.close_menu();}
                        #[cfg(target_os="linux")]
                        if std::env::var_os("WAYLAND_DISPLAY").is_some() && ui.button("Sélecteur système").clicked(){self.command(Command::Screen(Some(None)));ui.close_menu();}
                    });
                });
            }
    }
    pub fn active_room(&self)->Option<&str>{if self.ready&&!self.closing{self.active.as_deref()}else{None}}
    pub fn control_notice(&self,ui:&mut egui::Ui){
        if !self.status.is_empty()&&(self.worker.is_some()||self.consent.is_some()){ui.small(&self.status);}
    }
    pub fn quality_settings(&mut self,ui:&mut egui::Ui){
        quality_picker(ui,"receive-camera","Caméras reçues (maximum)",&mut self.quality.receive_camera);
        quality_picker(ui,"receive-screen","Écrans reçus (maximum)",&mut self.quality.receive_screen);
        quality_picker(ui,"send-camera","Ma caméra (prochaine activation)",&mut self.quality.send_camera);
        quality_picker(ui,"send-screen","Mon partage (prochaine activation)",&mut self.quality.send_screen);
        ui.small("La qualité reçue dépend aussi de la source et du réseau. Les vignettes s’adaptent à la taille du panneau et les vidéos hors écran sont suspendues. La 4K consomme davantage de ressources.");
    }
    pub fn settings(&mut self,ui:&mut egui::Ui){
        self.quality_settings(ui);ui.separator();
        if ui.checkbox(&mut self.auto_bubbles,"Rejoindre automatiquement les bulles de proximité").changed()&&self.auto_bubbles{self.declined.clear();}
        if ui.checkbox(&mut self.auto_listen,"Écouter automatiquement les autres espaces").changed()&&self.auto_listen{self.declined.clear();}
        ui.small("Ce réglage est mémorisé. Le micro et la caméra restent coupés lors d’un nouvel appel.");
        if !self.status.is_empty(){ui.small(&self.status);}
        if !self.ready||self.closing{
            ui.label(format!("Micro : {}",self.preferred_input.as_deref().unwrap_or("Par défaut")));
            ui.label(format!("Sortie : {}",self.preferred_output.as_deref().unwrap_or("Par défaut")));
            ui.add(egui::DragValue::new(&mut self.camera_index).range(0..=15).prefix("Caméra #"));
            ui.weak("Les listes de périphériques sont disponibles après activation d’une conversation.");return;
        }
        let mut input=None;let mut output=None;
        egui::ComboBox::from_id_salt("micro-device").selected_text(self.inputs.get(self.input).map(String::as_str).unwrap_or("Micro")).show_ui(ui,|ui|{
            for (i,name) in self.inputs.iter().enumerate(){if ui.selectable_label(i==self.input,name).clicked(){input=Some(i);}}
        });
        egui::ComboBox::from_id_salt("speaker-device").selected_text(self.outputs.get(self.output).map(String::as_str).unwrap_or("Sortie audio")).show_ui(ui,|ui|{
            for (i,name) in self.outputs.iter().enumerate(){if ui.selectable_label(i==self.output,name).clicked(){output=Some(i);}}
        });
        if let Some(i)=input{self.input=i;self.preferred_input=self.inputs.get(i).cloned();self.command(Command::Input(i));}
        if let Some(i)=output{self.output=i;self.preferred_output=self.outputs.get(i).cloned();self.command(Command::Output(i));}
        if ui.add(egui::DragValue::new(&mut self.camera_index).range(0..=15).prefix("Caméra #")).changed()&&self.state.camera&&self.publish_permissions.is_none_or(|(_,cam,_)|cam){
            self.command(Command::Camera(None));
            self.command(Command::Camera(Some(self.camera_index)));
        }
    }
    pub fn sharing_screen(&self)->bool{self.state.screen&&!self.closing}
    fn call_tiles(&self,roster:Option<&space::Conversation>)->Vec<CallTile>{
        let mut tiles=Vec::new();let mut claimed=BTreeSet::new();
        if let Some(roster)=roster{
            // Stable roster ordering prevents tiles jumping when the first frame
            // arrives. Always reserve a camera slot even before its publication.
            for user in roster.users.values(){
                let own=user.id==roster.self_id;
                let (mic,cam,sharing)=if own{(self.state.mic,self.state.camera,self.state.screen)}else{(user.microphone,user.camera,user.screen)};
                let aliases=if user.uuid.is_empty()||user.uuid==user.id{vec![user.id.clone()]}else{vec![user.id.clone(),user.uuid.clone()]};
                for screen in [false,true]{
                    let id=if own{Some(if screen{"local-screen"}else{"local-camera"}.to_owned())}else{
                        self.textures.iter().find(|(id,(_,_,target,owner))|!id.starts_with("local-")&&target.is_some()==screen&&owner.as_ref().is_some_and(|o|aliases.contains(o))).map(|(id,_)|id.clone())
                    };
                    if let Some(id)=&id{claimed.insert(id.clone());}
                    if screen&&!sharing&&!id.as_ref().is_some_and(|id|self.textures.contains_key(id)){continue;}
                    tiles.push(CallTile{id,aliases:aliases.clone(),screen,own,name:if own{"Moi".into()}else{user.name.clone()},mic,cam,availability:user.availability});
                }
            }
        }
        // A publication can arrive before the Space roster patch. Preserve its
        // slot and show it rather than waiting forever for an identity match.
        for (id,(name,_,target,owner)) in &self.textures{
            if claimed.contains(id){continue;}
            let own=id.starts_with("local-");let screen=target.is_some();
            tiles.push(CallTile{id:Some(id.clone()),aliases:owner.iter().cloned().collect(),screen,own,name:name.clone(),mic:own&&self.state.mic,cam:if own{self.state.camera}else{!screen},availability:1});
        }
        if !tiles.iter().any(|t|t.own&&!t.screen)&&self.state.camera{tiles.push(CallTile::local(false,self.state));}
        if !tiles.iter().any(|t|t.own&&t.screen)&&self.state.screen{tiles.push(CallTile::local(true,self.state));}
        tiles
    }
    pub fn video_overlay(&mut self,ctx:&egui::Context,map:egui::Rect,meetings:&crate::meeting::Meetings,rooms:&BTreeMap<String,space::Conversation>){
        let room=self.active_room().map(str::to_owned);let roster=room.as_deref().and_then(|r|rooms.get(r));
        let tiles=self.call_tiles(roster);
        if tiles.is_empty()||map.width()<50.||map.height()<60.{if let Some(w)=&self.worker{if let Ok(mut p)=w.focus.lock(){p.visible=None;}}return;}
        let available=map.size()-egui::vec2(16.,16.);
        let size=panel_dimensions(self.panel_size,tiles.len(),available);
        egui::Area::new(egui::Id::new("native-call-overlay")).order(egui::Order::Middle)
            .fixed_pos(egui::pos2(map.right()-size.x-8.,map.top()+8.)).show(ctx,|ui|{
            ui.set_max_width(size.x);
            egui::Frame::new().fill(egui::Color32::from_rgba_unmultiplied(25,34,45,230)).corner_radius(8).inner_margin(6.).show(ui,|ui|{
                ui.set_width((size.x-12.).max(1.));
                self.video_grid(ui,meetings,room.as_deref(),roster,&tiles,(size.y-32.).max(24.));
                // Bottom-left resize grip. The opposite corner remains anchored
                // to the map, so horizontal and vertical dragging are independent.
                let (rect,response)=ui.allocate_exact_size(egui::vec2(24.,14.),egui::Sense::click_and_drag());
                let response=response.on_hover_cursor(egui::CursorIcon::ResizeNeSw).on_hover_text("Glisser pour redimensionner les caméras · double-clic pour réinitialiser");
                let color=if response.hovered()||response.dragged(){egui::Color32::WHITE}else{egui::Color32::GRAY};
                for n in [4.,8.,12.]{ui.painter().line_segment([egui::pos2(rect.left()+2.,rect.bottom()-n),egui::pos2(rect.left()+2.+n,rect.bottom())],egui::Stroke::new(1.5,color));}
                if response.double_clicked(){self.panel_size=[0,0];ctx.request_repaint();}
                else if response.dragged(){let delta=ui.input(|i|i.pointer.delta());let desired=egui::vec2(size.x-delta.x,size.y+delta.y);let resized=clamp_panel(desired,available);self.panel_size=[resized.x.round() as u32,resized.y.round() as u32];ctx.request_repaint();}
            });
        });
    }
    fn video_grid(&mut self,ui:&mut egui::Ui,meetings:&crate::meeting::Meetings,room:Option<&str>,roster:Option<&space::Conversation>,tiles:&[CallTile],height:f32){
        let width=(ui.available_width()-12.).max(32.); // reserve the vertical scrollbar
        let spacing=ui.spacing().item_spacing.x;
        let (columns,cell_width,cell_height)=grid_geometry(width,spacing,tiles.len());
        let rows=tiles.len().div_ceil(columns);
        let mut visibility=Visibility::default();let mut focus=None;
        for tile in tiles{for alias in &tile.aliases{visibility.known.insert((alias.clone(),tile.screen));}}
        egui::ScrollArea::vertical().id_salt("native-camera-grid").max_height(height).auto_shrink([false,false])
            .show_rows(ui,cell_height,rows,|ui,range|{
                for row in range{
                    ui.horizontal(|ui|{
                        for tile in &tiles[row*columns..((row+1)*columns).min(tiles.len())]{
                            for alias in &tile.aliases{visibility.shown.insert((alias.clone(),tile.screen));}
                            if let Some(id)=&tile.id{visibility.ids.insert(id.clone());}
                            ui.allocate_ui_with_layout(egui::vec2(cell_width,cell_height),egui::Layout::top_down(egui::Align::Min),|ui|{
                                ui.set_width(cell_width);let (rect,response)=ui.allocate_exact_size(egui::vec2(cell_width,(cell_height-26.).max(24.)),egui::Sense::click());
                                ui.painter().rect_filled(rect,6.,egui::Color32::from_rgb(39,51,64));
                                let texture=tile.id.as_ref().and_then(|id|self.textures.get(id));
                                if let Some((_,texture,target,_))=texture{
                                    let size=texture.size_vec2();let factor=(rect.width()/size.x).min(rect.height()/size.y);
                                    let image_rect=egui::Rect::from_center_size(rect.center(),size*factor);
                                    ui.painter().image(texture.id(),image_rect,egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.,1.)),egui::Color32::WHITE);
                                    if let (Some(room),Some(target))=(room,target.as_deref()){
                                        let target=if target.is_empty(){meetings.own(room).unwrap_or("")}else{target};
                                        if !target.is_empty(){meetings.paint_annotations(ui,image_rect,room,target);}
                                    }
                                    if response.on_hover_text("Cliquer pour agrandir").clicked(){focus=tile.id.clone();}
                                }else{
                                    let initial=tile.name.chars().next().unwrap_or('?').to_uppercase().collect::<String>();
                                    let radius=(rect.height()*0.22).clamp(8.,23.);
                                    ui.painter().circle_filled(rect.center()-egui::vec2(0.,8.),radius,crate::desktop::status_color(tile.availability));
                                    ui.painter().text(rect.center()-egui::vec2(0.,8.),egui::Align2::CENTER_CENTER,initial,egui::FontId::proportional(radius),egui::Color32::from_rgb(20,29,39));
                                    let status=if tile.screen{"Partage en attente"}else if tile.cam{"Vidéo en attente"}else{"Caméra coupée"};
                                    ui.painter().text(egui::pos2(rect.center().x,rect.bottom()-10.),egui::Align2::CENTER_CENTER,status,egui::FontId::proportional(11.),egui::Color32::LIGHT_GRAY);
                                }
                                ui.horizontal(|ui|{
                                    let limit=((cell_width-44.)/7.).max(3.) as usize;
                                    let name=if tile.screen{format!("Écran · {}",tile.name)}else{tile.name.clone()};
                                    ui.small(name.chars().take(limit.min(28)).collect::<String>()).on_hover_text(name);
                                    media_badges(ui,tile.mic,tile.cam);
                                });
                            });
                        }
                    });
                }
            });
        if let Some(id)=focus{self.focused_screen=Some(id);self.enlarged=false;}
        // Free off-screen textures that have a roster-backed placeholder. An
        // unmatched publication keeps its thumbnail so its slot cannot vanish.
        self.textures.retain(|id,(_,_,target,owner)|{
            if id.starts_with("local-")||self.focused_screen.as_ref()==Some(id){return true;}
            let known=roster.is_some_and(|r|owner.as_deref().is_some_and(|o|r.users.contains_key(o)||r.users.values().any(|u|!u.uuid.is_empty()&&u.uuid==o)));
            !known||visibility.wants(id,owner.as_deref(),target.is_some())
        });
        if let Some(w)=&self.worker{if let Ok(mut p)=w.focus.lock(){p.visible=Some(visibility);p.thumbnail=Some(thumbnail_quality(cell_width*ui.ctx().pixels_per_point()));p.selected=self.focused_screen.clone();p.exclusive=self.enlarged&&self.focused_screen.is_some();}}
    }
    pub fn screen_window(&mut self,ctx:&egui::Context,meetings:&mut crate::meeting::Meetings,session:&live::Session){
        let Some(id)=self.focused_screen.clone()else{return;};
        let Some((name,texture,target,_))=self.textures.get(&id)else{self.focused_screen=None;self.enlarged=false;meetings.reset_canvas();return;};
        let room=self.active_room().map(str::to_owned);
        let target=target.as_deref().map(|t|if t.is_empty(){room.as_deref().and_then(|r|meetings.own(r)).unwrap_or("").to_owned()}else{t.to_owned()});
        let mut open=true;let mut enlarged=self.enlarged;
        let local=id=="local-camera"||id=="local-screen";let screen=target.is_some();
        let mut quality=if local{if screen{self.quality.send_screen}else{self.quality.send_camera}}else if screen{self.quality.receive_screen}else{self.quality.receive_camera};
        let mut window=egui::Window::new(format!("{} · {name}",if target.is_some(){"Partage d’écran"}else{"Caméra"})).id(egui::Id::new("native-focused-video")).open(&mut open).default_size(egui::vec2(760.,500.)).collapsible(false).resizable(!enlarged);
        if enlarged{window=window.fixed_rect(ctx.screen_rect().shrink(12.));}
        window.show(ctx,|ui|{
            ui.horizontal(|ui|{if ui.button(if enlarged{"Restaurer"}else{"Agrandir"}).clicked(){enlarged=!enlarged;}if !local{quality_picker(ui,"focused-video-quality","Qualité reçue",&mut quality);}else{ui.small(format!("Image affichée : {} × {}",texture.size()[0],texture.size()[1]));}ui.weak("Échap pour fermer");});
            if let (Some(room),Some(target))=(room.as_deref(),target.as_deref().filter(|t|!t.is_empty())){
                if meetings.has_room(room){meetings.annotation_canvas(ui,texture,room,target,session);return;}
            }
            let size=texture.size_vec2();let avail=ui.available_size();
            let factor=(avail.x.max(1.)/size.x).min(avail.y.max(1.)/size.y);
            ui.add(egui::Image::new(texture).fit_to_exact_size(size*factor));
        });
        self.enlarged=enlarged;
        if !local{if screen{self.quality.receive_screen=quality;}else{self.quality.receive_camera=quality;}}
        if !open||ctx.input(|i|i.key_pressed(egui::Key::Escape)){self.focused_screen=None;self.enlarged=false;meetings.reset_canvas();}
    }

}

struct CallTile{id:Option<String>,aliases:Vec<String>,screen:bool,own:bool,name:String,mic:bool,cam:bool,availability:i32}
impl CallTile{
    fn local(screen:bool,state:State)->Self{Self{id:Some(if screen{"local-screen"}else{"local-camera"}.into()),aliases:vec![],screen,own:true,name:"Moi".into(),mic:state.mic,cam:state.camera,availability:1}}
}
fn clamp_panel(size:egui::Vec2,available:egui::Vec2)->egui::Vec2{
    let max=available.max(egui::vec2(1.,1.));
    egui::vec2(size.x.clamp(160_f32.min(max.x),max.x),size.y.clamp(106_f32.min(max.y),max.y))
}
fn panel_dimensions(saved:[u32;2],count:usize,available:egui::Vec2)->egui::Vec2{
    let desired=if saved.contains(&0){egui::vec2(count.clamp(1,4) as f32*192.+24.,180.)}else{egui::vec2(saved[0] as f32,saved[1] as f32)};
    clamp_panel(desired,available)
}
fn thumbnail_quality(width_px:f32)->Resolution{if width_px>640.{Resolution::P720}else{Resolution::P360}}
fn grid_geometry(width:f32,spacing:f32,count:usize)->(usize,f32,f32){
    let columns=(((width+spacing)/(176.+spacing)).floor() as usize).clamp(1,6).min(count.max(1));
    let cell=((width-spacing*(columns-1) as f32)/columns as f32).max(24.);
    (columns,cell,(cell*9./16.).max(24.)+26.)
}
fn quality_picker(ui:&mut egui::Ui,id:&str,label:&str,value:&mut Resolution){
    egui::ComboBox::from_id_salt(id).selected_text(format!("{label} · {}",value.label())).show_ui(ui,|ui|{
        for option in Resolution::ALL{ui.selectable_value(value,option,option.label());}
    });
}
fn media_badges(ui:&mut egui::Ui,mic:bool,cam:bool){
    use crate::icons::{self,Icon};
    icons::indicator(ui,if mic{Icon::Mic}else{Icon::MicOff},mic,if mic{"Micro actif"}else{"Micro coupé"});
    icons::indicator(ui,if cam{Icon::Camera}else{Icon::CameraOff},cam,if cam{"Caméra active"}else{"Caméra coupée"});
}

#[cfg(test)]
mod transition_tests{
    use super::*;
    #[test]fn bubble_auto_listening_respects_status_and_manual_hangup(){
        let mut ui=MediaUi::default();ui.restore_preferences(&crate::preferences::Settings::default());
        let room="bubble".to_owned();ui.desired.insert(room.clone(),Transport::LiveKit);
        ui.invitations.insert(room.clone(),space::LiveKitInvitation{token:"unused".into(),server_url:"https://example.test".into()});
        let rooms=BTreeMap::from([(room.clone(),space::Conversation{bubble:true,..Default::default()})]);
        assert_eq!(ui.auto_target(&rooms,1),Some(room.clone()));assert_eq!(ui.auto_target(&rooms,9),None);
        assert_eq!(ui.auto_target(&rooms,8),None);ui.declined.insert(room);assert_eq!(ui.auto_target(&rooms,1),None);
    }
    #[test]fn only_focused_video_uses_selected_resolution(){
        let mut policy=VideoPolicy::default();policy.quality.receive_screen=Resolution::P2160;policy.selected=Some("screen".into());
        assert_eq!(policy.receive("screen",true),Resolution::P2160);
        assert_eq!(policy.receive("other",true),Resolution::P360);
        policy.quality.receive_screen=Resolution::P1080;assert_eq!(policy.receive("screen",true),Resolution::P1080);
    }
    #[test]fn hidden_video_is_paused_without_affecting_focused_track(){
        let mut policy=VideoPolicy::default();policy.selected=Some("screen".into());policy.quality.receive_screen=Resolution::P2160;
        let focus=Arc::new(Mutex::new(policy.clone()));
        assert_eq!(receive_request(&focus,"camera",None,false),Some(Resolution::P360));
        policy.exclusive=true;*focus.lock().unwrap()=policy.clone();
        assert_eq!(receive_request(&focus,"camera",None,false),None);
        assert_eq!(receive_request(&focus,"screen",None,true),Some(Resolution::P2160));
        assert!(!preview_visible(&focus,"local-camera"));
        policy.minimized=true;*focus.lock().unwrap()=policy.clone();
        assert_eq!(receive_request(&focus,"screen",None,true),None);
        policy.minimized=false;policy.exclusive=false;*focus.lock().unwrap()=policy;
        assert_eq!(receive_request(&focus,"camera",None,false),Some(Resolution::P360));
        assert_eq!(receive_request(&focus,"screen",None,true),Some(Resolution::P2160));
    }
    #[test]fn fifth_and_later_cameras_have_stable_slots_before_any_frame(){
        let mut ui=MediaUi::default();ui.ready=true;ui.active=Some("bubble".into());
        let mut roster=space::Conversation{self_id:"u00".into(),..Default::default()};
        for n in 0..15{let id=format!("u{n:02}");roster.users.insert(id.clone(),space::User{id,name:format!("User {n}"),uuid:format!("account-{n}"),camera:true,..Default::default()});}
        roster.users.get_mut("u10").unwrap().screen=true;
        let tiles=ui.call_tiles(Some(&roster));assert_eq!(tiles.len(),16);
        assert_eq!(tiles.iter().filter(|t|!t.screen).count(),15);
        let seventh=tiles.iter().find(|t|t.aliases.iter().any(|a|a=="u07")).unwrap();assert!(seventh.id.is_none());
        let mut visible=Visibility::default();for t in &tiles{for a in &t.aliases{visible.known.insert((a.clone(),t.screen));}}
        for a in &seventh.aliases{visible.shown.insert((a.clone(),false));}
        assert!(visible.wants("p2p:u07:video",Some("u07"),false));assert!(visible.wants("livekit-new-track",Some("account-7"),false));
        assert!(!visible.wants("livekit-hidden",Some("account-8"),false));
        visible.shown.clear();visible.shown.insert(("account-8".into(),false));
        assert!(visible.wants("livekit-hidden",Some("account-8"),false));assert!(visible.wants("new-unmatched",Some("unknown"),true));
    }
    #[test]fn resize_layout_keeps_all_rows_and_persists_size(){
        let (cols,w,h)=grid_geometry(740.,8.,15);assert_eq!(cols,4);assert_eq!(15_usize.div_ceil(cols),4);assert!(w>160.&&h>100.);
        let narrow=grid_geometry(200.,8.,15);assert_eq!(narrow.0,1);assert!(narrow.1>180.);
        assert_eq!(panel_dimensions([900,600],15,egui::vec2(800.,500.)),egui::vec2(800.,500.));
        let mut ui=MediaUi::default();ui.panel_size=[700,400];let mut settings=crate::preferences::Settings::default();ui.preferences(&mut settings);
        ui.clear();assert_eq!(ui.panel_size,[700,400]);let mut restored=MediaUi::default();restored.restore_preferences(&settings);assert_eq!(restored.panel_size,[700,400]);
        let mut policy=VideoPolicy::default();policy.thumbnail=Some(thumbnail_quality(950.));assert_eq!(policy.receive("thumb",false),Resolution::P720);
        policy.quality.receive_camera=Resolution::P360;assert_eq!(policy.receive("thumb",false),Resolution::P360);
    }
    #[test]fn no_room_auto_activates_from_invitation(){
        let mut ui=MediaUi::default();
        ui.desired.insert("room".into(),Transport::LiveKit);
        ui.invitations.insert("room".into(),space::LiveKitInvitation{server_url:"wss://example.org".into(),token:"fixture".into()});
        assert_eq!(ui.available("room"),Some(Transport::LiveKit));assert!(ui.consent.is_none());assert!(ui.worker.is_none());
        ui.switch("room",Transport::None);assert_eq!(ui.available("room"),None);
    }
    #[test]fn known_strategy_does_not_confuse_finalize(){
        assert_eq!(Transport::parse("LIVEKIT"),Some(Transport::LiveKit));
        assert_eq!(Transport::parse("WEBRTC"),Some(Transport::Direct));
        assert_eq!(Transport::parse("unsupported"),None);
    }
}
