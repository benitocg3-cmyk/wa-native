//! Independently written, deliberately small WA wire adapter.
//! Field numbers refer to the public wire contract of v1.36.1. No upstream
//! source file or generated SDK is included. Unknown fields are skipped.
use prost::Message;
use crate::space;

#[derive(Clone, Copy, PartialEq, Message)]
pub struct Position {
    #[prost(int32, tag = "1")] pub x: i32,
    #[prost(int32, tag = "2")] pub y: i32,
    #[prost(int32, tag = "3")] pub direction: i32,
    #[prost(bool, tag = "4")] pub moving: bool,
}
#[derive(Clone, Copy, PartialEq, Message)]
pub struct View {
    #[prost(int32, tag = "1")] pub left: i32,
    #[prost(int32, tag = "2")] pub top: i32,
    #[prost(int32, tag = "3")] pub right: i32,
    #[prost(int32, tag = "4")] pub bottom: i32,
}
#[derive(Clone, PartialEq, Message)]
pub struct Empty {}
#[derive(Clone, PartialEq, Message)]
pub struct Join {
    #[prost(message, optional, tag = "1")] pub position: Option<Position>,
    #[prost(message, optional, tag = "2")] pub viewport: Option<View>,
    #[prost(string, tag = "3")] pub name: String,
    #[prost(int32, tag = "6")] pub availability: i32,
}
#[derive(Clone, PartialEq, Message)]
pub struct Move {
    #[prost(message, optional, tag = "1")] pub position: Option<Position>,
    #[prost(message, optional, tag = "2")] pub viewport: Option<View>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Outbound {
    #[prost(uint32, tag = "1")] pub nonce: u32,
    #[prost(message, optional, tag = "2")] pub payload: Option<Client>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Client {
    #[prost(oneof = "Out", tags = "1, 2, 6, 13, 14, 20, 21, 24, 25, 26, 30, 43, 44, 45, 47")] pub kind: Option<Out>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Out {
    #[prost(message, tag = "1")] Join(Join),
    #[prost(message, tag = "2")] Move(Move),
    #[prost(message, tag = "6")] Details(Details),
    #[prost(message, tag = "13")] Emote(EmotePrompt),
    #[prost(message,tag="14")] Variable(Variable),
    #[prost(message, tag = "20")] Query(space::Query),
    #[prost(message, tag = "21")] Pong(Empty),
    #[prost(message,tag="24")] MapEdit(crate::mapedit::Edit),
    #[prost(message, tag = "25")] AddFilter(space::Filter),
    #[prost(message, tag = "26")] RemoveFilter(space::Filter),
    #[prost(message,tag="30")] MediaState(space::UserChange),
    #[prost(message, tag = "43")] Public(space::PublicOut),
    #[prost(message,tag="44")] Private(space::PrivateOut),
    #[prost(message,tag="45")] MatrixLeave(space::Name),
    #[prost(message,tag="47")] Back(space::BackOut),
}

#[derive(Clone, PartialEq, Message)]
pub struct Inbound {
    #[prost(uint32, tag = "1")] pub nonce: u32,
    #[prost(message, optional, tag = "2")] pub payload: Option<Server>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Server {
    #[prost(oneof = "In", tags = "1, 2, 3, 4, 10, 20, 24, 26, 28, 31, 33, 34, 41, 42")] pub kind: Option<In>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum In {
    #[prost(message, tag = "1")] Batch(Batch),
    #[prost(message, tag = "2")] Error(ErrorText),
    #[prost(message, tag = "3")] Connected(crate::mapedit::Connected),
    #[prost(message, tag = "4")] Joined(Joined),
    #[prost(message, tag = "10")] Teleport(Teleport),
    #[prost(message, tag = "20")] Expired(Empty),
    #[prost(message, tag = "24")] InvalidAvatar(Empty),
    #[prost(message, tag = "26")] Rejected(ErrorScreen),
    #[prost(message, tag = "28")] Answer(space::Answer),
    #[prost(message, tag = "31")] MoveTo(MoveTo),
    #[prost(message, tag = "33")] JoinSpace(space::Request),
    #[prost(message, tag = "34")] LeaveSpace(space::Name),
    #[prost(message, tag = "41")] Duplicate(Empty),
    #[prost(message, tag = "42")] Closed(Empty),
}
#[derive(Clone, PartialEq, Message)]
pub struct Joined {
    #[prost(int32, tag = "4")] pub id: i32,
    #[prost(string,repeated,tag="5")] pub legacy_tags:Vec<String>,
    #[prost(message,optional,tag="13")] pub legacy_changes:Option<crate::mapedit::Changes>,
    #[prost(message,repeated,tag="6")] pub variables:Vec<Variable>,
    #[prost(message,repeated,tag="10")] pub player_variables:Vec<Variable>,
    #[prost(message, repeated, tag = "8")] pub textures: Vec<CharacterTexture>,
    #[prost(bool,tag="16")] pub can_edit:bool,
    #[prost(message,repeated,tag="19")] pub area_variables:Vec<AreaVariable>,
}
#[derive(Clone, PartialEq, Message)]
pub struct CharacterTexture {
    #[prost(string, tag = "1")] pub url: String,
    #[prost(string, tag = "2")] pub id: String,
}
#[derive(Clone, PartialEq, Message)]
pub struct ErrorScreen {
    #[prost(string,tag="1")] pub kind:String,
    #[prost(message,optional,tag="2")] pub code:Option<StringValue>,
}
#[derive(Clone,PartialEq,Message)]
struct LegacyJoinFrame{
    #[prost(message,optional,tag="3")] joined:Option<Joined>,
}
/// The pre-nonce room protocol places the joined message at field 3.
pub fn decode_legacy(data:&[u8])->Result<Option<In>,prost::DecodeError>{
    if data.first()==Some(&0x1a){
        return Ok(LegacyJoinFrame::decode(data)?.joined.map(In::Joined));
    }
    Ok(Server::decode(data)?.kind)
}
#[derive(Clone, PartialEq, Message)]
pub struct ErrorText { #[prost(string, tag = "1")] pub message: String }
#[derive(Clone, PartialEq, Message)]
pub struct Batch { #[prost(message, repeated, tag = "2")] pub events: Vec<Sub> }
#[derive(Clone, PartialEq, Message)]
pub struct Sub { #[prost(oneof = "Event", tags = "1, 4, 5, 7, 8, 10, 11, 13, 16, 17, 18, 20, 23, 25, 26, 29, 30")] pub event: Option<Event> }
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Event {
    #[prost(message, tag = "1")] Position(PeerPosition),
    #[prost(message, tag = "4")] Enter(Peer),
    #[prost(message, tag = "5")] Leave(PeerId),
    #[prost(message, tag = "7")] Emote(EmoteEvent),
    #[prost(message,tag="8")] Variable(Variable),
    #[prost(message,tag="20")] ScriptEvent(ScriptEvent),
    #[prost(message, tag = "10")] Details(PeerDetails),
    #[prost(message, tag = "11")] Ping(Empty),
    #[prost(message,tag="13")] MapEdit(crate::mapedit::Edit),
    #[prost(message, tag = "16")] SpaceUser(space::UserChange),
    #[prost(message, tag = "17")] SpaceUpdate(space::UserChange),
    #[prost(message, tag = "18")] SpaceUserLeft(space::UserLeft),
    #[prost(message, tag = "23")] SpaceDestroyed(space::Name),
    #[prost(message, tag = "25")] SpaceUsers(space::Users),
    #[prost(message, tag = "26")] AreaVariable(AreaVariable),
    #[prost(message, tag = "29")] Public(space::PublicIn),
    #[prost(message, tag = "30")] Private(space::PrivateIn),
}
#[derive(Clone, PartialEq, Message)]
pub struct PeerPosition {
    #[prost(int32, tag = "1")] pub id: i32,
    #[prost(message, optional, tag = "2")] pub position: Option<Position>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Peer {
    #[prost(int32, tag = "1")] pub id: i32,
    #[prost(string, tag = "3")] pub name: String,
    #[prost(message, repeated, tag = "4")] pub textures: Vec<CharacterTexture>,
    #[prost(message, optional, tag = "5")] pub position: Option<Position>,
    #[prost(uint32,tag="9")] pub outline:u32,
    #[prost(bool,tag="10")] pub has_outline:bool,
    #[prost(int32, tag = "11")] pub availability:i32,
    #[prost(string, optional, tag = "13")] pub chat_id:Option<String>,
    #[prost(message, optional, tag = "14")] pub say:Option<Say>,
}
#[derive(Clone, PartialEq, Message)]
pub struct PeerId { #[prost(int32, tag = "1")] pub id: i32 }

#[derive(Clone, PartialEq, Message)]
pub struct Say {
    #[prost(string,tag="1")] pub text:String,
    #[prost(int32,tag="2")] pub kind:i32,
}
#[derive(Clone, PartialEq, Message)]
pub struct StringValue { #[prost(string,tag="1")] pub value:String }
#[derive(Clone,PartialEq,Message)]
pub struct UInt32Value{#[prost(uint32,tag="1")] pub value:u32}
#[derive(Clone,PartialEq,Message)]
pub struct Int32Value{#[prost(int32,tag="1")] pub value:i32}
#[derive(Clone,PartialEq,Message)]
pub struct BoolValue{#[prost(bool,tag="1")] pub value:bool}
#[derive(Clone, PartialEq, Message)]
pub struct Details {
    #[prost(message,optional,tag="3")] pub outline:Option<UInt32Value>,
    #[prost(message,optional,tag="4")] pub remove_outline:Option<BoolValue>,
    #[prost(message,optional,tag="7")] pub variable:Option<PlayerVariable>,
    #[prost(int32,tag="6")] pub availability:i32,
    #[prost(message,optional,tag="8")] pub chat_id:Option<StringValue>,
    #[prost(message,optional,tag="9")] pub say:Option<Say>,
}
#[derive(Clone, PartialEq, Message)]
pub struct PeerDetails {
    #[prost(int32,tag="1")] pub id:i32,
    #[prost(message,optional,tag="2")] pub details:Option<Details>,
}
#[derive(Clone, PartialEq, Message)]
pub struct EmotePrompt { #[prost(string,tag="2")] pub emote:String }
#[derive(Clone, PartialEq, Message)]
pub struct EmoteEvent {
    #[prost(int32,tag="1")] pub id:i32,
    #[prost(string,tag="2")] pub emote:String,
}
#[derive(Clone, PartialEq, Message)]
pub struct Teleport { #[prost(string,tag="1")] pub map:String }
#[derive(Clone, PartialEq, Message)]
pub struct MoveTo { #[prost(message,optional,tag="1")] pub position:Option<Position> }

pub fn encode(nonce: u32, kind: Out) -> Vec<u8> {
    Outbound { nonce, payload: Some(Client { kind: Some(kind) }) }.encode_to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ping_wire_bytes() {
        assert_eq!(encode(1, Out::Pong(Empty {})), vec![8, 1, 18, 3, 170, 1, 0]);
    }
    #[test]
    fn room_join_confirmation_wire_bytes() {
        let frame = Inbound::decode(&[8, 7, 18, 4, 34, 2, 32, 13][..]).unwrap();
        assert_eq!(frame.nonce, 7);
        assert!(matches!(frame.payload.unwrap().kind, Some(In::Joined(Joined { id: 13, .. }))));
    }
    #[test]
    fn legacy_join_and_raw_move_wire_bytes(){
        let frame=decode_legacy(&[26,2,32,13]).unwrap();
        assert!(matches!(frame,Some(In::Joined(Joined{id:13,..}))));
        assert_eq!(Client{kind:Some(Out::Pong(Empty{}))}.encode_to_vec(),vec![170,1,0]);
    }
    #[test]
    fn unknown_fields_are_ignored() {
        let frame = Inbound::decode(&[8, 1, 18, 3, 130, 1, 0][..]).unwrap();
        assert!(frame.payload.unwrap().kind.is_none());
    }
}

#[derive(Clone,PartialEq,Message)]
pub struct Variable{#[prost(string,tag="1")] pub name:String,#[prost(string,tag="2")] pub value:String}
#[derive(Clone,PartialEq,Message)]
pub struct PlayerVariable{
    #[prost(string,tag="1")] pub name:String,#[prost(string,tag="2")] pub value:String,
    #[prost(bool,tag="3")] pub public:bool,#[prost(bool,tag="4")] pub persist:bool,
    #[prost(message,optional,tag="5")] pub ttl:Option<Int32Value>,
    #[prost(int32,tag="6")] pub scope:i32,
}
#[derive(Clone,PartialEq,Message)]
pub struct ScriptEvent{
    #[prost(string,tag="1")] pub name:String,
    #[prost(message,optional,tag="2")] pub data:Option<prost_types::Value>,
    #[prost(int32,optional,tag="3")] pub sender:Option<i32>,
}
#[derive(Clone,PartialEq,Message)]
pub struct SendScriptEvent{
    #[prost(string,tag="1")] pub name:String,
    #[prost(message,optional,tag="2")] pub data:Option<prost_types::Value>,
    #[prost(int32,repeated,tag="3")] pub targets:Vec<i32>,
}

#[derive(Clone,PartialEq,Message)]
pub struct AreaVariable{
    #[prost(string,tag="1")] pub area_id:String,
    #[prost(string,tag="2")] pub property_id:String,
    #[prost(string,tag="3")] pub key:String,
    #[prost(string,tag="4")] pub value:String,
}
