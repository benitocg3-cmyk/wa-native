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
    #[serde(default)] entity_collections_urls: Vec<String>,
}

pub struct Preview {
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
}

fn read_pusher_config(html: &str) -> Option<String> {
    let (_, tail) = html.split_once("window.env = ")?;
    let config = serde_json::Deserializer::from_str(tail.trim_start())
        .into_iter::<FrontConfig>().next()?.ok()?;
    config.pusher_url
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

pub(crate) fn api_version(client: &Client, base: &str) -> Result<&'static str, String> {
    let target = endpoint(base, "server.json")?;
    let data = bytes(client.get(target).send().map_err(|_| "Version serveur inaccessible.")?)?;
    let version: ServerVersion = serde_json::from_slice(&data).map_err(|_| "Version serveur inconnue.")?;
    match version.version.as_str() {
        "dev" => Ok("dev"),
        "v1.36.1" | "1.36.1" => Ok("ca56a1da"),
        _ => Err("Version serveur non encore validée pour le transport natif.".into()),
    }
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
            let document = crate::wam::Document::load(client, &url)?;
            Some((url, document))
        } else { None };
        let map_url = match &wam {
            Some((url, document)) => document.tiled_url(url)?,
            None => room_url.join(meta.map_url.as_deref().ok_or("Carte non exposée.")?)
                .map_err(|_| "URL de carte invalide.")?,
        };
        let map_url = validated_url(map_url.as_str())?;
        let map_bytes = bytes(client.get(map_url.clone()).send().map_err(|_| "Carte inaccessible.")?)?;
        let mut world = World::from_tiled(&map_bytes)?;
        let (atlases, missing_atlases) = crate::assets::load(client, &map_url, &mut world);
        let scene = if let Some((url,document))=wam{document.instantiate(client,&url,&meta.entity_collections_urls,&mut world)}else{
            if let Some(spawn)=world.legacy_spawn("start"){world.spawn=spawn;}else{world.ensure_spawn();}
            crate::wam::Scene{base_obstacles:world.obstacles.clone(),..Default::default()}
        };
        let raw_map=if !world.script_refs.is_empty()&&map_bytes.len()<=4*1024*1024{String::from_utf8(map_bytes).ok().map(std::sync::Arc::<str>::from)}else{None};
        return Ok(Preview { raw_map,name: meta.room_name.unwrap_or_else(|| "Salon distant".into()), world,
            room_url: room_url.to_string(),map_url:map_url.to_string(), pusher_url: pusher.to_owned(), atlases, missing_atlases, scene });
    }
    Err("Trop de redirections internes.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_wam_and_renders_atlas_assets_from_local_fixture() {
        use std::{io::{BufRead, BufReader, Cursor, Write}, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let expected = base.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..5 {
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
                    br#"{"mapUrl":"room.json","entityCollections":[{"url":"collection.json","type":"marketplace"}],"entities":{"desk":{"x":16,"y":16,"prefabRef":{"collectionName":"fixture","id":"desk"}}},"areas":[]}"#.to_vec()
                } else if first.starts_with("GET /room.json ") {
                    br#"{"width":2,"height":2,"orientation":"orthogonal","tilesets":[{"firstgid":1,"image":"tiles.png","tilewidth":16,"tileheight":16,"columns":1}],"layers":[{"type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]}]}"#.to_vec()
                } else if first.starts_with("GET /collection.json ") {
                    br#"{"collectionName":"fixture","collection":[{"id":"desk","imagePath":"desk.png","collisionGrid":[[1]],"depthOffset":3}]}"#.to_vec()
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
        assert_eq!(result.scene.objects.len(), 1);
        assert_eq!(result.scene.unresolved, 0);
        assert!(result.scene.objects[0].url.ends_with("/desk.png"));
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
