//! System-browser desktop sign-in: loopback callback, one-time code exchange.
//! No web engine or password collection. Optional token persistence uses the OS vault.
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
pub struct MatrixLogin { pub server:Url, pub token:String, pub expected_user:Option<String> }
pub struct SignIn { pub identity:Identity,pub user_uuid:Option<String>,pub matrix:Option<MatrixLogin>,pub matrix_notice:Option<String>,
    pub avatar:Option<Vec<String>>,pub companion:Option<String>,pub username:Option<String>,pub profile_caps:network::ProfileCapabilities }
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Me {
    status:Option<String>, auth_token:Option<String>, user_uuid:Option<String>, matrix_server_url:Option<String>, matrix_user_id:Option<String>,
    // Optional account metadata must not make an otherwise valid login fail if a
    // custom admin backend returns a different schema.
    character_textures:Option<serde_json::Value>,
    is_character_textures_valid:Option<serde_json::Value>,
    companion_texture:Option<serde_json::Value>,
    is_companion_texture_valid:Option<serde_json::Value>,
    username:Option<serde_json::Value>,
}
impl Me {
    fn avatar(&self)->Option<Vec<String>>{
        // Admin's explicit rejection takes precedence over any supplied layers.
        if self.is_character_textures_valid.as_ref().is_some_and(|v|v.as_bool()!=Some(true)){return None;}
        let layers=self.character_textures.as_ref()?.as_array()?;
        if layers.is_empty()||layers.len()>6{return None;}
        let mut ids=Vec::with_capacity(layers.len());
        for layer in layers{
            let id=layer.get("id")?.as_str()?;
            if !valid_texture_id(id)||ids.iter().any(|existing|existing==id){return None;}
            ids.push(id.to_owned());
        }
        Some(ids)
    }
    fn companion(&self)->Option<String>{
        if self.is_companion_texture_valid.as_ref().is_some_and(|v|v.as_bool()!=Some(true)){return None;}
        self.companion_texture.as_ref()?.get("id")?.as_str().filter(|id|valid_texture_id(id)).map(str::to_owned)
    }
    fn name(&self)->Option<String>{
        let name=self.username.as_ref()?.as_str()?.trim();
        if name.is_empty()||name.chars().any(char::is_control){return None;}
        Some(name.chars().take(24).collect())
    }
}
pub(crate) fn valid_texture_id(id:&str)->bool{
    !id.is_empty()&&id.len()<=256&&!id.chars().any(char::is_control)
}
pub(crate) fn valid_texture_ids(ids:&[String])->bool{
    !ids.is_empty()&&ids.len()<=6&&ids.iter().enumerate().all(|(i,id)|valid_texture_id(id)&&!ids[..i].contains(id))
}
fn lookup_account(client:&reqwest::blocking::Client,identity:&Identity,local_ids:&[String],companion:Option<&str>)->Option<Me>{
    let mut target=network::endpoint(&identity.pusher,"me").ok()?;
    {
        let mut query=target.query_pairs_mut();
        query.append_pair("token",&identity.token).append_pair("playUri",&identity.room);
        for id in local_ids {query.append_pair("localStorageCharacterTextureIds[]",id);}
        if let Some(id)=companion.filter(|id|valid_texture_id(id)){query.append_pair("localStorageCompanionTextureId",id);}
    }
    serde_json::from_slice(&network::bytes(client.get(target).send().ok()?).ok()?).ok()
}
pub struct ProfileUpdate{pub name:Option<String>,pub ids:Option<Vec<String>>,pub companion:Option<Option<String>>}
impl ProfileUpdate{
    pub fn is_empty(&self)->bool{self.name.is_none()&&self.ids.is_none()&&self.companion.is_none()}
}
/// Save explicit, locally validated choices with the authenticated pusher
/// endpoint and original API capability contract before joining. The server
/// may return the saved profile rather than the submitted WebSocket query.
pub fn save_profile(identity:Identity,name:Option<String>,ids:Option<Vec<String>>,companion:Option<Option<String>>)->Result<(),String>{
    let client=network::http_client()?;
    let post=|route:&str,body:serde_json::Value|->Result<(),String>{
        let target=network::endpoint(&identity.pusher,route)?;
        let response=client.post(target).header("Authorization",identity.token.as_str()).json(&body).send()
            .map_err(|_|"Sauvegarde du profil inaccessible.".to_owned())?;
        if !response.status().is_success(){return Err(format!("Sauvegarde du profil refusée (HTTP {}).",response.status().as_u16()));}
        Ok(())
    };
    let mut errors=Vec::new();
    if let Some(name)=name.filter(|s|!s.trim().is_empty()&&s.chars().count()<=24&&!s.chars().any(char::is_control)){
        if let Err(e)=post("save-name",serde_json::json!({"roomUrl":identity.room,"name":name})){errors.push(e);}
    }
    if let Some(ids)=ids.filter(|ids|valid_texture_ids(ids)){
        if let Err(e)=post("save-textures",serde_json::json!({"roomUrl":identity.room,"textures":ids})){errors.push(e);}
    }
    if let Some(companion)=companion.filter(|id|id.as_deref().is_none_or(valid_texture_id)){
        if let Err(e)=post("save-companion-texture",serde_json::json!({"roomUrl":identity.room,"texture":companion})){errors.push(e);}
    }
    if errors.is_empty(){Ok(())}else{Err(errors.join(" "))}
}
struct Callback { code:String,matrix_token:Option<String> }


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
fn callback(target: &str, path: &str, state: &str, origin: &Url) -> Result<Callback, String> {
    if !target.starts_with('/') || target.starts_with("//") { return Err("Callback invalide.".into()); }
    let url = Url::parse(&format!("http://127.0.0.1{target}")).map_err(|_| "Callback invalide.")?;
    if !equal(url.path(), path) { return Err("Callback invalide.".into()); }
    let params: std::collections::BTreeMap<_,_> = url.query_pairs().collect();
    if !params.get("state").is_some_and(|s| equal(s,state)) { return Err("État de connexion invalide.".into()); }
    if params.contains_key("error") { return Err("Connexion refusée ou annulée.".into()); }
    let received_origin = params.get("origin").and_then(|s| Url::parse(s).ok()).ok_or("Origine absente.")?;
    if received_origin.origin()!=origin.origin() { return Err("Origine de connexion invalide.".into()); }
    let code = params.get("code").filter(|c| !c.is_empty() && c.len() <= 4096).ok_or("Code absent.")?;
    let matrix_token=params.get("matrixLoginToken").filter(|c|!c.is_empty() && c.len()<=4096).map(|c|c.to_string());
    Ok(Callback{code:code.to_string(),matrix_token})
}
pub fn sign_in(room: &str, supplied_pusher: &str, cancel: Arc<AtomicBool>, local_profiles:Vec<crate::preferences::AvatarPreference>) -> Result<SignIn, String> {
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
    let callback = loop {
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
    let body = network::bytes(client.post(target).json(&serde_json::json!({"code":callback.code})).send()
        .map_err(|_| "Échange de connexion impossible.")?)?;
    let exchange: Exchange = serde_json::from_slice(&body).map_err(|_| "Réponse de connexion incompatible.")?;
    let target_room = network::validated_url(&exchange.target_url)?;
    if target_room.origin()!=room.origin() || target_room.query().is_some() || target_room.fragment().is_some()
        || exchange.token.is_empty() || exchange.token.len()>16384 {
        return Err("Destination ou jeton de connexion invalide.".into());
    }
    let mut identity=Identity{token:exchange.token,room:target_room.to_string(),pusher};
    let mut matrix=None;
    let mut user_uuid=None;
    let mut matrix_notice=None;
    let mut avatar=None;let mut companion=None;let mut username=None;
    // The account lookup resolves the trusted Matrix homeserver and refreshes the WA token.
    let me=lookup_account(&client,&identity,&[],None);
    if let Some(mut me)=me{
        // For standalone/self-hosted instances where /me validates local
        // rather than server-stored textures, only submit the locally remembered
        // IDs after the authenticated account UUID has been established.
        if me.avatar().is_none(){
            if let Some(ids)=me.user_uuid.as_deref().and_then(|uuid|crate::preferences::cached_avatar(&local_profiles,&identity.pusher,uuid)){
                let mut refreshed=identity.clone();
                if let Some(token)=me.auth_token.as_ref().filter(|s|!s.is_empty()&&s.len()<=16384){refreshed.token=token.clone();}
                let local_companion=me.user_uuid.as_deref().and_then(|uuid|crate::preferences::cached_companion(&local_profiles,&identity.pusher,uuid));
                if let Some(checked)=lookup_account(&client,&refreshed,&ids,local_companion.as_deref()){
                    if checked.user_uuid==me.user_uuid&&checked.avatar().is_some(){me=checked;}
                }
            }
        }
        avatar=me.avatar();companion=me.companion();username=me.name();
        user_uuid=me.user_uuid.filter(|s|!s.is_empty()&&s.len()<=256&&!s.chars().any(char::is_control));
        if let Some(token)=me.auth_token.filter(|s|!s.is_empty() && s.len()<=16384){identity.token=token;}
        if let Some(token)=callback.matrix_token{
            let server=me.matrix_server_url.or_else(||network::matrix_server(&client,&target_room));
            match server.and_then(|s|network::validated_url(&s).ok()){
                Some(server) if server.query().is_none() && server.fragment().is_none()=>{
                    matrix=Some(MatrixLogin{server,token,expected_user:me.matrix_user_id});
                }
                _=>matrix_notice=Some("Serveur Matrix non déclaré par l'instance.".into()),
            }
        }
    }else if callback.matrix_token.is_some(){matrix_notice=Some("Identité Matrix inaccessible.".into());}
    let profile_caps=network::profile_capabilities(&client,&target_room);
    Ok(SignIn{identity,user_uuid,matrix,matrix_notice,avatar,companion,username,profile_caps})
}
/// Refresh an explicitly selected remembered account using the same pusher.
/// Never fall back to anonymous authentication if the token is expired.
pub fn resume(hint:&crate::vault::SessionHint,local_profiles:Vec<crate::preferences::AvatarPreference>)->Result<SignIn,String>{
    let mut identity=hint.read()?;
    let client=network::http_client()?;
    let mut me=lookup_account(&client,&identity,&[],None).ok_or("Session expirée ou serveur inaccessible. Reconnecte-toi à ton compte.")?;
    if me.status.as_deref()==Some("error"){return Err("Session expirée. Reconnecte-toi à ton compte.".into());}
    let uuid=me.user_uuid.clone().filter(|s|!s.is_empty()&&s.len()<=256&&!s.chars().any(char::is_control)).ok_or("Compte mémorisé non reconnu. Reconnecte-toi à ton compte.")?;
    identity.token=me.auth_token.clone().filter(|t|!t.is_empty()&&t.len()<=16384&&!t.chars().any(char::is_control)).ok_or("Session non renouvelée. Reconnecte-toi à ton compte.")?;
    if me.avatar().is_none(){
        if let Some(ids)=crate::preferences::cached_avatar(&local_profiles,&identity.pusher,&uuid){
            let companion=crate::preferences::cached_companion(&local_profiles,&identity.pusher,&uuid);
            if let Some(checked)=lookup_account(&client,&identity,&ids,companion.as_deref()){
                if checked.status.as_deref()!=Some("error")&&checked.user_uuid.as_deref()==Some(uuid.as_str())&&checked.avatar().is_some(){
                    if let Some(token)=checked.auth_token.as_ref().filter(|t|!t.is_empty()&&t.len()<=16384&&!t.chars().any(char::is_control)){identity.token=token.clone();}
                    me=checked;
                }
            }
        }
    }
    let avatar=me.avatar();let companion=me.companion();let username=me.name();
    let matrix_notice=me.matrix_user_id.as_ref().filter(|s|!s.is_empty()).map(|_|"Reconnexion rapide : une authentification complète peut être nécessaire pour la messagerie Matrix.".into());
    let room=network::validated_url(&identity.room)?;
    let profile_caps=network::profile_capabilities(&client,&room);
    Ok(SignIn{identity,user_uuid:Some(uuid),matrix:None,matrix_notice,avatar,companion,username,profile_caps})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn profile_update_uses_authenticated_pusher_routes_and_null_companion(){
        use std::io::{BufRead,BufReader};
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let base=format!("http://{}/api/",listener.local_addr().unwrap());
        let room="https://play.example/@/team/world/room";
        let server=std::thread::spawn(move||{
            for (route,expected) in [
                ("save-name",serde_json::json!({"roomUrl":room,"name":"Alice"})),
                ("save-textures",serde_json::json!({"roomUrl":room,"textures":["body","hair"]})),
                ("save-companion-texture",serde_json::json!({"roomUrl":room,"texture":null})),
            ]{
                let (mut stream,_)=listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader=BufReader::new(&mut stream);
                let mut line=String::new();reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("POST /api/{route} ")));
                let mut length=0usize;let mut authorization=false;
                loop{
                    line.clear();reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty(){break;}
                    if let Some((key,value))=line.split_once(':'){
                        if key.eq_ignore_ascii_case("content-length"){length=value.trim().parse().unwrap();}
                        if key.eq_ignore_ascii_case("authorization"){authorization=value.trim()=="fixture-token";}
                    }
                }
                assert!(authorization&&length>0&&length<4096);
                let mut body=vec![0;length];reader.read_exact(&mut body).unwrap();
                assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(),expected);
                drop(reader);
                stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        save_profile(Identity{token:"fixture-token".into(),room:room.into(),pusher:base},Some("Alice".into()),Some(vec!["body".into(),"hair".into()]),Some(None)).unwrap();
        server.join().unwrap();
    }
    #[test] fn account_avatar_keeps_private_layers_and_server_order(){
        let me:Me=serde_json::from_str(r#"{"userUuid":"account","username":"Alice","characterTextures":[{"id":"private-body","url":"https://assets.example/body.png"},{"id":"private-hair"}],"isCharacterTexturesValid":true}"#).unwrap();
        assert_eq!(me.avatar().unwrap(),vec!["private-body","private-hair"]);
        assert_eq!(me.name().as_deref(),Some("Alice"));
    }
    #[test] fn account_companion_is_optional_and_validated(){
        let me:Me=serde_json::from_str(r#"{"companionTexture":{"id":"private-cat"},"isCompanionTextureValid":true}"#).unwrap();
        assert_eq!(me.companion().as_deref(),Some("private-cat"));
        let me:Me=serde_json::from_str(r#"{"companionTexture":{"id":"private-cat"},"isCompanionTextureValid":false}"#).unwrap();
        assert!(me.companion().is_none());
    }
    #[test] fn missing_invalid_or_malformed_avatar_does_not_break_account_login(){
        for value in [
            serde_json::json!({}),
            serde_json::json!({"characterTextures":[]}),
            serde_json::json!({"characterTextures":[{"id":"a"}],"isCharacterTexturesValid":false}),
            serde_json::json!({"characterTextures":[{"id":"a"}],"isCharacterTexturesValid":"true"}),
            serde_json::json!({"characterTextures":[{"id":"a"},{"id":"a"}]}),
            serde_json::json!({"characterTextures":[{"id":""}]}),
            serde_json::json!({"characterTextures":"invalid"})
        ]{
            let me:Me=serde_json::from_value(value).unwrap();assert!(me.avatar().is_none());
        }
        let me:Me=serde_json::from_str(r#"{"characterTextures":[{"id":"legacy-full"}]}"#).unwrap();
        assert_eq!(me.avatar().unwrap(),vec!["legacy-full"]);
    }
    #[test] fn callback_checks_state_and_origin() {
        let origin=Url::parse("https://pusher.example").unwrap();
        let q="/auth/callback/secret?state=nonce&origin=https%3A%2F%2Fpusher.example&code=ok";
        assert_eq!(callback(q,"/auth/callback/secret","nonce",&origin).unwrap().code,"ok");
        assert!(callback(q,"/auth/callback/secret","wrong",&origin).is_err());
        let q2=format!("{q}&matrixLoginToken=matrix-once");
        assert_eq!(callback(&q2,"/auth/callback/secret","nonce",&origin).unwrap().matrix_token.as_deref(),Some("matrix-once"));
        assert!(callback(q,"/auth/callback/secret","nonce",&Url::parse("https://other.example").unwrap()).is_err());
    }
}
