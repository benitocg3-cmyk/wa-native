//! Native anonymous real-time adapter, with bounded UI queues and no media.
use crate::{network, protocol::*};
use eframe::egui;
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::mpsc::{self, Receiver, SyncSender}, time::Duration};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::{header, HeaderValue}, protocol::WebSocketConfig, Message};
use uuid::Uuid;

pub enum Update {
    Joined(Joined),
    Enter(Peer),
    Move(PeerPosition),
    Leave(i32),
    End(String),
}

pub struct Session {
    pub inbox: Receiver<Update>,
    moves: watch::Sender<Position>,
    stop: watch::Sender<bool>,
}
impl Session {
    pub fn move_to(&self, position: Position) { self.moves.send_replace(position); }
}
impl Drop for Session {
    fn drop(&mut self) { self.stop.send_replace(true); }
}

#[derive(Deserialize)]
struct Identity {
    #[serde(rename = "authToken")]
    token: String,
}
#[derive(Clone, Deserialize)]
pub struct Texture {
    pub id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub url: String,
}
#[derive(Clone, Deserialize)]
pub struct Collection { #[serde(default)] pub name: String, pub textures: Vec<Texture> }
#[derive(Clone, Deserialize)]
pub struct Part { pub collections: Vec<Collection>, pub required: Option<bool> }
pub const PARTS: [&str;6] = ["body", "eyes", "hair", "clothes", "hat", "accessory"];
pub struct Catalogue {
    pub parts: BTreeMap<String, Part>,
    pub identity: crate::auth::Identity,
}
impl Catalogue {
    pub fn choices(&self, part: &str) -> impl Iterator<Item=&Texture> {
        self.parts.get(part).into_iter().flat_map(|p| p.collections.iter()).flat_map(|c| c.textures.iter())
    }
    pub fn default_selection(&self) -> BTreeMap<String,String> {
        let mut selected=BTreeMap::new();
        if let Some(full)=self.choices("woka").next() {
            selected.insert("woka".into(),full.id.clone());
        } else {
            for part in PARTS {
                if self.parts.get(part).and_then(|p|p.required).unwrap_or(part=="body") {
                    if let Some(texture)=self.choices(part).next() { selected.insert(part.into(),texture.id.clone()); }
                }
            }
        }
        selected
    }
    pub fn selected_ids(&self, selected: &BTreeMap<String,String>) -> Result<Vec<String>,String> {
        if let Some(id)=selected.get("woka") {
            if self.choices("woka").any(|texture| &texture.id==id) { return Ok(vec![id.clone()]); }
        }
        let mut textures=Vec::new();
        for part in PARTS {
            let chosen=selected.get(part).filter(|id|self.choices(part).any(|texture| &texture.id==*id));
            if let Some(id)=chosen { textures.push(id.clone()); }
            else if self.parts.get(part).and_then(|p|p.required).unwrap_or(part=="body") {
                let first=self.choices(part).next().ok_or("Avatar requis indisponible.")?;
                textures.push(first.id.clone());
            }
        }
        if textures.is_empty() { return Err("Aucun avatar utilisable.".into()); }
        Ok(textures)
    }
}
pub fn catalogue(room: &str, pusher: &str, token: Option<String>) -> Result<Catalogue, String> {
    let room = network::validated_url(room)?;
    if room.query().is_some() || room.fragment().is_some() { return Err("URL de salon sans jeton requise.".into()); }
    let client = network::http_client()?;
    let base = network::resolve_pusher(&client, &room, pusher)?;
    let auth_url = network::endpoint(&base, "anonymLogin")?;
    let identity: Identity = if let Some(token) = token { Identity { token } } else { serde_json::from_slice(&network::bytes(client.post(auth_url).send()
        .map_err(|_| "Connexion anonyme indisponible.")?)?)
        .map_err(|_| "Réponse d'identité incompatible.")? };
    let mut skins = network::endpoint(&base, "woka/list")?;
    skins.query_pairs_mut().append_pair("roomUrl", room.as_str());
    let available: BTreeMap<String, Part> = serde_json::from_slice(&network::bytes(client.get(skins)
        .header("Authorization", identity.token.as_str()).send().map_err(|_| "Catalogue d'avatars inaccessible.")?)?)
        .map_err(|_| "Catalogue d'avatars incompatible.")?;
    Ok(Catalogue { parts:available, identity:crate::auth::Identity { token:identity.token, room:room.to_string(), pusher:base } })
}

struct Connection {
    url: url::Url,
    token: String,
}

fn prepare(room: &str, pusher: &str, token: Option<String>, selection: BTreeMap<String,String>) -> Result<Connection, String> {
    let catalogue=catalogue(room,pusher,token)?;
    let room = network::validated_url(room)?;
    let base = catalogue.identity.pusher.clone();
    let client=network::http_client()?;
    let version = network::api_version(&client, &base)?;
    let selection=if selection.is_empty() { catalogue.default_selection() } else { selection };
    let textures=catalogue.selected_ids(&selection)?;
    let mut socket = network::endpoint(&base, "ws/room")?;
    let scheme = if socket.scheme() == "https" { "wss" } else { "ws" };
    socket.set_scheme(scheme).map_err(|_| "URL WebSocket invalide.")?;
    let mut query = socket.query_pairs_mut();
    query.append_pair("roomId", room.as_str())
        .append_pair("version", version)
        .append_pair("chatID", "").append_pair("roomName", "")
        .append_pair("cameraState", "false").append_pair("microphoneState", "false")
        .append_pair("screenSharingState", "false")
        .append_pair("tabId", &Uuid::new_v4().to_string())
        .append_pair("connectionId", &Uuid::new_v4().to_string());
    for id in textures { query.append_pair("characterTextureIds", &id); }
    drop(query);
    Ok(Connection { url: socket, token: catalogue.identity.token })
}

fn notify(tx: &SyncSender<Update>, ctx: &egui::Context, update: Update) -> Result<(), String> {
    tx.try_send(update).map_err(|_| "File d'événements saturée ou fermée.".to_string())?;
    ctx.request_repaint();
    Ok(())
}

pub fn start(room: String, pusher: String, name: String, initial: Position, view: View, ctx: egui::Context, token: Option<String>, selection: BTreeMap<String,String>) -> Session {
    let (tx, inbox) = mpsc::sync_channel(256);
    let (moves, positions) = watch::channel(initial);
    let (stop, cancel) = watch::channel(false);
    std::thread::spawn(move || {
        let result = prepare(&room, &pusher, token, selection).and_then(|connection| {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|_| "Impossible d'initialiser le transport.")?;
            rt.block_on(run(connection, name, initial, view, positions, cancel, &tx, &ctx))
        });
        let _ = notify(&tx, &ctx, Update::End(result.err().unwrap_or_else(|| "Session terminée.".into())));
    });
    Session { inbox, moves, stop }
}

async fn run(
    connection: Connection, name: String, initial: Position, view: View,
    mut positions: watch::Receiver<Position>, mut cancel: watch::Receiver<bool>,
    tx: &SyncSender<Update>, ctx: &egui::Context,
) -> Result<(), String> {
    if *cancel.borrow() { return Ok(()); }
    let mut request = connection.url.as_str().into_client_request().map_err(|_| "Requête WebSocket invalide.")?;
    request.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_str(&connection.token)
        .map_err(|_| "Jeton de session incompatible.")?);
    let config = WebSocketConfig::default().read_buffer_size(16 * 1024).write_buffer_size(8 * 1024).max_write_buffer_size(256 * 1024).max_message_size(Some(2 * 1024 * 1024)).max_frame_size(Some(2 * 1024 * 1024));
    let (socket, _) = tokio::time::timeout(Duration::from_secs(12), tokio_tungstenite::connect_async_with_config(request, Some(config), true))
        .await.map_err(|_| "Délai de connexion WebSocket dépassé.")?
        .map_err(|_| "Connexion WebSocket rejetée (version, avatar ou accès).")?;
    let (mut sink, mut stream) = socket.split();
    let mut nonce = 1u32;
    let mut incoming = 0u32;
    let mut local_join_requested = false;
    let mut joined = false;
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut next_out = move |body: Out| {
        let frame = encode(nonce, body);
        nonce = nonce.wrapping_add(1);
        Message::Binary(frame.into())
    };
    loop {
        tokio::select! {
            _ = cancel.changed() => { let _ = sink.send(Message::Close(None)).await; return Ok(()); }
            _ = tokio::time::sleep_until(deadline) => return Err("Aucune réponse attendue du serveur.".into()),
            changed = positions.changed() => {
                if changed.is_err() { return Ok(()); }
                let position = *positions.borrow_and_update();
                if joined {
                    sink.send(next_out(Out::Move(Move { position: Some(position), viewport: Some(View { left: position.x.saturating_sub(320), top: position.y.saturating_sub(240), right: position.x.saturating_add(320), bottom: position.y.saturating_add(240) }) }))).await
                        .map_err(|_| "Envoi interrompu.")?;
                }
            }
            message = stream.next() => {
                let message = message.ok_or("Serveur déconnecté.")?.map_err(|_| "Transport interrompu.")?;
                match message {
                    Message::Binary(data) => {
                        let frame = Inbound::decode(data.as_ref()).map_err(|_| "Trame Protobuf incompatible.")?;
                        if frame.nonce <= incoming { continue; }
                        incoming = frame.nonce;
                        deadline = tokio::time::Instant::now() + if joined { Duration::from_secs(65) } else { Duration::from_secs(15) };
                        match frame.payload.and_then(|payload| payload.kind) {
                            Some(In::Connected(_)) if !local_join_requested => {
                                local_join_requested = true;
                                sink.send(next_out(Out::Join(Join { position: Some(initial), viewport: Some(view), name: name.clone(), availability: 1 }))).await
                                    .map_err(|_| "Envoi du join impossible.")?;
                            }
                            Some(In::Joined(user)) if local_join_requested => {
                                joined = true;
                                notify(tx, ctx, Update::Joined(user))?;
                            }
                            Some(In::Batch(batch)) => {
                                for event in batch.events.into_iter().filter_map(|s| s.event) {
                                    match event {
                                        Event::Ping(_) => {
                                            sink.send(next_out(Out::Pong(Empty {}))).await.map_err(|_| "Envoi pong impossible.")?;
                                        }
                                        Event::Enter(peer) if joined => notify(tx, ctx, Update::Enter(peer))?,
                                        Event::Position(peer) if joined => notify(tx, ctx, Update::Move(peer))?,
                                        Event::Leave(peer) if joined => notify(tx, ctx, Update::Leave(peer.id))?,
                                        _ => {}
                                    }
                                }
                            }
                            Some(In::Expired(_)) => return Err("Identité expirée.".into()),
                            Some(In::InvalidAvatar(_)) => return Err("Avatar refusé.".into()),
                            Some(In::Rejected(_) | In::Error(_) | In::Duplicate(_) | In::Closed(_)) => return Err("Session refusée ou interrompue par le serveur.".into()),
                            _ => {}
                        }
                    }
                    Message::Ping(data) => { sink.send(Message::Pong(data)).await.map_err(|_| "Connexion interrompue.")?; }
                    Message::Close(_) => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avatar_catalogue_validates_layer_ids_and_order() {
        let parts=serde_json::from_str(r#"{
            "body":{"required":true,"collections":[{"textures":[{"id":"body-a"},{"id":"body-b"}]}]},
            "eyes":{"required":true,"collections":[{"textures":[{"id":"eyes-a"}]}]},
            "hat":{"collections":[{"textures":[{"id":"hat-a"}]}]},
            "woka":{"collections":[{"textures":[{"id":"full-a"}]}]}
        }"#).unwrap();
        let catalogue=Catalogue {parts,identity:crate::auth::Identity{token:String::new(),room:String::new(),pusher:String::new()}};
        assert_eq!(catalogue.selected_ids(&catalogue.default_selection()).unwrap(),vec!["full-a"]);
        let selected=BTreeMap::from([("body".into(),"body-b".into()),("hat".into(),"hat-a".into()),("eyes".into(),"invalid".into())]);
        assert_eq!(catalogue.selected_ids(&selected).unwrap(),vec!["body-b","eyes-a","hat-a"]);
    }

    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    #[tokio::test(flavor = "current_thread")]
    async fn local_websocket_fixture_joins_moves_and_closes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (pong_tx, pong_rx) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_hdr_async(tcp, |request: &Request, mut response: Response| {
                assert_eq!(request.headers()[header::SEC_WEBSOCKET_PROTOCOL], "fixture-token");
                response.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_static("fixture-token"));
                Ok(response)
            }).await.unwrap();
            // Room-connected and room-joined are independently specified byte fixtures.
            socket.send(Message::Binary(vec![8, 1, 18, 2, 26, 0].into())).await.unwrap();
            let join = socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(Outbound::decode(join.as_ref()).unwrap().payload.unwrap().kind, Some(Out::Join(_))));
            socket.send(Message::Binary(vec![8, 2, 18, 4, 34, 2, 32, 13].into())).await.unwrap();
            // Empty batch ping with nonce 3. Client must answer with pong.
            socket.send(Message::Binary(vec![8, 3, 18, 6, 10, 4, 18, 2, 90, 0].into())).await.unwrap();
            let pong = socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(Outbound::decode(pong.as_ref()).unwrap().payload.unwrap().kind, Some(Out::Pong(_))));
            pong_tx.send(()).unwrap();
            let moved = socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(Outbound::decode(moved.as_ref()).unwrap().payload.unwrap().kind, Some(Out::Move(_))));
            socket.send(Message::Close(None)).await.unwrap();
        });
        let (tx, inbox) = mpsc::sync_channel(256);
        let initial = Position { x: 16, y: 16, direction: 2, moving: false };
        let (move_tx, move_rx) = watch::channel(initial);
        let (_stop_tx, stop_rx) = watch::channel(false);
        let ctx = egui::Context::default();
        let session = async {
            run(Connection { url: url::Url::parse(&format!("ws://{address}")).unwrap(), token: "fixture-token".into() },
                "fixture".into(), initial, View { left: 0, top: 0, right: 100, bottom: 100 }, move_rx, stop_rx, &tx, &ctx).await
        };
        let movement = async {
            loop {
                match inbox.try_recv() {
                    Ok(Update::Joined(Joined { id: 13, .. })) => break,
                    Ok(_) | Err(mpsc::TryRecvError::Empty) => tokio::time::sleep(Duration::from_millis(5)).await,
                    Err(mpsc::TryRecvError::Disconnected) => panic!("missing join"),
                }
            }
            pong_rx.await.unwrap();
            move_tx.send_replace(Position { x: 48, ..initial });
        };
        tokio::time::timeout(Duration::from_secs(8), async {
            let (result, _, server_result) = tokio::join!(session, movement, server);
            result.unwrap();
            server_result.unwrap();
        }).await.unwrap();
    }
}
