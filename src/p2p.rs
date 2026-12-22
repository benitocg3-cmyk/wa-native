//! Direct WorkAdventure WebRTC signaling, with explicit capture consent.
//! The existing simple-peer JSON envelope is carried by the space protocol.
use crate::{capture,preferences::Resolution,media::{self,Command,Update,Frames,Focus,VideoTask,VideoMeta,State},space};
use eframe::egui;
use livekit::webrtc::{
    data_channel::{DataChannel,DataChannelInit,DataChannelState},
    ice_candidate::IceCandidate,
    media_stream_track::MediaStreamTrack,
    peer_connection::{PeerConnection,OfferOptions,AnswerOptions,SignalingState,PeerConnectionState},
    peer_connection_factory::{PeerConnectionFactory,RtcConfiguration,IceServer,native::PeerConnectionFactoryExt},
    session_description::{SessionDescription,SdpType},
    rtp_sender::RtpSender,
    rtp_transceiver::{RtpTransceiverDirection,RtpTransceiverInit},
    MediaType,
};
use serde_json::{Value,json};
use std::{collections::BTreeMap,sync::atomic::Ordering,time::{Duration,Instant}};
use tokio::sync::{mpsc,watch};
use uuid::Uuid;
const MAX_PEERS:usize=6;
const MAX_SCREEN_PEERS:usize=4;
const MAX_CANDIDATES:usize=100;
const MAX_TRANSCEIVERS:usize=48;
type Key=(String,bool);
type Result<T>=std::result::Result<T,String>;
pub(crate) enum Instruction{
    Start{user:String,name:String,connection:String,initiator:bool},
    Signal{user:String,signal:space::WebRtcSignal,screen:bool},
    Disconnect(String)
}
impl Instruction{pub fn user(&self)->&str{match self{Self::Start{user,..}|Self::Signal{user,..}|Self::Disconnect(user)=>user}}}
// A browser may send its SDP offer or early ICE candidates before our
// WebRtcStart arrives. Keep only bounded, short-lived, connection-scoped data.
#[derive(Default)]
struct PendingSignals{
    entries:std::collections::VecDeque<(Key,space::WebRtcSignal,Instant)>,bytes:usize,
}
impl PendingSignals{
    fn prune(&mut self){
        self.entries.retain(|(_,_,at)|at.elapsed()<Duration::from_secs(12));
        self.bytes=self.entries.iter().map(|(_,m,_)|m.signal.len()).sum();
    }
    fn push(&mut self,key:Key,message:space::WebRtcSignal){
        self.prune();
        if key.0.is_empty()||key.0.len()>512||message.connection_id.is_empty()||message.connection_id.len()>512||message.signal.len()>256*1024{return;}
        if self.entries.len()<96&&self.bytes.saturating_add(message.signal.len())<=1024*1024{
            self.bytes+=message.signal.len();self.entries.push_back((key,message,Instant::now()));
        }
    }
    fn take(&mut self,key:&Key,connection:&str)->Vec<space::WebRtcSignal>{
        self.prune();
        let mut result=Vec::new();let mut retained=std::collections::VecDeque::new();
        while let Some((k,m,t))=self.entries.pop_front(){
            if &k==key&&m.connection_id==connection{self.bytes=self.bytes.saturating_sub(m.signal.len());result.push(m);}
            else{retained.push_back((k,m,t));}
        }
        self.entries=retained;result
    }
    fn discard(&mut self,user:&str,keep:Option<&str>){
        self.entries.retain(|(k,m,_)|k.0!=user||keep.is_some_and(|id|m.connection_id==id));
        self.bytes=self.entries.iter().map(|(_,m,_)|m.signal.len()).sum();
    }
}
enum Callback{Ice(Key,Uuid,Value),Video(Key,Uuid,livekit::webrtc::video_track::RtcVideoTrack),Channel(Key,Uuid,DataChannel),Closed(Key,Uuid),ScreenStopped(Key,Uuid),Viewer(Key,Uuid,ViewerDisplay)}
// The browser reports the displayed dimensions and receiver bandwidth limit
// on each peer's data channel. Nothing here changes the capture permission or
// the shared source: each viewer gets independent RTP encoding parameters.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct ViewerDisplay{width:u32,height:u32,max_bitrate:u64}
impl Default for ViewerDisplay{fn default()->Self{Self{width:640,height:360,max_bitrate:0}}}
#[derive(Clone,Copy,Debug,PartialEq)]
struct EncodingPlan{active:bool,scale:f64,bitrate:u64,fps:u32}
impl ViewerDisplay{
    fn parse(value:&Value)->Option<Self>{
        if value.get("type")?.as_str()? != "resolution"{return None;}
        // CSS dimensions can be fractional. Accept only finite, non-negative
        // numbers, then bound them before using them in calculations.
        fn dimension(value:&Value)->Option<u32>{let n=value.as_f64()?;if !n.is_finite()||n<0.0{return None;}Some(n.ceil().min(8192.0) as u32)}
        let width=dimension(value.get("width")?)?;let height=dimension(value.get("height")?)?;
        let max_bitrate=match value.get("maxBitrate") {None=>0,Some(v)=>v.as_u64()?.min(Resolution::P2160.bitrate())};
        Some(Self{width,height,max_bitrate})
    }
    fn plan(self,(w,h):(u32,u32),quality:Resolution,screen:bool)->EncodingPlan{
        let fps=if screen{10}else{15};
        // A zero-size report explicitly means the viewer is not displaying us.
        if self.width==0||self.height==0{return EncodingPlan{active:false,scale:1.0,bitrate:quality.bitrate(),fps:0};}
        // Never upscale; fit both dimensions, preserving the source aspect ratio.
        let scale=(w as f64/self.width.max(160) as f64).max(h as f64/self.height.max(90) as f64).max(1.0).min((w.min(h) as f64/2.0).max(1.0));
        let pixels=w as f64*h as f64/(scale*scale);
        let tier=Resolution::ALL.into_iter().find(|q|{let (tw,th)=q.dimensions();(tw as f64)*(th as f64)>=pixels}).unwrap_or(Resolution::P2160);
        let bitrate=tier.bitrate().min(quality.bitrate());
        EncodingPlan{active:true,scale,bitrate:if self.max_bitrate==0{bitrate}else{bitrate.min(self.max_bitrate)},fps}
    }
}
fn media_message(data:&[u8])->Option<Value>{if data.len()>4096{return None;}serde_json::from_slice(data).ok()}
fn stopped_message(value:&Value)->bool{value.get("type").and_then(Value::as_str)==Some("stream_stopped")}
fn watch_channel(channel:&DataChannel,key:&Key,epoch:Uuid,callbacks:&mpsc::Sender<Callback>){
    let key=key.clone();let tx=callbacks.clone();
    channel.on_message(Some(Box::new(move|data|{
        let Some(value)=media_message(data.data)else{return;};
        if key.1&&stopped_message(&value){let _=tx.try_send(Callback::ScreenStopped(key.clone(),epoch));}
        else if let Some(viewer)=ViewerDisplay::parse(&value){let _=tx.try_send(Callback::Viewer(key.clone(),epoch,viewer));}
    })));
}
fn sdp_session(sdp:&str)->Option<&str>{
    sdp.lines().find_map(|line|line.strip_prefix("o=")?.split_whitespace().nth(1))
}
fn new_offer_session(msg:&space::WebRtcSignal)->Option<String>{
    if msg.signal.len()>256*1024{return None;}
    let value:Value=serde_json::from_str(&msg.signal).ok()?;
    if value.get("type")?.as_str()? != "offer"{return None;}
    sdp_session(value.get("sdp")?.as_str()?).map(str::to_owned)
}
struct Peer{
    pc:PeerConnection,
    connection:String,
    epoch:Uuid,
    remote_session:Option<String>,
    screen_sender:Option<RtpSender>,
    camera_sender:Option<RtpSender>,
    audio_sender:Option<RtpSender>,
    viewer:Option<ViewerDisplay>,
    applied_encoding:Option<EncodingPlan>,
    stream_id:String,
    remote_camera:Option<String>,
    requested_video_track:Option<String>,
    remote_receiving:bool,
    name:String,
    initiator:bool,
    candidates:Vec<IceCandidate>,
    channels:Vec<DataChannel>,
    dirty:bool,
}
impl Peer{fn reset_encoding(&mut self){self.viewer=None;self.applied_encoding=None;}}
impl Drop for Peer{fn drop(&mut self){self.pc.close();}}
struct Device{
    factory:PeerConnectionFactory,
    audio:MediaStreamTrack,
}
impl Device{
    fn new()->Result<Self>{
        let factory=PeerConnectionFactory::default();
        if !factory.acquire_platform_adm(){return Err("Audio système inaccessible.".into());}
        factory.set_adm_recording_enabled(false);let _=factory.stop_recording();
        factory.set_adm_playout_enabled(true);
        let audio=MediaStreamTrack::Audio(factory.create_device_audio_track("microphone"));
        audio.set_enabled(false);
        Ok(Self{factory,audio})
    }
    fn microphone(&self,on:bool)->bool{
        if on{
            self.factory.set_adm_recording_enabled(true);
            if self.factory.init_recording() && self.factory.start_recording(){self.audio.set_enabled(true);true}
            else{self.factory.set_adm_recording_enabled(false);let _=self.factory.stop_recording();false}
        }else{self.audio.set_enabled(false);self.factory.set_adm_recording_enabled(false);let _=self.factory.stop_recording();false}
    }
}
impl Drop for Device{fn drop(&mut self){self.microphone(false);let _=self.factory.stop_playout();self.factory.set_adm_playout_enabled(false);self.factory.release_platform_adm();}}
// Allocate video sources and tracks only while capturing. A new source per
// activation isolates any late frame from the previous capture thread and
// takes the currently selected resolution, rather than the join-time one.
struct VideoPublication{track:MediaStreamTrack,capture:capture::Capture,quality:Resolution}
impl Drop for VideoPublication{fn drop(&mut self){self.track.set_enabled(false);}}
fn add_receive_media(pc:&PeerConnection,kind:MediaType)->Result<()> {
    if pc.transceivers().len()>=MAX_TRANSCEIVERS{return Err("Trop de pistes négociées dans cette connexion.".into());}
    pc.add_transceiver_for_media(kind,RtpTransceiverInit{direction:RtpTransceiverDirection::RecvOnly,stream_ids:vec![],send_encodings:vec![]}).map(|_|()).map_err(|_|"Réception média indisponible.".into())
}
fn add_receive_video(pc:&PeerConnection)->Result<()>{add_receive_media(pc,MediaType::Video)}
fn requested_media(value:&Value,screen:bool)->Option<MediaType>{
    match value.get("transceiverRequest")?.get("kind")?.as_str()?{
        "video"=>Some(MediaType::Video),"audio" if !screen=>Some(MediaType::Audio),_=>None,
    }
}
// Simple-peer's non-initiator cannot add an m-line to an answer. When a
// newly added sender has no negotiated MID, request a receive transceiver
// from the offerer, just as the browser does. One request per video track.
fn request_missing_video(peer:&mut Peer,key:&Key,tx:&mpsc::Sender<Update>,ctx:&egui::Context)->bool{
    if peer.initiator||peer.pc.current_remote_description().is_none()||peer.pc.signaling_state()!=SignalingState::Stable{return false;}
    let sender=if key.1{peer.screen_sender.as_ref()}else{peer.camera_sender.as_ref()};
    let Some(track)=sender.and_then(|s|s.track())else{peer.requested_video_track=None;return false;};
    let track_id=track.id();
    let missing=peer.pc.transceivers().iter().any(|t|t.mid().is_none()&&t.sender().track().is_some_and(|s|s.id()==track_id));
    if !missing{peer.requested_video_track=None;return false;}
    if peer.requested_video_track.as_deref()!=Some(track_id.as_str()){
        send(tx,ctx,key,&peer.connection,json!({"type":"transceiverRequest","transceiverRequest":{"kind":"video","init":{"direction":"recvonly"}}}));
        peer.requested_video_track=Some(track_id);
    }
    true
}
fn ice_config(ice:space::IceServers)->RtcConfiguration{
    let ice_servers=ice.servers.into_iter().take(16).filter_map(|s|{
        let urls=s.urls.into_iter().take(16).filter(|u|u.len()<=1024&&["stun:","stuns:","turn:","turns:"].iter().any(|prefix|u.starts_with(prefix))).collect::<Vec<_>>();
        if urls.is_empty(){return None;}
        if s.credential_type.as_deref().is_some_and(|t|t!="password"){return None;}
        Some(IceServer{urls,username:s.username.unwrap_or_default(),password:s.credential.unwrap_or_default()})
    }).collect();
    let mut config=RtcConfiguration::default();config.ice_servers=ice_servers;config
}
fn send(tx:&mpsc::Sender<Update>,ctx:&egui::Context,key:&Key,connection:&str,value:Value){
    media::emit(tx,ctx,Update::Signal{receiver:key.0.clone(),screen:key.1,signal:space::WebRtcSignal{connection_id:connection.to_owned(),signal:value.to_string()}});
}
fn peer(device:&Device,config:&RtcConfiguration,key:&Key,connection:String,name:String,initiator:bool,camera:Option<&MediaStreamTrack>,screen:Option<&MediaStreamTrack>,callbacks:&mpsc::Sender<Callback>)->Result<Peer>{
    let pc=device.factory.create_peer_connection(config.clone()).map_err(|_|"Connexion WebRTC indisponible.")?;
    let stream=Uuid::new_v4().to_string();
    let mut screen_sender=None;let mut camera_sender=None;let mut audio_sender=None;
    if key.1{
        // A receiving-only screen connection must not announce an empty outgoing track.
        if let Some(track)=screen{screen_sender=Some(pc.add_track(track.clone(),&[stream.clone()]).map_err(|_|"Piste écran indisponible.")?);}
    }else{
        audio_sender=Some(pc.add_track(device.audio.clone(),&[stream.clone()]).map_err(|_|"Piste audio indisponible.")?);
        if let Some(track)=camera{
            camera_sender=Some(pc.add_track(track.clone(),&[stream.clone()]).map_err(|_|"Piste caméra indisponible.")?);
        }else if initiator{
            // Advertise the ability to receive video without publishing an empty
            // camera. The browser can send video even if our camera stays off.
            add_receive_video(&pc)?;
        }
    }
    let epoch=Uuid::new_v4();
    let (k,c,tx)=(key.clone(),epoch,callbacks.clone());
    pc.on_ice_candidate(Some(Box::new(move|candidate|{
        let _=tx.try_send(Callback::Ice(k.clone(),c.clone(),json!({"type":"candidate","candidate":{"candidate":candidate.candidate(),"sdpMid":candidate.sdp_mid(),"sdpMLineIndex":candidate.sdp_mline_index()}})));
    })));
    let (k,c,tx)=(key.clone(),epoch,callbacks.clone());
    pc.on_track(Some(Box::new(move|event|{
        if let MediaStreamTrack::Video(video)=event.track{let _=tx.try_send(Callback::Video(k.clone(),c.clone(),video));}
    })));
    let (k,c,tx)=(key.clone(),epoch,callbacks.clone());
    pc.on_data_channel(Some(Box::new(move|channel|{watch_channel(&channel,&k,c,&tx);let _=tx.try_send(Callback::Channel(k.clone(),c,channel));})));
    let (k,c,tx)=(key.clone(),epoch,callbacks.clone());
    pc.on_connection_state_change(Some(Box::new(move|state|{
        if matches!(state,PeerConnectionState::Failed|PeerConnectionState::Closed){let _=tx.try_send(Callback::Closed(k.clone(),c.clone()));}
    })));
    let mut channels=vec![];
    if initiator{match pc.create_data_channel(&uuid::Uuid::new_v4().to_string(),DataChannelInit::default()){Ok(c)=>{watch_channel(&c,key,epoch,callbacks);channels.push(c);},Err(_)=>{pc.close();return Err("Canal WebRTC indisponible.".into());}}}
    Ok(Peer{pc,connection,epoch,remote_session:None,screen_sender,camera_sender,audio_sender,viewer:None,applied_encoding:None,stream_id:stream,remote_camera:None,requested_video_track:None,remote_receiving:false,name,initiator,candidates:vec![],channels,dirty:!initiator&&!key.1&&camera.is_some()})
}
// The SDK's legacy defaults set offer_to_receive_* to false (not unset).
// That turns receive-only transceivers inactive during create_offer, including
// the very m-line requested by a peer trying to re-enable their camera.
// Keep inbound video enabled, and audio on ordinary conversation peers only.
fn offer_options(screen:bool)->OfferOptions{
    OfferOptions{offer_to_receive_audio:(!screen).into(),offer_to_receive_video:true.into(),..OfferOptions::default()}
}
async fn offer(p:&mut Peer,key:&Key,tx:&mpsc::Sender<Update>,ctx:&egui::Context)->Result<()>{
    if p.pc.signaling_state()!=SignalingState::Stable{p.dirty=true;return Ok(());}
    let desc=p.pc.create_offer(offer_options(key.1)).await.map_err(|_|"Offre WebRTC refusée.")?;
    let sdp=desc.to_string();
    p.pc.set_local_description(desc).await.map_err(|_|"Description WebRTC refusée.")?;
    send(tx,ctx,key,&p.connection,json!({"type":"offer","sdp":sdp}));p.dirty=false;Ok(())
}
async fn signal(p:&mut Peer,key:&Key,message:space::WebRtcSignal,tx:&mpsc::Sender<Update>,ctx:&egui::Context)->Result<()>{
    if message.connection_id!=p.connection||message.signal.len()>256*1024{return Ok(());}
    let value:Value=serde_json::from_str(&message.signal).map_err(|_|"Signal WebRTC invalide.")?;
    match value.get("type").and_then(Value::as_str){
        Some("offer"|"answer")=>{
            let is_offer=value["type"]=="offer";
            if (is_offer&&p.pc.signaling_state()!=SignalingState::Stable)||(!is_offer&&p.pc.signaling_state()==SignalingState::Stable){return Ok(());}
            let sdp=value["sdp"].as_str().ok_or("Description WebRTC manquante.")?;
            let desc=SessionDescription::parse(sdp,if is_offer{SdpType::Offer}else{SdpType::Answer}).map_err(|_|"Description WebRTC invalide.")?;
            p.pc.set_remote_description(desc).await.map_err(|_|"Description WebRTC distante refusée.")?;
            p.remote_session=sdp_session(sdp).map(str::to_owned);p.applied_encoding=None;
            for candidate in p.candidates.drain(..){let _=p.pc.add_ice_candidate(candidate).await;}
            if is_offer{
                let desc=p.pc.create_answer(AnswerOptions::default()).await.map_err(|_|"Réponse WebRTC refusée.")?;
                let sdp=desc.to_string();
                p.pc.set_local_description(desc).await.map_err(|_|"Description WebRTC locale refusée.")?;
                send(tx,ctx,key,&p.connection,json!({"type":"answer","sdp":sdp}));
            }
            let requested=request_missing_video(p,key,tx,ctx);
            if p.dirty{
                if p.initiator{offer(p,key,tx,ctx).await?;}
                else{p.dirty=false;if !requested{send(tx,ctx,key,&p.connection,json!({"type":"renegotiate","renegotiate":true}));}}
            }
        }
        Some("candidate")=>{
            let c=&value["candidate"];
            let Some(sdp)=c["candidate"].as_str() else{return Ok(())};
            let index=c["sdpMLineIndex"].as_i64().unwrap_or(0);
            if !(0..=32).contains(&index)||sdp.len()>8192{return Ok(());}
            let candidate=IceCandidate::parse(c["sdpMid"].as_str().unwrap_or(""),index as i32,sdp).map_err(|_|"Candidat ICE invalide.")?;
            if p.pc.current_remote_description().is_some(){let _=p.pc.add_ice_candidate(candidate).await;}
            else if p.candidates.len()<MAX_CANDIDATES{p.candidates.push(candidate);}
        }
        _=>{
            if p.initiator{
                // The browser may add a new camera/audio track after an earlier
                // m-line stopped. Create the requested receive section before
                // offering, not an identical SDP that can never carry it.
                if let Some(kind)=requested_media(&value,key.1){add_receive_media(&p.pc,kind)?;offer(p,key,tx,ctx).await?;}
                else if value.get("renegotiate").and_then(Value::as_bool)==Some(true){offer(p,key,tx,ctx).await?;}
            }
        }
    }
    Ok(())
}
fn frame_key(k:&Key)->String{format!("p2p:{}:{}",k.0,if k.1{"screen"}else{"video"})}
fn remove_video(key:&Key,videos:&mut BTreeMap<Key,VideoTask>,frames:&Frames,ctx:&egui::Context){
    videos.remove(key);media::clear_frame(frames,&frame_key(key),ctx);
}
fn remove(key:&Key,peers:&mut BTreeMap<Key,Peer>,videos:&mut BTreeMap<Key,VideoTask>,frames:&Frames,_tx:&mpsc::Sender<Update>,ctx:&egui::Context){
    peers.remove(key);remove_video(key,videos,frames,ctx);
}
fn remote_stopped(key:&Key,peers:&mut BTreeMap<Key,Peer>,videos:&mut BTreeMap<Key,VideoTask>,frames:&Frames,ctx:&egui::Context){
    if !key.1{return;}
    remove_video(key,videos,frames,ctx);
    let no_local=peers.get_mut(key).is_some_and(|p|{p.remote_receiving=false;p.screen_sender.is_none()});
    // A bidirectional screen connection stays alive for the share we are still sending.
    if no_local{peers.remove(key);}
}
async fn renegotiate(peer:&mut Peer,key:&Key,tx:&mpsc::Sender<Update>,ctx:&egui::Context){
    if peer.initiator{if let Err(e)=offer(peer,key,tx,ctx).await{media::emit(tx,ctx,Update::Error(e));}}
    else if !request_missing_video(peer,key,tx,ctx){send(tx,ctx,key,&peer.connection,json!({"type":"renegotiate","renegotiate":true}));}
}
// The sender must be removed (not merely disabled): the remote WebRTC
// MediaStream then loses its video track and the browser unmounts the tile.
fn change_camera_sender(peer:&mut Peer,track:Option<&MediaStreamTrack>)->Result<bool>{
    // If removal failed and a fresh camera has since been opened, never
    // leave the disabled track from the previous activation attached.
    if let (Some(sender),Some(track))=(peer.camera_sender.as_ref(),track){
        if sender.track().as_ref().is_none_or(|old|old.id()!=track.id()){
            peer.pc.remove_track(sender.clone()).map_err(|_|"Ancienne piste caméra impossible à retirer.")?;
            peer.camera_sender=None;
        }
    }
    match (peer.camera_sender.as_ref(),track){
        (None,Some(track))=>{
            let sender=peer.pc.add_track(track.clone(),&[peer.stream_id.clone()]).map_err(|_|"Ajout de la caméra refusé.")?;
            peer.camera_sender=Some(sender);peer.reset_encoding();Ok(true)
        }
        (Some(sender),None)=>{
            peer.pc.remove_track(sender.clone()).map_err(|_|"Retrait de la caméra refusé.")?;
            peer.camera_sender=None;peer.requested_video_track=None;peer.reset_encoding();Ok(true)
        }
        _=>Ok(false)
    }
}
async fn sync_cameras(camera:Option<&VideoPublication>,peers:&mut BTreeMap<Key,Peer>,tx:&mpsc::Sender<Update>,ctx:&egui::Context){
    for (key,peer) in peers.iter_mut().filter(|(k,_)|!k.1){
        match change_camera_sender(peer,camera.map(|c|&c.track)){
            Ok(true)=>renegotiate(peer,key,tx,ctx).await,
            Ok(false)=>{},
            Err(e)=>media::emit(tx,ctx,Update::Error(e)),
        }
    }
}
// on_track alone is insufficient: this SDK does not expose on_remove_track.
// Reconcile the negotiated receive direction after SDP changes, including
// camera removal and a replacement track with a different id.
fn receives_video(direction:Option<RtpTransceiverDirection>)->bool{
    matches!(direction,Some(RtpTransceiverDirection::RecvOnly|RtpTransceiverDirection::SendRecv))
}
fn sync_remote_camera(key:&Key,peer:&mut Peer,videos:&mut BTreeMap<Key,VideoTask>,frames:&Frames,focus:&Focus,ctx:&egui::Context){
    if key.1||peer.pc.signaling_state()!=SignalingState::Stable||peer.pc.current_remote_description().is_none(){return;}
    let incoming=peer.pc.transceivers().into_iter().filter(|t|receives_video(t.current_direction())).find_map(|t|{
        match t.receiver().track(){Some(MediaStreamTrack::Video(track))=>Some(track),_=>None}
    });
    let wanted=incoming.as_ref().map(|t|t.id());
    if wanted!=peer.remote_camera||wanted.is_none()&&videos.contains_key(key){
        remove_video(key,videos,frames,ctx);peer.remote_camera=wanted.clone();
    }
    if let Some(track)=incoming{
        if videos.get(key).is_some_and(|task|!task.is_finished()){return;}
        if videos.keys().filter(|k|!k.1).count()>=4&&!videos.contains_key(key){return;}
        let meta=VideoMeta{name:peer.name.clone(),owner:Some(key.0.clone()),screen_target:None};
        videos.insert(key.clone(),VideoTask::start(track,frame_key(key),meta,frames.clone(),focus.clone(),ctx.clone(),false));
    }
}
async fn stop_screens(peers:&mut BTreeMap<Key,Peer>,videos:&mut BTreeMap<Key,VideoTask>,frames:&Frames,tx:&mpsc::Sender<Update>,ctx:&egui::Context){
    let keys=peers.keys().filter(|k|k.1).cloned().collect::<Vec<_>>();
    for key in keys{
        let mut close=false;
        if let Some(p)=peers.get_mut(&key){
            if let Some(sender)=p.screen_sender.take(){
                p.requested_video_track=None;p.reset_encoding();
                for channel in &p.channels{if channel.state()==DataChannelState::Open{let _=channel.send(b"{\"type\":\"stream_stopped\"}",false);}}
                let _=p.pc.remove_track(sender);
                if p.remote_receiving{renegotiate(p,&key,tx,ctx).await;}else{close=true;}
            }
        }
        if close{remove(&key,peers,videos,frames,tx,ctx);}
    }
    media::clear_frame(frames,"local-screen",ctx);
}
// Keep the negotiated microphone sender and stream ID while muting. As in
// replaceTrack(null) on the browser, this lets the encoder stop without an
// offer/answer round trip; the platform recorder is stopped separately.
fn sync_microphone(peer:&Peer,device:&Device,on:bool){
    if peer.pc.signaling_state()!=SignalingState::Stable||peer.pc.current_remote_description().is_none(){return;}
    let Some(sender)=peer.audio_sender.as_ref()else{return;};
    if sender.track().is_some()!=on{let _=sender.set_track(on.then(||device.audio.clone()));}
}
fn apply_encoding(sender:&RtpSender,plan:EncodingPlan)->bool{
    let mut parameters=sender.parameters();
    if parameters.encodings.is_empty(){return false;}
    for encoding in &mut parameters.encodings{
        encoding.active=plan.active;
        if plan.active{
            encoding.max_bitrate=Some(plan.bitrate);
            encoding.max_framerate=Some(f64::from(plan.fps));
            encoding.scale_resolution_down_by=Some(plan.scale);
        }
    }
    sender.set_parameters(parameters).is_ok()
}
fn sync_encoding(peer:&mut Peer,publication:Option<&VideoPublication>,screen:bool){
    if peer.pc.signaling_state()!=SignalingState::Stable||peer.pc.current_remote_description().is_none(){return;}
    let Some(publication)=publication else{return;};
    let Some(sender)=(if screen{peer.screen_sender.as_ref()}else{peer.camera_sender.as_ref()})else{return;};
    if sender.track().is_none_or(|t|t.id()!=publication.track.id()){return;}
    let dimensions=publication.capture.dimensions();if dimensions.0==0||dimensions.1==0{return;}
    // Older clients may never send resolution reports. Keep the chosen
    // send quality as a fallback instead of permanently blurring their view.
    let viewer=peer.viewer.unwrap_or(ViewerDisplay{width:dimensions.0,height:dimensions.1,max_bitrate:0});
    let plan=viewer.plan(dimensions,publication.quality,screen);
    // Reapply after negotiations or dimension changes; failed parameter
    // updates are retried on the next tick, without changing capture state.
    if peer.applied_encoding!=Some(plan)&&apply_encoding(sender,plan){peer.applied_encoding=Some(plan);}
}
fn channel_message(peer:&Peer,value:&Value){
    let message=value.to_string();
    for channel in &peer.channels{if channel.state()==DataChannelState::Open&&channel.buffered_amount()<8192{let _=channel.send(message.as_bytes(),false);}}
}
fn report(peer:&Peer,quality:Option<Resolution>){
    let (width,height)=quality.map(Resolution::dimensions).unwrap_or((0,0));let max_bitrate=quality.map(Resolution::bitrate).unwrap_or(0);
    channel_message(peer,&json!({"type":"resolution","width":width,"height":height,"maxBitrate":max_bitrate}));
    if let Some(plan)=peer.applied_encoding{channel_message(peer,&json!({"type":"encoding","expectedFps":plan.fps}));}
}
async fn add_screen(device:&Device,track:&MediaStreamTrack,config:&RtcConfiguration,key:Key,connection:String,name:String,peers:&mut BTreeMap<Key,Peer>,callback:&mpsc::Sender<Callback>,tx:&mpsc::Sender<Update>,ctx:&egui::Context){
    if let Some(p)=peers.get_mut(&key){
        if p.screen_sender.is_none(){
            if let Ok(sender)=p.pc.add_track(track.clone(),&[Uuid::new_v4().to_string()]){
                p.screen_sender=Some(sender);p.reset_encoding();renegotiate(p,&key,tx,ctx).await;
            }
        }
        return;
    }
    if peers.keys().filter(|k|k.1).count()>=MAX_SCREEN_PEERS{return;}
    if let Ok(mut p)=peer(device,config,&key,connection,name,true,None,Some(track),callback){
        if offer(&mut p,&key,tx,ctx).await.is_ok(){peers.insert(key,p);}
    }
}
async fn receive_signal(device:&Device,config:&RtcConfiguration,key:Key,msg:space::WebRtcSignal,sharing:Option<&VideoPublication>,peers:&mut BTreeMap<Key,Peer>,videos:&mut BTreeMap<Key,VideoTask>,pending:&mut PendingSignals,frames:&Frames,focus:&Focus,callback:&mpsc::Sender<Callback>,tx:&mpsc::Sender<Update>,ctx:&egui::Context){
    if key.1{
        // A browser reuses the conversation connectionId on every share.
        // The SDP origin identifies a newly created peer, not a renegotiation.
        if let Some(origin)=new_offer_session(&msg){
            let base=peers.get(&(key.0.clone(),false)).filter(|p|p.connection==msg.connection_id).map(|p|p.name.clone());
            if let Some(name)=base{
                let replace=peers.get(&key).is_some_and(|p|p.remote_session.as_ref().is_some_and(|old|old!=&origin)||p.connection!=msg.connection_id);
                if replace{remove(&key,peers,videos,frames,tx,ctx);}
                if !peers.contains_key(&key)&&peers.keys().filter(|k|k.1).count()<MAX_SCREEN_PEERS{
                    if let Ok(p)=peer(device,config,&key,msg.connection_id.clone(),name,false,None,sharing.map(|p|&p.track),callback){peers.insert(key.clone(),p);}
                }
            }
        }
    }
    if let Some(p)=peers.get_mut(&key).filter(|p|p.connection==msg.connection_id){
        if let Err(e)=signal(p,&key,msg,tx,ctx).await{media::emit(tx,ctx,Update::Error(e));}
        // Screen ICE may have arrived ahead of the offer which created this peer.
        if key.1{for early in pending.take(&key,&p.connection){if let Err(e)=signal(p,&key,early,tx,ctx).await{media::emit(tx,ctx,Update::Error(e));}}}
        else{sync_remote_camera(&key,p,videos,frames,focus,ctx);}
    }else{pending.push(key,msg);}
}

pub(crate) async fn run(ice:space::IceServers,mut commands:mpsc::Receiver<Command>,mut cancel:watch::Receiver<bool>,frames:Frames,focus:Focus,tx:mpsc::Sender<Update>,ctx:egui::Context)->Result<()>{
    let device=Device::new()?;let config=ice_config(ice);
    let inputs=(0..device.factory.recording_devices().max(0) as u16).map(|i|device.factory.recording_device_name(i)).collect();
    let outputs=(0..device.factory.playout_devices().max(0) as u16).map(|i|device.factory.playout_device_name(i)).collect();
    media::emit(&tx,&ctx,Update::Ready(inputs,outputs));
    let (callback,mut events)=mpsc::channel(256);
    let mut peers=BTreeMap::<Key,Peer>::new();
    let mut pending=PendingSignals::default();
    let mut videos=BTreeMap::<Key,VideoTask>::new();
    let mut camera:Option<VideoPublication>=None;let mut screen:Option<VideoPublication>=None;
    let mut retries=BTreeMap::<String,Instant>::new();
    let mut state=State::default();let mut tick=tokio::time::interval(Duration::from_secs(1));
    loop{
        tokio::select!{
            _=cancel.changed()=>break,
            _=tick.tick()=>{
                if camera.as_ref().is_some_and(|c|!c.capture.alive.load(Ordering::Acquire)){
                    camera=None;state.camera=false;media::clear_frame(&frames,"local-camera",&ctx);media::emit(&tx,&ctx,Update::State(state));
                }
                // Also retry a failed sender transition without touching audio.
                sync_cameras(camera.as_ref(),&mut peers,&tx,&ctx).await;
                if screen.as_ref().is_some_and(|c|!c.capture.alive.load(Ordering::Acquire)){screen=None;stop_screens(&mut peers,&mut videos,&frames,&tx,&ctx).await;state.screen=false;media::emit(&tx,&ctx,Update::State(state));}
                videos.retain(|_,task|!task.is_finished());pending.prune();
                for (key,peer) in &mut peers{
                    sync_remote_camera(key,peer,&mut videos,&frames,&focus,&ctx);
                    request_missing_video(peer,key,&tx,&ctx);
                    if !key.1{sync_microphone(peer,&device,state.mic);}
                    sync_encoding(peer,if key.1{screen.as_ref()}else{camera.as_ref()},key.1);
                    report(peer,media::receive_request(&focus,&frame_key(key),key.1));
                }
            }
            command=commands.recv()=>{
                let Some(command)=command else{break;};
                match command{
                    Command::Peer(Instruction::Start{user,name,connection,initiator})=>{
                        if user.is_empty()||user.len()>512||connection.is_empty()||connection.len()>512{continue;}
                        let key=(user.clone(),false);
                        if peers.get(&key).is_some_and(|p|p.connection==connection){continue;}
                        remove(&key,&mut peers,&mut videos,&frames,&tx,&ctx);
                        remove(&(user.clone(),true),&mut peers,&mut videos,&frames,&tx,&ctx);
                        if peers.keys().filter(|k|!k.1).count()>=MAX_PEERS{continue;}
                        match peer(&device,&config,&key,connection.clone(),name.clone(),initiator,camera.as_ref().map(|c|&c.track),None,&callback){
                            Ok(mut p)=>{
                                if initiator{if let Err(e)=offer(&mut p,&key,&tx,&ctx).await{media::emit(&tx,&ctx,Update::Error(e));continue;}}
                                peers.insert(key.clone(),p);
                                pending.discard(&user,Some(&connection));
                                for msg in pending.take(&key,&connection){
                                    receive_signal(&device,&config,key.clone(),msg,screen.as_ref(),&mut peers,&mut videos,&mut pending,&frames,&focus,&callback,&tx,&ctx).await;
                                }
                                let screen_key=(user.clone(),true);
                                for msg in pending.take(&screen_key,&connection){
                                    receive_signal(&device,&config,screen_key.clone(),msg,screen.as_ref(),&mut peers,&mut videos,&mut pending,&frames,&focus,&callback,&tx,&ctx).await;
                                }
                                if let Some(publication)=screen.as_ref(){add_screen(&device,&publication.track,&config,(user,true),connection,name,&mut peers,&callback,&tx,&ctx).await;}
                            }
                            Err(e)=>media::emit(&tx,&ctx,Update::Error(e)),
                        }
                    }
                    Command::Peer(Instruction::Signal{user,signal:msg,screen:is_screen})=>{
                        receive_signal(&device,&config,(user,is_screen),msg,screen.as_ref(),&mut peers,&mut videos,&mut pending,&frames,&focus,&callback,&tx,&ctx).await;
                    }
                    Command::Peer(Instruction::Disconnect(user))=>{
                        pending.discard(&user,None);retries.remove(&user);for kind in [false,true]{remove(&(user.clone(),kind),&mut peers,&mut videos,&frames,&tx,&ctx);}
                    }
                    Command::Mic(on)=>{if state.mic!=on{state.mic=device.microphone(on);}for p in peers.values(){sync_microphone(p,&device,state.mic);}if on&&!state.mic{media::emit(&tx,&ctx,Update::Error("Microphone indisponible.".into()));}}
                    Command::Camera(Some(index)) if camera.is_none()=>{
                        let quality=media::quality(&focus).send_camera;
                        let result=tokio::select!{_=cancel.changed()=>break,r=capture::Capture::start_preview(capture::Kind::Camera(index,quality),Some((frames.clone(),focus.clone(),ctx.clone())))=>r};
                        match result{
                            Ok(c)=>{
                                let track=MediaStreamTrack::Video(device.factory.create_video_track(&format!("camera-{}",Uuid::new_v4()),c.source.clone()));
                                camera=Some(VideoPublication{track,capture:c,quality});state.camera=true;
                                media::emit(&tx,&ctx,Update::State(state));
                                sync_cameras(camera.as_ref(),&mut peers,&tx,&ctx).await;
                            },Err(e)=>{media::clear_frame(&frames,"local-camera",&ctx);media::emit(&tx,&ctx,Update::Error(e));}
                        }
                    }
                    Command::Camera(None)=>{
                        camera=None;state.camera=false;media::clear_frame(&frames,"local-camera",&ctx);media::emit(&tx,&ctx,Update::State(state));
                        sync_cameras(None,&mut peers,&tx,&ctx).await;
                    }
                    Command::Screen(Some(selection)) if screen.is_none()=>{
                        let quality=media::quality(&focus).send_screen;
                        let result=tokio::select!{_=cancel.changed()=>break,r=capture::Capture::start_preview(capture::Kind::Screen(selection,quality),Some((frames.clone(),focus.clone(),ctx.clone())))=>r};
                        match result{
                            Ok(c)=>{
                                let track=MediaStreamTrack::Video(device.factory.create_video_track(&format!("screen-{}",Uuid::new_v4()),c.source.clone()));
                                screen=Some(VideoPublication{track:track.clone(),capture:c,quality});state.screen=true;
                                let base=peers.iter().filter(|(k,_)|!k.1).map(|(k,p)|((k.0.clone(),true),p.connection.clone(),p.name.clone())).collect::<Vec<_>>();
                                for (key,connection,name) in base{add_screen(&device,&track,&config,key,connection,name,&mut peers,&callback,&tx,&ctx).await;}
                            }
                            Err(e)=>media::emit(&tx,&ctx,Update::Error(e)),
                        }
                    }
                    Command::Screen(None)=>{
                        screen=None;state.screen=false;
                        stop_screens(&mut peers,&mut videos,&frames,&tx,&ctx).await;
                    }
                    Command::Scan(window)=>{let list=tokio::task::spawn_blocking(move||capture::screen_sources(window)).await.unwrap_or_default();media::emit(&tx,&ctx,Update::Sources(list));}
                    Command::Input(i)=>{let was=state.mic;device.microphone(false);if !device.factory.set_recording_device(i as u16){media::emit(&tx,&ctx,Update::Error("Microphone indisponible.".into()));}state.mic=was&&device.microphone(true);for p in peers.values(){sync_microphone(p,&device,state.mic);}}
                    Command::Output(i)=>{let _=device.factory.stop_playout();if !device.factory.set_playout_device(i as u16){media::emit(&tx,&ctx,Update::Error("Sortie indisponible.".into()));}let _=device.factory.init_playout();let _=device.factory.start_playout();}
                    _=>{}
                }
                media::emit(&tx,&ctx,Update::State(state));
            }
            event=events.recv()=>{
                let Some(event)=event else{break;};
                match event{
                    Callback::Ice(key,epoch,value)=>{if let Some(p)=peers.get(&key).filter(|p|p.epoch==epoch){send(&tx,&ctx,&key,&p.connection,value);}}
                    Callback::Channel(key,epoch,channel)=>{if let Some(p)=peers.get_mut(&key).filter(|p|p.epoch==epoch){if p.channels.len()<2{p.channels.push(channel);}else{channel.close();}}}
                    Callback::Viewer(key,epoch,viewer)=>{if let Some(p)=peers.get_mut(&key).filter(|p|p.epoch==epoch){p.viewer=Some(viewer);}}
                    Callback::ScreenStopped(key,epoch)=>{if peers.get(&key).is_some_and(|p|p.epoch==epoch){remote_stopped(&key,&mut peers,&mut videos,&frames,&ctx);}}
                    Callback::Video(key,epoch,video)=>{
                        if let Some(p)=peers.get_mut(&key).filter(|p|p.epoch==epoch){
                            if !key.1{sync_remote_camera(&key,p,&mut videos,&frames,&focus,&ctx);continue;}
                            p.remote_receiving=true;
                            if videos.keys().filter(|k|k.1==key.1).count()>=4&&!videos.contains_key(&key){continue;}
                            // A new track on the same connection replaces the previous decoder.
                            if videos.contains_key(&key){remove_video(&key,&mut videos,&frames,&ctx);}
                            let name=if key.1{format!("{} · écran",p.name)}else{p.name.clone()};
                            let meta=VideoMeta{name,owner:Some(key.0.clone()),screen_target:key.1.then(||key.0.clone())};
                            let task=VideoTask::start(video,frame_key(&key),meta,frames.clone(),focus.clone(),ctx.clone(),false);
                            videos.insert(key,task);
                        }
                    }
                    Callback::Closed(key,epoch)=>{if let Some(id)=peers.get(&key).filter(|p|p.epoch==epoch).map(|p|p.connection.clone()){
                        remove(&key,&mut peers,&mut videos,&frames,&tx,&ctx);
                        if !key.1 && retries.get(&key.0).is_none_or(|t|t.elapsed()>Duration::from_secs(30)){
                            retries.insert(key.0.clone(),Instant::now());
                            media::emit(&tx,&ctx,Update::Restart{user:key.0,connection:Some(id)});
                        }
                    }}
                }
            }
        }
        if *cancel.borrow(){break;}
    }
    device.microphone(false);drop(camera);drop(screen);
    drop(videos);drop(peers);
    Ok(())
}
#[cfg(test)]
mod tests{
    #[test]fn early_signals_are_replayed_only_for_matching_connection(){
        let mut pending=super::PendingSignals::default();let key=("alice".into(),false);
        for id in ["old","new","new"]{pending.push(key.clone(),crate::space::WebRtcSignal{signal:"{}".into(),connection_id:id.into()});}
        pending.discard("alice",Some("new"));
        assert!(pending.take(&key,"old").is_empty());
        assert_eq!(pending.take(&key,"new").len(),2);
        assert!(pending.entries.is_empty());assert_eq!(pending.bytes,0);
    }
    #[test]fn stopped_message_only_accepts_actual_stop(){assert!(super::stopped_message(&serde_json::json!({"type":"stream_stopped"})));assert!(!super::stopped_message(&serde_json::json!({"type":"resolution"})));assert!(super::media_message(b"invalid").is_none());}
    #[test]fn viewer_reports_are_bounded_and_validate_dimensions(){
        use super::*;
        let parsed=ViewerDisplay::parse(&json!({"type":"resolution","width":320.5,"height":180,"maxBitrate":999999999})).unwrap();
        assert_eq!(parsed,ViewerDisplay{width:321,height:180,max_bitrate:Resolution::P2160.bitrate()});
        for invalid in [json!({"type":"resolution","width":-1,"height":180}),json!({"type":"resolution","width":"640","height":360}),json!({"type":"resolution","width":640,"height":360,"maxBitrate":-100}),json!({"type":"encoding","width":640,"height":360})]{assert!(ViewerDisplay::parse(&invalid).is_none());}
        assert!(media_message(&vec![b' ';4097]).is_none());
    }
    #[test]fn viewer_specific_encoding_fits_quality_and_bandwidth(){
        use super::*;
        let small=ViewerDisplay{width:320,height:180,max_bitrate:250_000}.plan((1920,1080),Resolution::P1080,true);
        assert_eq!(small,EncodingPlan{active:true,scale:6.0,bitrate:250_000,fps:10});
        let large=ViewerDisplay{width:3840,height:2160,max_bitrate:0}.plan((1280,720),Resolution::P720,false);
        assert_eq!(large,EncodingPlan{active:true,scale:1.0,bitrate:2_000_000,fps:15});
        let square=ViewerDisplay{width:640,height:640,max_bitrate:0}.plan((1024,768),Resolution::P1080,false);
        assert_eq!(square.scale,1.6);assert!(square.bitrate<=Resolution::P720.bitrate());
        let hidden=ViewerDisplay{width:0,height:0,max_bitrate:0}.plan((1920,1080),Resolution::P1080,true);
        assert!(!hidden.active);assert_eq!(hidden.fps,0);
        assert!(ViewerDisplay::default().plan((1920,1080),Resolution::P1080,true).active);
    }
    #[test]fn sdp_session_distinguishes_restarts_not_renegotiation(){
        assert_eq!(super::sdp_session("v=0\r\no=- 100 2 IN IP4 127.0.0.1\r\n"),Some("100"));
        assert_eq!(super::sdp_session("v=0\r\no=- 100 3 IN IP4 127.0.0.1\r\n"),Some("100"));
        assert_eq!(super::sdp_session("v=0\r\no=- 200 1 IN IP4 127.0.0.1\r\n"),Some("200"));
    }
    #[test]fn transceiver_requests_are_limited_to_expected_media(){
        use super::*;
        assert!(matches!(requested_media(&json!({"transceiverRequest":{"kind":"video"}}),true),Some(MediaType::Video)));
        assert!(matches!(requested_media(&json!({"transceiverRequest":{"kind":"audio"}}),false),Some(MediaType::Audio)));
        assert!(requested_media(&json!({"transceiverRequest":{"kind":"audio"}}),true).is_none());
        assert!(requested_media(&json!({"transceiverRequest":{"kind":"application"}}),false).is_none());
    }
    #[test]fn receive_direction_only_includes_inbound_media(){
        use super::{receives_video,RtpTransceiverDirection::*};
        assert!(receives_video(Some(RecvOnly)));assert!(receives_video(Some(SendRecv)));
        assert!(!receives_video(Some(SendOnly)));assert!(!receives_video(Some(Inactive)));assert!(!receives_video(None));
    }
    #[tokio::test]
    async fn camera_sender_can_be_removed_and_readded_without_closing_peer(){
        use super::*;
        use livekit::webrtc::video_source::{VideoResolution,native::NativeVideoSource};
        async fn exchange(a:&PeerConnection,b:&PeerConnection){
            let offer=a.create_offer(offer_options(false)).await.unwrap();let sdp=offer.to_string();
            a.set_local_description(offer).await.unwrap();b.set_remote_description(SessionDescription::parse(&sdp,SdpType::Offer).unwrap()).await.unwrap();
            let answer=b.create_answer(AnswerOptions::default()).await.unwrap();let sdp=answer.to_string();
            b.set_local_description(answer).await.unwrap();a.set_remote_description(SessionDescription::parse(&sdp,SdpType::Answer).unwrap()).await.unwrap();
        }
        fn receives(pc:&PeerConnection)->bool{pc.transceivers().iter().any(|t|receives_video(t.current_direction())&&matches!(t.receiver().track(),Some(MediaStreamTrack::Video(_))))}
        let factory=PeerConnectionFactory::default();
        let (tx,mut rx)=mpsc::channel(8);let ctx=egui::Context::default();let key=("other".into(),false);
        for initiator in [true,false]{
            let pc=factory.create_peer_connection(RtcConfiguration::default()).unwrap();
            let other=factory.create_peer_connection(RtcConfiguration::default()).unwrap();
            add_receive_video(if initiator{&pc}else{&other}).unwrap();
            let mut p=Peer{pc,connection:"test".into(),epoch:Uuid::new_v4(),remote_session:None,screen_sender:None,camera_sender:None,audio_sender:None,viewer:None,applied_encoding:None,stream_id:"test-stream".into(),remote_camera:None,requested_video_track:None,remote_receiving:false,name:"test".into(),initiator,candidates:vec![],channels:vec![],dirty:false};
            if initiator{exchange(&p.pc,&other).await;}else{exchange(&other,&p.pc).await;}
            assert!(!receives(&other));
            for i in 0..2{
                let source=NativeVideoSource::new(VideoResolution{width:320,height:240},false);
                let track=MediaStreamTrack::Video(factory.create_video_track(&format!("test-camera-{initiator}-{i}"),source));
                assert!(change_camera_sender(&mut p,Some(&track)).unwrap());
                assert!(!change_camera_sender(&mut p,Some(&track)).unwrap());
                if initiator{exchange(&p.pc,&other).await;}else{
                    // The actual non-initiator signaling request is consumed by
                    // the offerer to supply a new m-line if one is needed.
                    if request_missing_video(&mut p,&key,&tx,&ctx){
                        let Update::Signal{signal,..}=rx.try_recv().unwrap()else{panic!("missing transceiver request")};
                        assert!(request_missing_video(&mut p,&key,&tx,&ctx));assert!(rx.try_recv().is_err());
                        let request:Value=serde_json::from_str(&signal.signal).unwrap();
                        add_receive_media(&other,requested_media(&request,false).unwrap()).unwrap();
                    }
                    exchange(&other,&p.pc).await;
                }
                assert!(receives(&other),"camera not negotiated; initiator={initiator} cycle={i}; offerer={:?}; answerer={:?}",other.transceivers().iter().map(|t|(t.mid(),t.direction(),t.current_direction())).collect::<Vec<_>>(),p.pc.transceivers().iter().map(|t|(t.mid(),t.direction(),t.current_direction())).collect::<Vec<_>>());
                // Exercise the real libwebrtc RTP sender after negotiation:
                // changing bitrate, pausing and resuming must not remove its m-line.
                let sender=p.camera_sender.as_ref().unwrap();
                let small=ViewerDisplay{width:160,height:120,max_bitrate:250_000}.plan((320,240),Resolution::P480,false);
                assert!(apply_encoding(sender,small),"could not adapt negotiated sender");
                let applied=sender.parameters();assert!(applied.encodings.iter().all(|e|e.active&&e.max_bitrate==Some(250_000)));
                let hidden=ViewerDisplay{width:0,height:0,max_bitrate:0}.plan((320,240),Resolution::P480,false);
                assert!(apply_encoding(sender,hidden));assert!(sender.parameters().encodings.iter().all(|e|!e.active));
                let full=ViewerDisplay{width:640,height:480,max_bitrate:0}.plan((320,240),Resolution::P480,false);
                assert!(apply_encoding(sender,full));assert!(sender.parameters().encodings.iter().all(|e|e.active));
                assert!(receives(&other));assert_eq!(p.pc.signaling_state(),SignalingState::Stable);
                assert!(change_camera_sender(&mut p,None).unwrap());
                assert!(p.camera_sender.is_none());assert!(!change_camera_sender(&mut p,None).unwrap());
                if initiator{exchange(&p.pc,&other).await;}else{exchange(&other,&p.pc).await;}
                assert!(!receives(&other),"camera remained negotiated; initiator={initiator} cycle={i}");
                assert_eq!(p.pc.signaling_state(),SignalingState::Stable);
            }
            other.close();
        }
    }
    #[test]fn ice_does_not_accept_http(){let config=super::ice_config(crate::space::IceServers{servers:vec![crate::space::IceServer{urls:vec!["http://example.org".into()],..Default::default()}]});assert!(config.ice_servers.is_empty());}
}
