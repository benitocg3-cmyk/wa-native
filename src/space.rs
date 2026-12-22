//! Native wire model and state machine for server-authorized conversation spaces.
//! Schema numbers follow the public WorkAdventure 1.36.1 wire contract.
use crate::protocol::{CharacterTexture, Empty, ErrorText, Out};
use prost::Message;
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, PartialEq, Message)]
pub struct Request {
    #[prost(string, tag="1")] pub name:String,
    #[prost(string, repeated, tag="2")] pub properties:Vec<String>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Name {
    #[prost(string, tag="1")] pub name:String,
}
#[derive(Clone, PartialEq, Message)]
pub struct Query {
    #[prost(int32, tag="1")] pub id:i32,
    #[prost(oneof="QueryKind",tags="5,6,7,8,9,13,14,15,16,17,18,19,23,25")] pub kind:Option<QueryKind>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum QueryKind {
    #[prost(message,tag="5")] DirectoryRooms(Empty),
    #[prost(message,tag="7")] DirectorySearch(crate::directory::Text),
    #[prost(message,tag="8")] DirectoryMember(crate::directory::Text),
    #[prost(message,tag="6")] ScriptEvent(crate::protocol::SendScriptEvent),
    #[prost(message,tag="9")] Ice(Empty),
    #[prost(message,tag="13")] MatrixEnter(Name),
    #[prost(message, tag="14")] Join(Join),
    #[prost(message, tag="15")] Leave(Name),
    #[prost(message,tag="16")] MapStorageJwt(Empty),
    #[prost(message,tag="25")] Meeting(crate::meeting::Query),
    #[prost(message,tag="17")] RecordingList(crate::recordings::ListQuery),
    #[prost(message,tag="18")] RecordingDelete(crate::recordings::DeleteQuery),
    #[prost(message,tag="19")] RecordingSigned(crate::recordings::SignedQuery),
    #[prost(message,tag="23")] RecordingThumbnails(crate::recordings::ThumbnailsQuery),
}
#[derive(Clone, PartialEq, Message)]
pub struct Join {
    #[prost(string, tag="1")] pub name:String,
    #[prost(int32, tag="2")] pub filter:i32,
    #[prost(string, repeated, tag="3")] pub properties:Vec<String>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Answer {
    #[prost(int32, tag="1")] pub id:i32,
    #[prost(oneof="AnswerKind",tags="2,7,8,9,10,11,15,16,17,18,19,20,21,24,26")] pub kind:Option<AnswerKind>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum AnswerKind {
    #[prost(message,tag="7")] DirectoryRooms(crate::directory::Rooms),
    #[prost(message,tag="9")] DirectorySearch(crate::directory::Members),
    #[prost(message,tag="10")] DirectoryMember(crate::directory::MemberAnswer),
    #[prost(message,tag="8")] ScriptEvent(Empty),
    #[prost(message,tag="11")] Ice(IceServers),
    #[prost(message,tag="2")] Error(ErrorText),
    #[prost(message,tag="15")] MatrixEntered(Empty),
    #[prost(message,tag="16")] Join(Joined),
    #[prost(message,tag="17")] Leave(Empty),
    #[prost(message,tag="18")] MapStorageJwt(StorageJwt),
    #[prost(message,tag="26")] Meeting(Empty),
    #[prost(message,tag="19")] RecordingList(crate::recordings::ListAnswer),
    #[prost(message,tag="20")] RecordingDelete(crate::recordings::DeleteAnswer),
    #[prost(message,tag="21")] RecordingSigned(crate::recordings::SignedAnswer),
    #[prost(message,tag="24")] RecordingThumbnails(crate::recordings::ThumbnailsAnswer),
}
#[derive(Clone,PartialEq,Message)]
pub struct StorageJwt{#[prost(string,tag="1")] pub jwt:String}
#[derive(Clone, PartialEq, Message)]
pub struct Joined { #[prost(string,tag="1")] pub self_id:String }
#[derive(Clone, PartialEq, Message)]
pub struct IceServers { #[prost(message,repeated,tag="1")] pub servers:Vec<IceServer> }
#[derive(Clone, PartialEq, Message)]
pub struct IceServer {
    #[prost(string,repeated,tag="1")] pub urls:Vec<String>,
    #[prost(string,optional,tag="2")] pub username:Option<String>,
    #[prost(string,optional,tag="3")] pub credential:Option<String>,
    #[prost(string,optional,tag="4")] pub credential_type:Option<String>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Filter { #[prost(message,optional,tag="1")] pub name:Option<Name> }
#[derive(Clone, PartialEq, Message)]
pub struct User {
    #[prost(string,tag="1")] pub id:String,
    #[prost(string,tag="2")] pub name:String,
    #[prost(message,repeated,tag="5")] pub textures:Vec<CharacterTexture>,
    #[prost(int32,tag="7")] pub availability:i32,
    #[prost(bool,tag="11")] pub camera:bool,
    #[prost(bool,tag="12")] pub microphone:bool,
    #[prost(bool,tag="13")] pub screen:bool,
    #[prost(string,repeated,tag="10")] pub tags:Vec<String>,
    #[prost(bool,tag="14")] pub megaphone:bool,
    #[prost(string,tag="16")] pub uuid:String,
    #[prost(bool,tag="19")] pub attendees:bool,
}
#[derive(Clone, PartialEq, Message)]
pub struct UserChange {
    #[prost(string,tag="1")] pub name:String,
    #[prost(message,optional,tag="2")] pub user:Option<User>,
    #[prost(message,optional,tag="4")] pub mask:Option<FieldMask>,
}
#[derive(Clone, PartialEq, Message)]
pub struct FieldMask { #[prost(string,repeated,tag="1")] pub paths:Vec<String> }
#[derive(Clone, PartialEq, Message)]
pub struct Users {
    #[prost(string,tag="1")] pub name:String,
    #[prost(message,repeated,tag="2")] pub users:Vec<User>,
}
#[derive(Clone, PartialEq, Message)]
pub struct UserLeft {
    #[prost(string,tag="1")] pub name:String,
    #[prost(string,tag="2")] pub id:String,
}
#[derive(Clone, PartialEq, Message)]
pub struct PublicOut {
    #[prost(string,tag="1")] pub name:String,
    #[prost(message,optional,tag="2")] pub event:Option<PublicEvent>,
}
#[derive(Clone, PartialEq, Message)]
pub struct PublicIn {
    #[prost(string,tag="1")] pub name:String,
    #[prost(message,optional,tag="2")] pub event:Option<PublicEvent>,
    #[prost(string,tag="3")] pub sender:String,
}
#[derive(Clone, PartialEq, Message)]
pub struct PublicEvent {
    #[prost(oneof="PublicKind",tags="1,2,3,4,5,6")] pub kind:Option<PublicKind>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum PublicKind {
    #[prost(message,tag="3")] MuteEveryoneAudio(Empty),
    #[prost(message,tag="4")] MuteEveryoneVideo(Empty),
    #[prost(message,tag="1")] Chat(Chat),
    #[prost(message,tag="2")] Typing(Typing),
    #[prost(message,tag="5")] Reaction(Reaction),
    #[prost(message,tag="6")] Annotation(crate::annotation::Event),
}
#[derive(Clone, PartialEq, Message)]
pub struct Chat {
    #[prost(string,tag="1")] pub text:String,
    #[prost(message,repeated,tag="2")] pub textures:Vec<CharacterTexture>,
    #[prost(string,optional,tag="3")] pub sender_name:Option<String>,
    #[prost(string,optional,tag="4")] pub id:Option<String>,
    #[prost(message,optional,tag="5")] pub quote:Option<Quote>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Quote {
    #[prost(string,tag="1")] pub id:String,
    #[prost(string,tag="2")] pub excerpt:String,
    #[prost(string,optional,tag="3")] pub sender:Option<String>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Typing {
    #[prost(bool,tag="1")] pub typing:bool,
    #[prost(message,repeated,tag="2")] pub textures:Vec<CharacterTexture>,
    #[prost(string,optional,tag="3")] pub sender_name:Option<String>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Reaction {
    #[prost(string,tag="1")] pub message_id:String,
    #[prost(string,tag="2")] pub emoji:String,
    #[prost(bool,tag="3")] pub added:bool,
}
#[derive(Clone, PartialEq, Message)]
pub struct PrivateIn {
    #[prost(string,tag="1")] pub name:String,
    #[prost(string,tag="2")] pub receiver:String,
    #[prost(message,optional,tag="3")] pub sender:Option<User>,
    #[prost(message,optional,tag="4")] pub event:Option<PrivateEvent>,
}
#[derive(Clone, PartialEq, Message)]
pub struct PrivateEvent {
    #[prost(oneof="PrivateKind",tags="1,2,3,4,6,8,9,10,11,12,13,14,16,17,18,20,21")] pub kind:Option<PrivateKind>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum PrivateKind {
    #[prost(message,tag="1")] MuteVideo(Mute),
    #[prost(message,tag="2")] MuteAudio(Mute),
    #[prost(message,tag="3")] Kick(Empty),
    #[prost(message,tag="20")] Block(Empty),
    #[prost(message,tag="21")] Unblock(Empty),
    #[prost(message,tag="4")] WebRtcStart(WebRtcStart),
    #[prost(message,tag="6")] WebRtcSignal(WebRtcSignal),
    #[prost(message,tag="8")] ScreenSignal(WebRtcSignal),
    #[prost(message,tag="9")] WebRtcDisconnect(WebRtcDisconnect),
    #[prost(message,tag="10")] Strategy(Strategy),
    #[prost(message,tag="11")] Switch(Strategy),
    #[prost(message,tag="12")] Finalize(Strategy),
    #[prost(message,tag="13")] LiveKit(LiveKitInvitation),
    #[prost(message,tag="14")] LiveKitDisconnect(Empty),
    #[prost(message,tag="16")] RosterAdd(UserChange),
    #[prost(message,tag="17")] RosterUpdate(UserChange),
    #[prost(message,tag="18")] RosterRemove(UserLeft),
}
#[derive(Clone, PartialEq, Message)]
pub struct Mute { #[prost(bool,tag="1")] pub force:bool }
#[derive(Clone, PartialEq, Message)]
pub struct PrivateOut {
    #[prost(string,tag="1")] pub name:String,
    #[prost(string,tag="2")] pub receiver:String,
    #[prost(message,optional,tag="4")] pub event:Option<PrivateEvent>,
}
#[derive(Clone, PartialEq, Message)]
pub struct BackOut {
    #[prost(string,tag="1")] pub name:String,
    #[prost(message,optional,tag="2")] pub event:Option<BackEvent>,
}
#[derive(Clone, PartialEq, Message)]
pub struct BackEvent {
    #[prost(message,optional,tag="2")] pub restart:Option<MediaRestart>,
    #[prost(message,optional,tag="3")] pub microphone:Option<MicPublished>
}
#[derive(Clone, PartialEq, Message)]
pub struct MediaRestart {
    #[prost(string,optional,tag="1")] pub user_id:Option<String>,
    #[prost(string,optional,tag="2")] pub connection_id:Option<String>,
}
#[derive(Clone, PartialEq, Message)]
pub struct MicPublished {
    #[prost(string,tag="1")] pub sid:String,
    #[prost(string,tag="2")] pub language:String,
    #[prost(string,tag="3")] pub noise_suppression:String,
}
#[derive(Clone, PartialEq, Message)]
pub struct Strategy { #[prost(string,tag="1")] pub strategy:String }
#[derive(Clone, PartialEq, Message)]
pub struct WebRtcStart {
    #[prost(string,tag="1")] pub user_id:String,
    #[prost(bool,tag="3")] pub initiator:bool,
    #[prost(string,tag="4")] pub connection_id:String,
}
#[derive(Clone, PartialEq, Message)]
pub struct WebRtcSignal {
    #[prost(string,tag="2")] pub signal:String,
    #[prost(string,tag="3")] pub connection_id:String,
}
#[derive(Clone, PartialEq, Message)]
pub struct WebRtcDisconnect { #[prost(string,tag="1")] pub user_id:String }
#[derive(Clone, PartialEq, Message)]
pub struct LiveKitInvitation {
    #[prost(string,tag="1")] pub token:String,
    #[prost(string,tag="2")] pub server_url:String,
}

// Join/leave replies are correlated independently of WebSocket nonces.
// A leave arriving during an in-flight join is completed after the join reply.
// Only server-requested or explicitly authorized areas are joined.
const MAX_SPACES:usize=24;
#[derive(Clone)]
enum Pending { Join(String), Leave(String), Kind(String) }
struct Wanted{properties:Vec<String>,filter:i32,kind:&'static str}

#[derive(Default)]
pub struct Tracker {
    next_id:i32,
    wanted:BTreeMap<String,Wanted>,
    joined:BTreeMap<String,String>,
    pending:BTreeMap<i32,Pending>,
}
#[derive(Default)]
pub struct Transition {
    pub outgoing:Vec<Out>,
    pub opened:Option<(String,String,&'static str)>,
    pub closed:Option<String>,
    pub error:Option<String>,
}
impl Tracker {
    fn query(&mut self, pending:Pending, kind:QueryKind)->Out {
        self.next_id=if self.next_id>=899_999_999{1}else{self.next_id+1};
        while self.pending.contains_key(&self.next_id) { self.next_id=if self.next_id>=899_999_999{1}else{self.next_id+1}; }
        self.pending.insert(self.next_id,pending);
        Out::Query(Query{id:self.next_id,kind:Some(kind)})
    }
    fn reconcile(&mut self,name:&str)->Vec<Out>{
        if self.pending.values().any(|entry|match entry {Pending::Join(n)|Pending::Leave(n)=>n==name,Pending::Kind(_)=>false}) { return vec![]; }
        match (self.wanted.get(name), self.joined.contains_key(name)) {
            (Some(wanted),false)=>{
                let join=Join{name:name.to_owned(),filter:wanted.filter,properties:wanted.properties.clone()};
                vec![self.query(Pending::Join(name.to_owned()),QueryKind::Join(join))]
            }
            (None,true)=>{
                let name=Name{name:name.to_owned()};
                let filter=Out::RemoveFilter(Filter{name:Some(name.clone())});
                vec![filter,self.query(Pending::Leave(name.name.clone()),QueryKind::Leave(name))]
            }
            _=>vec![],
        }
    }
    pub fn request(&mut self,r:Request)->Vec<Out>{self.request_with(r,0,"bubble")}
    pub fn request_with(&mut self,r:Request,filter:i32,kind:&'static str)->Vec<Out>{
        if r.name.is_empty() || r.name.len()>1024 || (!self.wanted.contains_key(&r.name) && self.wanted.len()>=MAX_SPACES) || self.pending.len()>=MAX_SPACES*2 {return vec![];}
        if !matches!((filter,kind),(0,"bubble"|"area")|(1|2,"speaker_zone"|"megaphone")){return vec![];}
        if self.wanted.get(&r.name).is_some_and(|w|w.filter!=filter){return vec![];}
        self.wanted.insert(r.name.clone(),Wanted{properties:r.properties.into_iter().filter(|s|s.len()<=128).take(64).collect(),filter,kind});
        self.reconcile(&r.name)
    }
    pub fn leave(&mut self,name:&str)->Vec<Out>{
        self.wanted.remove(name);
        self.pending.retain(|_,p|!matches!(p,Pending::Kind(n) if n==name));
        self.reconcile(name)
    }
    pub fn active(&self,name:&str)->Option<&str>{
        self.joined.get(name).filter(|_|self.wanted.contains_key(name)).map(String::as_str)
    }
    pub fn joining(&self,name:&str)->bool{
        self.wanted.contains_key(name)&&self.pending.values().any(|entry|matches!(entry,Pending::Join(n) if n==name))
    }
    pub fn broadcast_filter(&self,name:&str)->Option<i32>{self.active(name)?;self.wanted.get(name).map(|w|w.filter).filter(|f|*f!=0)}
    pub fn answer(&mut self,a:Answer)->Transition{
        let Some(pending)=self.pending.remove(&a.id) else{return Transition::default()};
        let mut t=Transition::default();
        match (pending,a.kind) {
            (Pending::Join(name),Some(AnswerKind::Join(joined)))=>{
                self.joined.insert(name.clone(),joined.self_id.clone());
                if let Some(kind)=self.wanted.get(&name).map(|w|w.kind){
                    t.outgoing.push(Out::AddFilter(Filter{name:Some(Name{name:name.clone()})}));
                    t.outgoing.push(self.query(Pending::Kind(name.clone()),QueryKind::Meeting(crate::meeting::Query{room:name.clone(),query:Some(crate::meeting::StateQuery{action:Some(crate::meeting::Action::SetKind(crate::meeting::SetKind{kind:kind.into()}))})})));
                    t.opened=Some((name,joined.self_id,kind));
                }else{t.outgoing.extend(self.reconcile(&name));}
            }
            (Pending::Leave(name),Some(AnswerKind::Leave(_)))=>{
                self.joined.remove(&name);
                t.closed=Some(name.clone());
                t.outgoing.extend(self.reconcile(&name));
            }
            (Pending::Kind(_),_)=>{},
            (Pending::Join(name)|Pending::Leave(name),_)=>{
                self.wanted.remove(&name);
                self.joined.remove(&name);
                t.closed=Some(name);
                t.error=Some("Le serveur a refusé la conversation.".into());
            }
        }
        t
    }
    pub fn destroy(&mut self,name:&str){
        self.wanted.remove(name);
        self.joined.remove(name);
        self.pending.retain(|_,p|match p {Pending::Join(n)|Pending::Leave(n)|Pending::Kind(n)=>n!=name});
    }
}

// Bounded view state, retained only for current spaces; no fake global chat.
#[derive(Clone)]
pub struct Line {
    pub id:String,pub sender:String,pub text:String,pub quote:Option<Quote>,
    pub mine:bool,pub reactions:BTreeMap<String,Vec<String>>,
}
const CONVERSATION_BYTES:usize=512*1024;
const REACTION_BYTES:usize=16*1024;
impl Line{
    fn reactions_bytes(&self)->usize{self.reactions.iter().map(|(key,users)|key.capacity()+64+users.capacity()*std::mem::size_of::<String>()+users.iter().map(String::capacity).sum::<usize>()).sum()}
    fn retained_bytes(&self)->usize{std::mem::size_of::<Self>()+self.id.capacity()+self.sender.capacity()+self.text.capacity()+self.quote.as_ref().map_or(0,|q|q.id.capacity()+q.excerpt.capacity()+q.sender.as_ref().map_or(0,String::capacity))+self.reactions_bytes()}
}
#[derive(Default)]
pub struct Conversation {
    pub self_id:String,
    pub bubble:bool,
    pub users:BTreeMap<String,User>,
    pub messages:VecDeque<Line>,
    pub typing:BTreeMap<String,std::time::Instant>,
}
impl Conversation {
    fn trim_messages(&mut self){
        let mut bytes=self.messages.iter().map(Line::retained_bytes).sum::<usize>();
        while self.messages.len()>200||bytes>CONVERSATION_BYTES{
            if let Some(old)=self.messages.pop_front(){bytes=bytes.saturating_sub(old.retained_bytes());}else{break;}
        }
    }
    pub fn insert(&mut self, sender:String, c:Chat)->bool{
        let id=c.id.unwrap_or_else(||uuid::Uuid::new_v4().to_string());
        if id.len()>128 || self.messages.iter().any(|m|m.id==id){return false;}
        let name=self.users.get(&sender).map(|u|u.name.clone()).or(c.sender_name).unwrap_or_else(||"Participant".into());
        self.messages.push_back(Line{id,sender:name.chars().take(100).collect(),text:c.text.chars().take(4000).collect(),quote:c.quote.map(|q|Quote{id:q.id.chars().take(128).collect(),excerpt:q.excerpt.chars().take(300).collect(),sender:q.sender.map(|s|s.chars().take(100).collect())}),mine:sender==self.self_id,reactions:BTreeMap::new()});
        self.trim_messages();
        true
    }
    pub fn reaction(&mut self,sender:String,r:Reaction){
        if r.emoji.len()>64||sender.len()>512{return;}
        if let Some(line)=self.messages.iter_mut().find(|m|m.id==r.message_id){
            if r.added&&(line.reactions_bytes()+sender.capacity()+r.emoji.capacity()+256>REACTION_BYTES || (line.reactions.len()>=32&&!line.reactions.contains_key(&r.emoji))){return;}
            let users=line.reactions.entry(r.emoji.clone()).or_default();
            if r.added && users.len()<100 && !users.contains(&sender){users.push(sender);}
            else if !r.added{users.retain(|s|s!=&sender);}
            if users.is_empty(){line.reactions.remove(&r.emoji);}
        }
        self.trim_messages();
    }
    pub fn change(&mut self,change:UserChange){
        let Some(user)=change.user else{return};
        if let Some(current)=self.users.get_mut(&user.id){
            if let Some(mask)=change.mask{
                for field in mask.paths {
                    match field.as_str(){
                        "name"=>current.name=user.name.clone(),
                        "characterTextures"|"character_textures"=>current.textures=user.textures.clone(),
                        "availabilityStatus"|"availability_status"=>current.availability=user.availability,
                        "cameraState"|"camera_state"=>current.camera=user.camera,
                        "microphoneState"|"microphone_state"=>current.microphone=user.microphone,
                        "screenSharingState"|"screen_sharing_state"=>current.screen=user.screen,
                        "tags"=>current.tags=user.tags.clone(),
                        "megaphoneState"|"megaphone_state"=>current.megaphone=user.megaphone,
                        "uuid"=>current.uuid=user.uuid.clone(),
                        "attendeesState"|"attendees_state"=>current.attendees=user.attendees,
                        _=>{}
                    }
                }
            }else{*current=user;}
        }else if self.users.len()<512{self.users.insert(user.id.clone(),user);}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn leave_during_join_is_not_reopened(){
        let mut t=Tracker::default();
        let sent=t.request(Request{name:"bubble".into(),properties:vec![]});
        let Out::Query(q)=&sent[0] else{panic!("missing query")};
        assert!(t.leave("bubble").is_empty());
        let reply=t.answer(Answer{id:q.id,kind:Some(AnswerKind::Join(Joined{self_id:"me".into()}))});
        assert!(reply.opened.is_none());
        assert!(matches!(reply.outgoing.as_slice(),[Out::RemoveFilter(_),Out::Query(_)]));
        assert!(t.active("bubble").is_none());
    }
    #[test] fn conversation_payload_is_bounded(){
        let mut room=Conversation::default();
        for n in 0..200{room.insert("u".into(),Chat{id:Some(n.to_string()),text:"🧪".repeat(4000),..Default::default()});}
        assert!(room.messages.iter().map(Line::retained_bytes).sum::<usize>()<=CONVERSATION_BYTES);
        assert_eq!(room.messages.back().unwrap().id,"199");
    }
    #[test] fn join_adds_filter_and_message_ids_are_unique(){
        let mut t=Tracker::default();
        let sent=t.request(Request{name:"bubble".into(),properties:vec![]});
        let Out::Query(q)=&sent[0] else{panic!("missing query")};
        let reply=t.answer(Answer{id:q.id,kind:Some(AnswerKind::Join(Joined{self_id:"me".into()}))});
        assert!(matches!(reply.outgoing.as_slice(),[Out::AddFilter(_),Out::Query(_)]));
        assert_eq!(t.active("bubble"),Some("me"));
        let mut room=Conversation{self_id:"me".into(),..Default::default()};
        let chat=Chat{text:"Bonjour".into(),id:Some("a".into()),..Default::default()};
        room.insert("me".into(),chat.clone());room.insert("me".into(),chat);
        assert_eq!(room.messages.len(),1);assert!(room.messages[0].mine);
    }
}
