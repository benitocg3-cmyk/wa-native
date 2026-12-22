//! Anonymous, read-only room discovery. No account tokens, WebView, or media.
use crate::world::World;
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use std::io::Read;
use std::time::Duration;
use url::{Host, Url};

const MAX_RESPONSE: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoomMetadata {
    map_url: Option<String>,
    wam_url: Option<String>,
    redirect_url: Option<String>,
    authentication_mandatory: Option<bool>,
    room_name: Option<String>,
    opid_woka_name_policy:Option<String>,
    can_report:Option<bool>,
    recording:Option<RecordingMetadata>,
    enable_chat:Option<bool>, enable_matrix_chat:Option<bool>, enable_chat_online_list:Option<bool>, enable_say:Option<bool>, enable_chat_upload:Option<bool>,
    #[serde(default)] entity_collections_urls: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct RecordingMetadata{#[serde(default)] button_state:String}

pub struct Preview {
    pub features:crate::desktop::Features,
    pub name: String,
    pub world: World,
    pub room_url: String,
    pub map_url:String,
    pub raw_map:Option<std::sync::Arc<str>>,
    pub pusher_url: String,
    pub atlases: Vec<crate::assets::AtlasPayload>,
    pub missing_atlases: usize,
    pub scene: crate::wam::Scene,
}

pub(crate) fn validated_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value.trim()).map_err(|_| "URL invalide.")?;
    let loopback = match url.host() {
        Some(Host::Domain(domain)) => domain == "localhost" || domain.ends_with(".localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    if url.host().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err("URL sans identifiants intégrés requise.".into());
    }
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err("HTTPS obligatoire, sauf pour un serveur local de test.".into());
    }
    Ok(url)
}

pub(crate) fn endpoint(base: &str, path: &str) -> Result<Url, String> {
    let mut base = validated_url(base)?;
    if base.query().is_some() || base.fragment().is_some() {
        return Err("L’URL du pusher ne doit pas contenir de paramètres ni de fragment.".into());
    }
    if !base.path().ends_with('/') {
        let path = format!("{}/", base.path());
        base.set_path(&path);
    }
    base.join(path).map_err(|_| "Base pusher invalide.".into())
}

fn metadata_url(base: &str, room: &Url) -> Result<Url, String> {
    let mut endpoint = endpoint(base, "map")?;
    endpoint.query_pairs_mut().append_pair("playUri", room.as_str());
    Ok(endpoint)
}

pub(crate) fn bytes(response: Response) -> Result<Vec<u8>, String> {
    let status = response.status();
    if !status.is_success() {
        return Err(format!("Le serveur a répondu HTTP {status}."));
    }
    if response.content_length().is_some_and(|len| len > MAX_RESPONSE) {
        return Err("Réponse trop volumineuse (8 Mio maximum).".into());
    }
    let mut buffer = Vec::new();
    response.take(MAX_RESPONSE + 1).read_to_end(&mut buffer)
        .map_err(|_| "Impossible de lire la réponse.")?;
    if buffer.len() as u64 > MAX_RESPONSE {
        return Err("Réponse trop volumineuse (8 Mio maximum).".into());
    }
    Ok(buffer)
}

#[derive(Deserialize)]
struct FrontConfig {
    #[serde(rename = "PUSHER_URL")]
    pusher_url: Option<String>,
    #[serde(rename="MATRIX_PUBLIC_URI")] matrix_public_uri:Option<String>,
    #[serde(rename="PUBLIC_MAP_STORAGE_PREFIX")] public_map_storage_prefix:Option<String>,
}

fn front_config(html: &str) -> Option<FrontConfig> {
    let (_, tail) = html.split_once("window.env")?;
    let tail = tail.trim_start().strip_prefix('=')?;
    serde_json::Deserializer::from_str(tail.trim_start())
        .into_iter::<FrontConfig>().next()?.ok()
}
fn read_pusher_config(html: &str) -> Option<String> { front_config(html)?.pusher_url }
fn front_html(client: &Client, room: &Url) -> Option<String> {
    String::from_utf8(bytes(client.get(room.clone()).send().ok()?).ok()?).ok()
}

#[derive(Clone,Copy,Default)]
pub struct ProfileCapabilities{pub name:bool,pub textures:bool,pub ban:bool}
fn profile_capabilities_from_html(html:&str)->ProfileCapabilities{
    let value=html.split_once("window.capabilities").and_then(|(_,tail)|tail.trim_start().strip_prefix('='))
        .and_then(|tail|serde_json::Deserializer::from_str(tail.trim_start()).into_iter::<serde_json::Value>().next()?.ok());
    let supported=|key:&str|value.as_ref().and_then(|v|v.get(key)).and_then(|v|v.as_str()).is_some_and(|s|s=="v1");
    ProfileCapabilities{name:supported("api/save-name"),textures:supported("api/save-textures"),ban:supported("api/ban")}
}
pub(crate) fn profile_capabilities(client:&Client,room:&Url)->ProfileCapabilities{
    front_html(client,room).as_deref().map(profile_capabilities_from_html).unwrap_or_default()
}

pub(crate) fn matrix_server(client:&Client,room:&Url)->Option<String>{
    let data=bytes(client.get(room.clone()).send().ok()?).ok()?;
    let html=String::from_utf8(data).ok()?;
    let (_,tail)=html.split_once("window.env = ")?;
    let config=serde_json::Deserializer::from_str(tail.trim_start()).into_iter::<FrontConfig>().next()?.ok()?;
    config.matrix_public_uri.filter(|s|!s.is_empty()).and_then(|s|room.join(&s).ok()).map(|url|url.to_string())
}
pub(crate) fn resolve_pusher(client: &Client, room: &Url, supplied: &str) -> Result<String, String> {
    if !supplied.trim().is_empty() {
        return Ok(validated_url(supplied)?.to_string());
    }
    let html = client.get(room.clone()).send().ok()
        .and_then(|r| bytes(r).ok())
        .and_then(|data| String::from_utf8(data).ok());
    let configured = html.as_deref().and_then(read_pusher_config);
    let base = match configured.as_deref() {
        Some(value) if !value.is_empty() => room.join(value).map_err(|_| "Configuration pusher invalide.")?,
        _ => room.join("/").map_err(|_| "Origine invalide.")?,
    };
    Ok(validated_url(base.as_str())?.to_string())
}

#[derive(Deserialize)]
struct ServerVersion { version: String }

fn valid_hash(value:&str)->bool {
    value=="dev" || (value.len()==8 && value.bytes().all(|b|b.is_ascii_hexdigit()))
}
fn attribute(tag:&str,name:&str)->Option<String>{
    let pattern=format!(r#"(?i)(?:^|\s){}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#,regex::escape(name));
    let re=regex::Regex::new(&pattern).ok()?;
    let cap=re.captures(tag)?;
    (1..=3).find_map(|i|cap.get(i).map(|m|m.as_str().to_owned()))
}
fn advertised_hash(html:&str)->Option<String>{
    let meta=regex::Regex::new(r"(?i)<meta\b[^>]*>").ok()?;
    let hash = meta.find_iter(html).find_map(|m|{
        let tag=m.as_str();
        if attribute(tag,"name")?.eq_ignore_ascii_case("wa-api-version"){
            attribute(tag,"content").filter(|v|valid_hash(v))
        }else{None}
    });
    hash
}
// Older frontends don't advertise the hash in HTML. Read only the static
// version assignment in their own scripts, never evaluate JavaScript.
fn bundle_hash(client:&Client,room:&Url,html:&str)->Option<String>{
    let tags=regex::Regex::new(r"(?i)<(?:script|link)\b[^>]*>").ok()?;
    let imports=regex::Regex::new(r#"["']((?:\./|/|https://)[^"'\s]{1,250}\.js(?:\?[^"'\s]*)?)["']"#).ok()?;
    let version=regex::Regex::new(r#"\.set\(\s*["']version["']\s*,\s*(?:["'](dev|[0-9a-fA-F]{8})["']|([A-Za-z_$][A-Za-z0-9_$]*))\s*\)"#).ok()?;
    let mut queue=std::collections::VecDeque::new();
    let mut seen=std::collections::HashSet::new();
    let mut total=0usize;
    for tag in tags.find_iter(html){
        if let Some(path)=attribute(tag.as_str(),"src").or_else(||attribute(tag.as_str(),"href")){
            if let Ok(url)=room.join(&path){if url.path().ends_with(".js"){queue.push_back(url);}}
        }
    }
    while let Some(url)=queue.pop_front(){
        if seen.len()>=24 || total>=40*1024*1024 {break;}
        if url.origin()!=room.origin()||validated_url(url.as_str()).is_err()||!seen.insert(url.clone()){continue;}
        let Ok(response)=client.get(url.clone()).timeout(Duration::from_secs(5)).send() else{continue};
        let Ok(data)=bytes(response) else{continue};
        total+=data.len();
        let Ok(js)=String::from_utf8(data) else{continue};
        for cap in version.captures_iter(&js){
            if let Some(hash)=cap.get(1){return Some(hash.as_str().to_owned());}
            let Some(name)=cap.get(2) else{continue};
            let pattern=format!(r#"(?:^|[;,{{}}]|\b(?:const|let|var)\s+)\s*{}\s*=\s*["'](dev|[0-9a-fA-F]{{8}})["']"#,regex::escape(name.as_str()));
            if let Ok(re)=regex::Regex::new(&pattern){if let Some(hash)=re.captures(&js).and_then(|c|c.get(1)){return Some(hash.as_str().to_owned());}}
            // Resolve a named import of a constant from a sibling chunk.
            let Ok(named_import)=regex::Regex::new(r#"import\s*\{([^}]*)\}\s*from\s*["']([^"']+)["']"#) else{continue};
            for imp in named_import.captures_iter(&js){
                for spec in imp[1].split(','){
                    let bits:Vec<_>=spec.split_whitespace().collect();
                    if bits.last().copied()!=Some(name.as_str()){continue;}
                    let Some(export)=bits.first() else{continue};
                    let Ok(chunk)=url.join(&imp[2]) else{continue};
                    if chunk.origin()!=room.origin()||validated_url(chunk.as_str()).is_err(){continue;}
                    let Ok(response)=client.get(chunk).timeout(Duration::from_secs(5)).send() else{continue};
                    let Ok(data)=bytes(response) else{continue};
                    total+=data.len();
                    let Ok(source)=String::from_utf8(data) else{continue};
                    let Ok(exports)=regex::Regex::new(r"export\s*\{([^}]*)\}") else{continue};
                    for ex in exports.captures_iter(&source){
                        for item in ex[1].split(','){
                            let parts:Vec<_>=item.split_whitespace().collect();
                            if parts.last().copied()!=Some(*export){continue;}
                            if let Some(local)=parts.first(){
                                let p=format!(r#"(?:^|[;,{{}}]|\b(?:const|let|var)\s+)\s*{}\s*=\s*["'](dev|[0-9a-fA-F]{{8}})["']"#,regex::escape(local));
                                if let Ok(re)=regex::Regex::new(&p){if let Some(hash)=re.captures(&source).and_then(|c|c.get(1)){return Some(hash.as_str().to_owned());}}
                            }
                        }
                    }
                }
            }
        }
        for cap in imports.captures_iter(&js){
            if let Ok(url)=url.join(&cap[1]){
                if seen.contains(&url){continue;}
                let lower=url.path().to_ascii_lowercase();
                if lower.contains("roomconnection")||lower.contains("gamescene")||lower.contains("connectionmanager")||lower.contains("apiversion"){queue.push_front(url);}
                else if queue.len()<256{queue.push_back(url);}
            }
        }
    }
    None
}

pub(crate) fn api_version(client: &Client, base: &str, room:&Url) -> Result<String, String> {
    let html=front_html(client,room);
    if let Some(hash)=html.as_deref().and_then(advertised_hash){return Ok(hash);}
    let version=endpoint(base,"server.json").ok().and_then(|url|client.get(url).send().ok())
        .and_then(|response|bytes(response).ok()).and_then(|body|serde_json::from_slice::<ServerVersion>(&body).ok());
    if let Some(v)=version.as_ref(){match v.version.as_str(){
        "dev"=>return Ok("dev".into()),
        "v1.36.1"|"1.36.1"=>return Ok("ca56a1da".into()),
        _=>{}
    }}
    if let Some(hash)=html.as_deref().and_then(|h|bundle_hash(client,room,h)){return Ok(hash);}
    Err("Empreinte du protocole non trouvée dans le client publié par ce serveur.".into())
}

/// The storage origin comes from server room metadata, not an object's link.
fn storage_root(wam:&Url,prefix:Option<&str>)->Option<Url>{
    let inferred=wam.path().split_once("/map-storage/").map(|(p,_)|format!("{p}/map-storage/"));
    let prefix=prefix.or(inferred.as_deref()).unwrap_or("/");
    if prefix.contains('?')||prefix.contains('#')||prefix.contains('\\')||prefix.starts_with("//")||prefix.contains("://"){return None;}
    let path=format!("/{}/",prefix.trim_matches('/'));
    let path=if path=="//"{"/"}else{path.as_str()};
    let root=validated_url(wam.join(path).ok()?.as_str()).ok()?;
    (root.origin()==wam.origin()&&root.query().is_none()&&root.fragment().is_none()).then_some(root)
}

pub(crate) fn asset_client()->Result<Client,String>{
    Client::builder().timeout(Duration::from_secs(12)).connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::custom(|attempt|{
            if attempt.previous().len()>=4 || validated_url(attempt.url().as_str()).is_err()
                || attempt.previous().last().is_some_and(|prev|prev.scheme()=="https"&&attempt.url().scheme()!="https"){
                attempt.stop()
            }else{attempt.follow()}
        })).build().map_err(|_|"Client de ressources inaccessible.".into())
}

pub fn discover(room: &str, pusher: &str) -> Result<Preview, String> {
    let room_url = validated_url(room)?;
    if room_url.query().is_some() || room_url.fragment().is_some() {
        return Err("Utilise une URL de salon sans jeton, paramètres ni fragment.".into());
    }
    let client = http_client()?;
    let pusher = resolve_pusher(&client, &room_url, pusher)?;
    discover_inner(&client, room_url, &pusher, None)
}

pub(crate) fn http_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build().map_err(|_| "Impossible d'initialiser le client HTTP.".into())
}

pub fn discover_authenticated(identity: &crate::auth::Identity) -> Result<Preview, String> {
    let client = http_client()?;
    discover_inner(&client, validated_url(&identity.room)?, &identity.pusher, Some(&identity.token))
}

fn discover_inner(client: &Client, mut room_url: Url, pusher: &str, token: Option<&str>) -> Result<Preview, String> {
    for _ in 0..5 {
        let mut endpoint = metadata_url(pusher, &room_url)?;
        if let Some(token) = token { endpoint.query_pairs_mut().append_pair("authToken", token); }
        let response = client.get(endpoint.clone()).send()
            .map_err(|_| "Le pusher est inaccessible. Vérifie son URL.")?;
        let body = bytes(response)?;
        let meta: RoomMetadata = serde_json::from_slice(&body)
            .map_err(|_| "Le pusher n'a pas renvoyé les métadonnées JSON attendues.")?;
        if meta.authentication_mandatory == Some(true) && token.is_none() {
            return Err("Ce salon requiert une connexion au compte.".into());
        }
        if let Some(redirect) = meta.redirect_url {
            let redirected = room_url.join(&redirect).map_err(|_| "Redirection invalide.")?;
            if redirected.origin() != room_url.origin() || redirected.query().is_some() || redirected.fragment().is_some() {
                return Err("Redirection vers un autre site ou avec paramètres : refusée.".into());
            }
            room_url = validated_url(redirected.as_str())?;
            continue;
        }
        let wam = if let Some(reference) = meta.wam_url.as_deref() {
            let url = validated_url(room_url.join(reference).map_err(|_| "URL WAM invalide.")?.as_str())?;
            let assets=asset_client()?;
            let document = crate::wam::Document::load(&assets, &url)?;
            Some((url, document))
        } else { None };
        let map_url = match &wam {
            Some((url, document)) => document.tiled_url(url)?,
            None => room_url.join(meta.map_url.as_deref().ok_or("Carte non exposée.")?)
                .map_err(|_| "URL de carte invalide.")?,
        };
        let map_url = validated_url(map_url.as_str())?;
        let assets=asset_client()?;
        let map_bytes = bytes(assets.get(map_url.clone()).send().map_err(|_| "Carte inaccessible.")?)?;
        let mut world = World::from_tiled(&map_bytes)?;
        let (atlases, missing_atlases) = crate::assets::load(&assets, &map_url, &mut world);
        let scene = if let Some((url,document))=wam{
            let mut custom=Vec::new();
            let prefix=front_html(client,&room_url).as_deref().and_then(front_config).and_then(|c|c.public_map_storage_prefix);
            let root=storage_root(&url,prefix.as_deref());
            if document.has_entities(){
                if let Some(root)=&root{if let Ok(custom_url)=root.join("assets/entities/entities.json"){custom.push(custom_url.to_string());}}
                // Preserve fallback for older storage installations with no advertised prefix.
                if prefix.is_none(){if let Ok(custom_url)=url.join("/assets/entities/entities.json"){if !custom.contains(&custom_url.to_string()){custom.push(custom_url.to_string());}}}
            }
            let mut scene=document.instantiate(&assets,&url,&room_url,meta.entity_collections_urls.as_deref().unwrap_or(&[]),&custom,&mut world);
            scene.document_root=root;
            scene
        }else{
            if let Some(spawn)=world.legacy_spawn("start"){world.spawn=spawn;}else{world.ensure_spawn();}
            crate::wam::Scene{base_obstacles:world.obstacles.clone(),..Default::default()}
        };
        let raw_map=if !world.script_refs.is_empty()&&map_bytes.len()<=4*1024*1024{String::from_utf8(map_bytes).ok().map(std::sync::Arc::<str>::from)}else{None};
        return Ok(Preview { features:crate::desktop::Features::from_server(meta.enable_chat,meta.enable_matrix_chat,meta.enable_chat_online_list,meta.enable_say).with_upload(meta.enable_chat_upload).with_recording(meta.recording.is_some_and(|r|r.button_state=="enabled")).with_name_policy(meta.opid_woka_name_policy.as_deref()).with_reporting(meta.can_report),raw_map,name: meta.room_name.unwrap_or_else(|| "Salon distant".into()), world,
            room_url: room_url.to_string(),map_url:map_url.to_string(), pusher_url: pusher.to_owned(), atlases, missing_atlases, scene });
    }
    Err("Trop de redirections internes.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_announced_profile_save_capabilities_are_enabled(){
        let caps=profile_capabilities_from_html(r#"<script>window.capabilities = {"api/save-name":"v1","api/save-textures":"v1"};</script>"#);
        assert!(caps.name&&caps.textures);
        let caps=profile_capabilities_from_html(r#"window.capabilities = {"api/save-name":true,"api/save-textures":"unknown"}"#);
        assert!(!caps.name&&!caps.textures);
    }
    #[test]
    fn resolves_wam_and_renders_atlas_assets_from_local_fixture() {
        use std::{io::{BufRead, BufReader, Cursor, Write}, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let expected = base.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..7 {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(&socket);
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                }
                drop(reader);
                let body = if first.starts_with("GET /map?playUri=") {
                    format!(r#"{{"wamUrl":"{expected}/world.wam"}}"#).into_bytes()
                } else if first.starts_with("GET /world.wam ") {
                    br#"{"mapUrl":"room.json","entityCollections":[{"url":"collection.json","type":"marketplace"}],"entities":{"desk":{"x":16,"y":16,"prefabRef":{"collectionName":"old collection name","id":"fixture:Desk:Brown:Down"}},"custom":{"x":0,"y":0,"prefabRef":{"collectionName":"custom entities","id":"custom-id"}}},"areas":[]}"#.to_vec()
                } else if first.starts_with("GET /room.json ") {
                    br#"{"width":2,"height":2,"orientation":"orthogonal","tilesets":[{"firstgid":1,"image":"tiles.png","tilewidth":16,"tileheight":16,"columns":1}],"layers":[{"type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]}]}"#.to_vec()
                } else if first.starts_with("GET /_/global/room ") {
                    br#"<script>window.env = {"PUBLIC_MAP_STORAGE_PREFIX":"/map-storage"}</script>"#.to_vec()
                } else if first.starts_with("GET /_/global/collection.json ") {
                    br#"{"collectionName":"fixture","collection":[{"name":"Desk","color":"Brown","direction":"Down","imagePath":"desk.png","collisionGrid":[[1]],"depthOffset":3},{"name":"Broken"}]}"#.to_vec()
                } else if first.starts_with("GET /map-storage/assets/entities/entities.json ") {
                    br#"{"version":"1.0","collectionName":"Custom","collection":[{"id":"custom-id","imagePath":"images/custom.png","collisionGrid":null,"depthOffset":null}]}"#.to_vec()
                } else {
                    assert!(first.starts_with("GET /tiles.png "));
                    let mut image = Cursor::new(Vec::new());
                    image::DynamicImage::new_rgba8(16, 16).write_to(&mut image, image::ImageFormat::Png).unwrap();
                    image.into_inner()
                };
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                socket.write_all(&body).unwrap();
            }
        });
        let result = discover(&format!("{base}/_/global/room"), &base).unwrap();
        assert_eq!(result.scene.document_root.as_ref().unwrap().path(),"/map-storage/");
        assert_eq!(result.scene.objects.len(), 2);
        assert_eq!(result.scene.unresolved, 0);
        assert!(result.scene.objects.iter().any(|o|o.url.ends_with("/desk.png")));
        assert!(result.scene.objects.iter().any(|o|o.url.ends_with("/map-storage/assets/entities/images/custom.png")));
        assert!(!result.world.can_walk(1,1));
        assert_eq!(result.atlases.len(), 1);
        assert_eq!(result.atlases[0].rgba.len(), 1024);
        server.join().unwrap();
    }
    #[test]
    fn resolves_and_loads_a_local_fixture() {
        use std::{io::{BufRead, BufReader, Write}, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let expected_base = base.clone();
        let server = std::thread::spawn(move || {
            for index in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(&socket);
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                }
                drop(reader);
                let body = if index == 0 {
                    assert!(first.starts_with("GET /map?playUri="));
                    format!(r#"{{"mapUrl":"{expected_base}/room.json","roomName":"Local fixture"}}"#)
                } else {
                    assert!(first.starts_with("GET /room.json "));
                    r#"{"width":2,"height":2,"orientation":"orthogonal","layers":[{"type":"tilelayer","width":2,"height":2,"data":[1,2,3,4]}]}"#.into()
                };
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        let result = discover(&format!("{base}/_/global/room"), &base).unwrap();
        assert_eq!(result.name, "Local fixture");
        assert_eq!(result.world.tiles, vec![1, 2, 3, 4]);
        server.join().unwrap();
    }
    #[test]
    fn reads_inline_config_without_running_javascript() {
        let html = r#"<script>window.env = {"PUSHER_URL":"/api/","OTHER":"test"} window.capabilities = {}</script>"#;
        assert_eq!(read_pusher_config(html).as_deref(), Some("/api/"));
        assert_eq!(read_pusher_config("window.env = fetch('unknown')"), None);
    }
    #[test]
    fn reads_advertised_protocol_hash() {
        assert_eq!(advertised_hash("<meta content='a1b2c3d4' name=\"wa-api-version\">").as_deref(),Some("a1b2c3d4"));
        assert_eq!(advertised_hash("<meta name='wa-api-version' content='broken'>"),None);
    }
    #[test]
    fn endpoint_keeps_prefix_and_encodes_room() {
        let room = validated_url("https://example.test/@/team/world").unwrap();
        let endpoint = metadata_url("https://example.test/pusher", &room).unwrap();
        assert_eq!(endpoint.path(), "/pusher/map");
        assert_eq!(endpoint.query_pairs().next().unwrap().1, room.as_str());
    }
    #[test]
    fn requires_tls_except_loopback() {
        assert!(validated_url("http://example.test").is_err());
        assert!(validated_url("https://user:pass@example.test").is_err());
        assert!(validated_url("http://127.0.0.1:8080").is_ok());
        assert!(validated_url("http://[::1]:8080").is_ok());
    }
}
