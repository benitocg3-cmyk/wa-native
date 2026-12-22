//! Transient, native notification sounds and proximity membership feedback.
//! Audio is synthesized locally; at most one short-lived playback worker exists.
use crate::{preferences::BubbleSound,space};
use eframe::egui;
use std::{collections::{BTreeMap,VecDeque},sync::{Arc,Mutex},time::{Duration,Instant}};

#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]
pub enum Cue{Enter,Leave,Invite}
struct Tone{cue:Cue,style:BubbleSound,volume:f32,output:Option<String>}
#[derive(Default)]
struct Queue{running:bool,pending:VecDeque<Tone>,last:BTreeMap<Cue,Instant>}
#[derive(Default)]
pub struct Sounds{queue:Arc<Mutex<Queue>>}
impl Sounds{
    pub fn play(&self,cue:Cue,style:BubbleSound,volume:f32,output:Option<&str>){
        if style==BubbleSound::Off||!volume.is_finite()||volume<=0.{return;}
        let now=Instant::now();
        let launch={
            let Ok(mut q)=self.queue.lock()else{return;};
            let debounce=if cue==Cue::Invite{Duration::from_secs(2)}else{Duration::from_millis(650)};
            if q.last.get(&cue).is_some_and(|at|now.saturating_duration_since(*at)<debounce)||q.pending.len()>=4{return;}
            q.last.insert(cue,now);q.pending.push_back(Tone{cue,style,volume:volume.clamp(0.,1.),output:output.map(str::to_owned)});
            if q.running{false}else{q.running=true;true}
        };
        if !launch{return;}
        let queue=self.queue.clone();
        let _=std::thread::Builder::new().name("wa-alert".into()).spawn(move||loop{
            let next={
                let Ok(mut q)=queue.lock()else{return;};
                if let Some(tone)=q.pending.pop_front(){tone}else{q.running=false;return;}
            };
            playback(next);
        }).map_err(|_|{if let Ok(mut q)=self.queue.lock(){q.running=false;q.pending.clear();}});
    }
    pub fn clear(&self){if let Ok(mut q)=self.queue.lock(){q.pending.clear();q.last.clear();}}
}
fn playback(tone:Tone){
    use rodio::{cpal::{self,traits::{HostTrait,DeviceTrait}},OutputStreamBuilder,Sink,buffer::SamplesBuffer};
    let selected=tone.output.as_deref().and_then(|name|cpal::default_host().output_devices().ok()?.find(|device|device.name().ok().as_deref()==Some(name)));
    // Fall back to the OS default if the saved device was removed or cannot be opened.
    let stream=selected.and_then(|device|OutputStreamBuilder::from_device(device).ok()?.open_stream().ok())
        .or_else(||OutputStreamBuilder::open_default_stream().ok());
    if let Some(stream)=stream{
        let sink=Sink::connect_new(stream.mixer());
        let samples=samples(tone.cue,tone.style,tone.volume);
        let duration=Duration::from_secs_f32(samples.len() as f32/44100.);
        sink.append(SamplesBuffer::new(1,44100,samples));
        // A bounded wait avoids keeping an audio device open indefinitely after disconnect.
        std::thread::sleep(duration+Duration::from_millis(100));
    }
}
/// Short original waveforms with an attack/release envelope (no borrowed audio assets).
fn samples(cue:Cue,style:BubbleSound,volume:f32)->Vec<f32>{
    let notes:&[(f32,usize)]=match (cue,style){
        (Cue::Invite,_)=>&[(660.,100),(0.,40),(880.,100),(0.,30),(1046.,150)],
        (Cue::Enter,BubbleSound::Soft)=>&[(440.,110),(587.,150)],
        (Cue::Leave,BubbleSound::Soft)=>&[(587.,110),(440.,150)],
        (Cue::Enter,_)=>&[(523.,95),(0.,25),(784.,145)],
        (Cue::Leave,_)=>&[(784.,95),(0.,25),(523.,145)],
    };
    let mut result=Vec::new();
    for &(hz,ms) in notes{
        let n=44100*ms/1000;let fade=441usize;
        for i in 0..n{
            let envelope=(i.min(n-1-i) as f32/fade as f32).min(1.);
            let phase=(i as f32/44100.)*hz*std::f32::consts::TAU;
            let wave=if hz==0.{0.}else if style==BubbleSound::Soft{phase.sin()}else{0.85*phase.sin()+0.15*(phase*2.).sin()};
            result.push(wave*envelope*0.25*volume);
        }
    }
    result
}

#[derive(Default)]
struct Membership{previous:BTreeMap<String,String>}
struct Delta{arrivals:Vec<String>,departures:Vec<String>,before:usize,after:usize}
impl Membership{
    fn reconcile(&mut self,rooms:&BTreeMap<String,space::Conversation>)->Delta{
        // A stable SpaceUserId identifies an instance, even if a bubble is merged.
        // Changes to name, mic/camera or duplicate roster snapshots are not joins.
        let current=rooms.values().filter(|room|room.bubble)
            .flat_map(|room|room.users.values().filter(move |u|u.id!=room.self_id&&!u.id.is_empty()))
            .take(128).map(|u|{
                let mut name:String=u.name.chars().filter(|c|!c.is_control()).take(60).collect();
                if name.trim().is_empty(){name="Un participant".into();}
                (u.id.clone(),name)
            }).collect::<BTreeMap<_,_>>();
        let arrivals=current.iter().filter(|(id,_)|!self.previous.contains_key(*id)).map(|(_,n)|n.clone()).collect();
        let departures=self.previous.iter().filter(|(id,_)|!current.contains_key(*id)).map(|(_,n)|n.clone()).collect();
        let delta=Delta{arrivals,departures,before:self.previous.len(),after:current.len()};self.previous=current;delta
    }
}
fn names(list:&[String])->String{
    let mut text=list.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if list.len()>3{text.push_str(&format!(" et {} autre(s)",list.len()-3));}text
}
#[derive(Default)]
pub struct Notifications{
    membership:Membership,sounds:Sounds,
    toast:Option<(String,Instant)>,busy:Option<String>,
}
impl Notifications{
    pub fn clear(&mut self){
        self.membership=Membership::default();self.toast=None;self.busy=None;self.sounds.clear();
    }
    pub fn ring(&self,volume:f32,output:Option<&str>){self.sounds.play(Cue::Invite,BubbleSound::Chime,volume,output);}
    pub fn preview(&self,style:BubbleSound,volume:f32,output:Option<&str>){self.sounds.play(Cue::Enter,style,volume,output);}
    /// Returns true only for newly arrived peers (for taskbar/dock attention).
    pub fn observe(&mut self,rooms:&BTreeMap<String,space::Conversation>,status:i32,style:BubbleSound,volume:f32,output:Option<&str>)->bool{
        let delta=self.membership.reconcile(rooms);
        if delta.after==0||status!=8{self.busy=None;}
        // DND and silent availability suppress transient audible and visual notifications,
        // but roster state is still reconciled so old peers are never announced later.
        if matches!(status,2|6|9|10|13){self.toast=None;return false;}
        if delta.arrivals.is_empty()&&delta.departures.is_empty(){return false;}
        let mut lines=Vec::new();
        if !delta.arrivals.is_empty(){
            let people=names(&delta.arrivals);
            if status==8{self.busy=Some(format!("{people} souhaite discuter avec toi."));}
            lines.push(if delta.before==0{format!("Conversation avec {people}")}else{format!("{people} {}",if delta.arrivals.len()==1{"rejoint la conversation"}else{"rejoignent la conversation"})});
            if delta.before==0||delta.after<=4{self.sounds.play(Cue::Enter,style,volume,output);}
        }
        if !delta.departures.is_empty(){
            let people=names(&delta.departures);
            lines.push(if delta.after==0{"Conversation terminée".into()}else{format!("{people} {}",if delta.departures.len()==1{"quitte la conversation"}else{"quittent la conversation"})});
            if delta.after==0||delta.before<=4{self.sounds.play(Cue::Leave,style,volume,output);}
        }
        self.toast=Some((lines.join("\n"),Instant::now()+Duration::from_secs(5)));
        !delta.arrivals.is_empty()
    }
    /// Visual toast never changes the map layout. Busy presence requires a deliberate answer.
    pub fn ui(&mut self,ctx:&egui::Context)->bool{
        let mut accept=false;let mut dismiss=false;
        if let Some(message)=&self.busy{
            egui::Window::new("Conversation de proximité").id(egui::Id::new("busy-bubble-invite"))
                .anchor(egui::Align2::RIGHT_TOP,egui::vec2(-16.,54.)).collapsible(false).resizable(false).default_width(255.).show(ctx,|ui|{
                    ui.label(message);ui.small("Ton statut est Occupé.");
                    ui.horizontal(|ui|{
                        accept=ui.button("Accepter").clicked();
                        dismiss=ui.button("Ignorer").clicked();
                    });
                });
        }else if let Some((text,until))=&self.toast{
            if Instant::now()<*until{
                ctx.request_repaint_after(until.saturating_duration_since(Instant::now()));
                egui::Window::new("Proximité").id(egui::Id::new("bubble-notice"))
                    .anchor(egui::Align2::RIGHT_BOTTOM,egui::vec2(-12.,-12.)).collapsible(false).resizable(false).title_bar(false).default_width(235.).show(ctx,|ui|{
                        ui.horizontal_wrapped(|ui|{ui.label(text);dismiss=ui.small_button("×").clicked();});
                    });
            }else{dismiss=true;}
        }
        if accept||dismiss{self.busy=None;self.toast=None;}
        accept
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn membership_ignores_self_duplicate_snapshots_and_media_changes(){
        let mut tracker=Membership::default();
        let mut room=space::Conversation{bubble:true,self_id:"me".into(),..Default::default()};
        room.users.insert("me".into(),space::User{id:"me".into(),..Default::default()});
        let mut rooms=BTreeMap::from([("bubble".into(),room)]);
        assert!(tracker.reconcile(&rooms).arrivals.is_empty());
        rooms.get_mut("bubble").unwrap().users.insert("peer".into(),space::User{id:"peer".into(),name:"Alice".into(),..Default::default()});
        assert_eq!(tracker.reconcile(&rooms).arrivals,vec!["Alice"]);
        rooms.get_mut("bubble").unwrap().users.get_mut("peer").unwrap().microphone=true;
        assert!(tracker.reconcile(&rooms).arrivals.is_empty());
        rooms.clear();assert_eq!(tracker.reconcile(&rooms).departures,vec!["Alice"]);
        assert!(tracker.reconcile(&rooms).departures.is_empty());
    }
    #[test]fn synthesized_cues_are_short_and_distinct(){
        let enter=samples(Cue::Enter,BubbleSound::Chime,0.7);
        let leave=samples(Cue::Leave,BubbleSound::Chime,0.7);let invite=samples(Cue::Invite,BubbleSound::Chime,0.7);
        assert!(enter.len()<44100&&invite.len()<44100);assert_ne!(enter,leave);assert_ne!(enter,invite);
        assert_eq!(enter[0],0.);assert_eq!(*enter.last().unwrap(),0.);
    }
}
