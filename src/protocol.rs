//! Independently written, deliberately small WA wire adapter.
//! Field numbers refer to the public wire contract of v1.36.1. No upstream
//! source file or generated SDK is included. Unknown fields are skipped.
use prost::Message;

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
    #[prost(oneof = "Out", tags = "1, 2, 21")] pub kind: Option<Out>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Out {
    #[prost(message, tag = "1")] Join(Join),
    #[prost(message, tag = "2")] Move(Move),
    #[prost(message, tag = "21")] Pong(Empty),
}

#[derive(Clone, PartialEq, Message)]
pub struct Inbound {
    #[prost(uint32, tag = "1")] pub nonce: u32,
    #[prost(message, optional, tag = "2")] pub payload: Option<Server>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Server {
    #[prost(oneof = "In", tags = "1, 2, 3, 4, 20, 24, 26, 41, 42")] pub kind: Option<In>,
}
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum In {
    #[prost(message, tag = "1")] Batch(Batch),
    #[prost(message, tag = "2")] Error(ErrorText),
    #[prost(message, tag = "3")] Connected(Empty),
    #[prost(message, tag = "4")] Joined(Joined),
    #[prost(message, tag = "20")] Expired(Empty),
    #[prost(message, tag = "24")] InvalidAvatar(Empty),
    #[prost(message, tag = "26")] Rejected(Empty),
    #[prost(message, tag = "41")] Duplicate(Empty),
    #[prost(message, tag = "42")] Closed(Empty),
}
#[derive(Clone, PartialEq, Message)]
pub struct Joined {
    #[prost(int32, tag = "4")] pub id: i32,
    #[prost(message, repeated, tag = "8")] pub textures: Vec<CharacterTexture>,
}
#[derive(Clone, PartialEq, Message)]
pub struct CharacterTexture {
    #[prost(string, tag = "1")] pub url: String,
    #[prost(string, tag = "2")] pub id: String,
}
#[derive(Clone, PartialEq, Message)]
pub struct ErrorText { #[prost(string, tag = "1")] pub message: String }
#[derive(Clone, PartialEq, Message)]
pub struct Batch { #[prost(message, repeated, tag = "2")] pub events: Vec<Sub> }
#[derive(Clone, PartialEq, Message)]
pub struct Sub { #[prost(oneof = "Event", tags = "1, 4, 5, 11")] pub event: Option<Event> }
#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Event {
    #[prost(message, tag = "1")] Position(PeerPosition),
    #[prost(message, tag = "4")] Enter(Peer),
    #[prost(message, tag = "5")] Leave(PeerId),
    #[prost(message, tag = "11")] Ping(Empty),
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
}
#[derive(Clone, PartialEq, Message)]
pub struct PeerId { #[prost(int32, tag = "1")] pub id: i32 }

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
    fn unknown_fields_are_ignored() {
        let frame = Inbound::decode(&[8, 1, 18, 3, 130, 1, 0][..]).unwrap();
        assert!(frame.payload.unwrap().kind.is_none());
    }
}
