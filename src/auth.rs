//! System-browser desktop sign-in: loopback callback, one-time code exchange.
//! No web engine, password collection, or token persistence.
use crate::network;
use serde::Deserialize;
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};
use url::Url;
use uuid::Uuid;

#[derive(Clone)]
pub struct Identity { pub token: String, pub room: String, pub pusher: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Exchange { token: String, target_url: String }

pub fn launch(url: &Url) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let command = ("rundll32.exe", vec!["url.dll,FileProtocolHandler", url.as_str()]);
    #[cfg(target_os = "macos")]
    let command = ("open", vec![url.as_str()]);
    #[cfg(all(unix, not(target_os = "macos")))]
    let command = ("xdg-open", vec![url.as_str()]);
    std::process::Command::new(command.0).args(command.1).spawn()
        .map(|_| ()).map_err(|_| "Impossible d'ouvrir le navigateur système.".into())
}
fn reply(stream: &mut TcpStream, ok: bool) {
    let (status, body) = if ok { ("200 OK", "Authentification reçue. Retournez dans WA Native.") }
        else { ("400 Bad Request", "Cette requête de connexion est invalide ou expirée.") };
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
}
fn equal(a: &str, b: &str) -> bool {
    if a.len() != b.len() { return false; }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (a,b)| acc | (a^b)) == 0
}
fn callback(target: &str, path: &str, state: &str, origin: &Url) -> Result<String, String> {
    if !target.starts_with('/') || target.starts_with("//") { return Err("Callback invalide.".into()); }
    let url = Url::parse(&format!("http://127.0.0.1{target}")).map_err(|_| "Callback invalide.")?;
    if !equal(url.path(), path) { return Err("Callback invalide.".into()); }
    let params: std::collections::BTreeMap<_,_> = url.query_pairs().collect();
    if !params.get("state").is_some_and(|s| equal(s,state)) { return Err("État de connexion invalide.".into()); }
    if params.contains_key("error") { return Err("Connexion refusée ou annulée.".into()); }
    let received_origin = params.get("origin").and_then(|s| Url::parse(s).ok()).ok_or("Origine absente.")?;
    if received_origin.origin()!=origin.origin() { return Err("Origine de connexion invalide.".into()); }
    let code = params.get("code").filter(|c| !c.is_empty() && c.len() <= 4096).ok_or("Code absent.")?;
    Ok(code.to_string())
}
pub fn sign_in(room: &str, supplied_pusher: &str, cancel: Arc<AtomicBool>) -> Result<Identity, String> {
    let room = network::validated_url(room)?;
    if room.query().is_some() || room.fragment().is_some() { return Err("URL de salon sans paramètres requise.".into()); }
    let client = network::http_client()?;
    let pusher = network::resolve_pusher(&client,&room,supplied_pusher)?;
    let origin = network::validated_url(&pusher)?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| "Callback local indisponible.")?;
    listener.set_nonblocking(true).map_err(|_| "Callback local indisponible.")?;
    let path = format!("/auth/callback/{}{}",Uuid::new_v4().simple(),Uuid::new_v4().simple());
    let state = Uuid::new_v4().simple().to_string();
    let callback_url = format!("http://{}{}?state={}",listener.local_addr().map_err(|_| "Callback local indisponible.")?,path,state);
    let mut login = network::endpoint(&pusher,"login-screen")?;
    login.query_pairs_mut().append_pair("playUri",room.as_str()).append_pair("manuallyTriggered","true")
        .append_pair("desktop","true").append_pair("desktopCallbackUrl",&callback_url);
    if cancel.load(Ordering::Relaxed) { return Err("Connexion annulée.".into()); }
    launch(&login)?;
    let deadline = Instant::now()+Duration::from_secs(180);
    let code = loop {
        if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline { return Err("Connexion annulée ou expirée.".into()); }
        match listener.accept() {
            Ok((mut stream,peer)) if peer.ip().is_loopback() => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while buf.len() < 8192 && Instant::now() < deadline {
                    match stream.read(&mut chunk) {
                        Ok(n) if n>0 => { buf.extend_from_slice(&chunk[..n]); if buf.windows(4).any(|s|s==b"\r\n\r\n") { break; } }
                        _ => break,
                    }
                }
                let request = std::str::from_utf8(&buf).ok().and_then(|s|s.lines().next())
                    .and_then(|s|s.strip_prefix("GET ")).and_then(|s|s.split_once(' ')).map(|(target,_)|target);
                match request.and_then(|target| callback(target,&path,&state,&origin).ok()) {
                    Some(code) => { reply(&mut stream,true); break code; }
                    None => reply(&mut stream,false),
                }
            }
            Ok(_) => {}
            Err(e) if e.kind()==std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return Err("Callback local interrompu.".into()),
        }
    };
    let target = network::endpoint(&pusher,"desktop-auth/exchange")?;
    let body = network::bytes(client.post(target).json(&serde_json::json!({"code":code})).send()
        .map_err(|_| "Échange de connexion impossible.")?)?;
    let exchange: Exchange = serde_json::from_slice(&body).map_err(|_| "Réponse de connexion incompatible.")?;
    let target_room = network::validated_url(&exchange.target_url)?;
    if target_room.origin()!=room.origin() || target_room.query().is_some() || target_room.fragment().is_some()
        || exchange.token.is_empty() || exchange.token.len()>16384 {
        return Err("Destination ou jeton de connexion invalide.".into());
    }
    Ok(Identity { token: exchange.token, room: target_room.to_string(), pusher })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn callback_checks_state_and_origin() {
        let origin=Url::parse("https://pusher.example").unwrap();
        let q="/auth/callback/secret?state=nonce&origin=https%3A%2F%2Fpusher.example&code=ok";
        assert_eq!(callback(q,"/auth/callback/secret","nonce",&origin).unwrap(),"ok");
        assert!(callback(q,"/auth/callback/secret","wrong",&origin).is_err());
        assert!(callback(q,"/auth/callback/secret","nonce",&Url::parse("https://other.example").unwrap()).is_err());
    }
}
